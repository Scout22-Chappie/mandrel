//! StrataWeave v1 counts decoded CPU payloads across the entire container,
//! but bounds expansion separately for the base scene and each selected LOD.
use super::*;

const INSTANCE_LIMIT: u64 = 1_000_000;

#[derive(Default)]
struct Payload {
    vertices: u64,
    triangles: u64,
    geometry_bytes: u64,
    primitives: usize,
    morph_targets: usize,
    mesh_triangles: Vec<u64>,
}

fn payload(doc: &Value) -> Result<Payload> {
    let meshes = list(doc, "meshes")?;
    let mut totals = Payload {
        mesh_triangles: Vec::with_capacity(meshes.len()),
        ..Payload::default()
    };
    let accessors = &doc["accessors"];
    for mesh in meshes {
        let start = totals.triangles;
        for p in array(&mesh["primitives"])? {
            let attrs = &p["attributes"];
            let vertices = field(&accessors[field(attrs, "POSITION")?], "count")?;
            let indices = match p.get("indices") {
                Some(id) => field(&accessors[number(id, "indices")?], "count")?,
                None => vertices,
            };
            // Each primitive owns a decoded vertex array, even when two
            // material slots share accessors. The packed vertex has 17 words:
            // position, normal, RGB, metal/roughness, UV and tangent.
            let mut words = 17u64;
            if attrs.get("TEXCOORD_1").is_some() {
                words += 2;
            }
            if let Some(color) = attrs.get("COLOR_0")
                && accessors[number(color, "COLOR_0")?]["type"] == "VEC4"
            {
                words += 1;
            }
            // Each influence set is four uint32 joint IDs and four weights.
            words += 8 * attrs
                .as_object()
                .unwrap()
                .keys()
                .filter(|k| k.starts_with("JOINTS_"))
                .count() as u64;
            let targets = list(p, "targets")?;
            for target in targets {
                for channel in ["POSITION", "NORMAL", "TANGENT"] {
                    if target.get(channel).is_some() {
                        words += 3;
                    }
                }
            }
            totals.morph_targets += targets.len();
            totals.primitives += 1;
            totals.vertices += vertices as u64;
            totals.triangles += triangles(p, indices)?;
            accumulate(&mut totals.geometry_bytes, vertices as u64, words * 4)?;
            // Generated or widened uint32 indices and one three-word subset.
            accumulate(&mut totals.geometry_bytes, indices as u64 + 3, 4)?;
        }
        totals.mesh_triangles.push(totals.triangles - start);
    }
    Ok(totals)
}

fn decoded_textures(doc: &Value, sizes: &[u64]) -> Result<(usize, u64)> {
    // The image cache is keyed by source and transfer function, not sampler,
    // texture, or material. Extension-only data is not a core material binding.
    let mut images = BTreeSet::new();
    let mut bytes = 0;
    for m in list(doc, "materials")? {
        let pbr = &m["pbrMetallicRoughness"];
        for (binding, srgb) in [
            (pbr.get("baseColorTexture"), true),
            (pbr.get("metallicRoughnessTexture"), false),
            (m.get("emissiveTexture"), true),
            (m.get("normalTexture"), false),
            (m.get("occlusionTexture"), false),
        ] {
            let Some(binding) = binding else { continue };
            let texture = &doc["textures"][field(binding, "index")?];
            let image = field(texture, "source")?;
            if images.insert((image, srgb)) {
                let size = sizes
                    .get(image)
                    .ok_or_else(|| error(format!("missing image {image}")))?;
                accumulate(&mut bytes, *size, 1)?;
            }
        }
    }
    Ok((images.len(), bytes))
}

#[derive(Serialize)]
struct Draws {
    scene: usize,
    instances: u64,
    drawn_triangles: u64,
}

fn levels(doc: &Value, meta: &Value, mesh_triangles: &[u64], roots: u64) -> Result<Vec<Draws>> {
    let scenes = list(doc, "scenes")?;
    let nodes = array(&doc["nodes"])?;
    let base = meta
        .get("scene")
        .or_else(|| doc.get("scene"))
        .map_or(Ok(0), |v| number(v, "scene"))?;
    let lods = list(meta, "lods")?;
    let mut stats = Vec::with_capacity(1 + lods.len());
    let mut pending = Vec::new();
    for selected in std::iter::once(Ok(base)).chain(lods.iter().map(|lod| field(lod, "scene"))) {
        let scene = selected?;
        if let Some(level) = scenes.get(scene) {
            for root in list(level, "nodes")? {
                pending.push(number(root, "scene root")?);
            }
        } else if scenes.is_empty() && scene == 0 {
            // Without a scenes array glTF imports as one implicit forest.
            for (id, parent) in Source::parent_index(nodes)?.iter().enumerate() {
                if parent.is_none() {
                    pending.push(id);
                }
            }
        } else {
            return Err(error(format!("scene {scene} out of range")));
        }
        let mut instances = 0;
        let mut drawn_triangles = 0;
        while let Some(id) = pending.pop() {
            let node = &nodes[id];
            for child in list(node, "children")? {
                pending.push(number(child, "child")?);
            }
            let Some(mesh) = node.get("mesh") else {
                continue;
            };
            let local = if let Some(ext) = node["extensions"].get("EXT_mesh_gpu_instancing") {
                // scene::validate established equal counts for every attribute.
                let accessor = ext["attributes"]
                    .as_object()
                    .unwrap()
                    .values()
                    .next()
                    .unwrap();
                field(
                    &doc["accessors"][number(accessor, "instance accessor")?],
                    "count",
                )? as u64
            } else {
                1
            };
            accumulate(&mut instances, roots, local)?;
            accumulate(
                &mut drawn_triangles,
                roots * local,
                mesh_triangles[number(mesh, "mesh")?],
            )?;
        }
        stats.push(Draws {
            scene,
            instances,
            drawn_triangles,
        });
    }
    Ok(stats)
}

pub(super) fn report(src: &Source, meta: &Value) -> Result<Value> {
    let doc = &src.doc;
    let roots = match meta.get("instances") {
        None => 1,
        Some(v) => v
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| error("instances must be a nonempty array"))?
            .len() as u64,
    };
    let mut decoded = vec![0; list(doc, "images")?.len()];
    let mandrel = measure(src, &json!({}), Some(&mut decoded))?;
    let (textures, texture_bytes) = decoded_textures(doc, &decoded)?;
    let data = payload(doc)?;
    let scenes = levels(doc, meta, &data.mesh_triangles, roots)?;
    let metrics = json!({
        "max_nodes":array(&doc["nodes"])?.len(),
        "max_vertices":data.vertices,
        "max_triangles":data.triangles,
        "max_geometry_bytes":data.geometry_bytes,
        "max_texture_bytes":texture_bytes,
        "max_instances":scenes.iter().map(|s| s.instances).max().unwrap(),
        "max_drawn_triangles":scenes.iter().map(|s| s.drawn_triangles).max().unwrap(),
    });
    let mut violations = Vec::new();
    let mut instance_limit = INSTANCE_LIMIT;
    if let Some(budgets) = meta.get("budgets") {
        for (name, value) in budgets
            .as_object()
            .ok_or_else(|| error("budgets must be an object"))?
        {
            let actual = metrics[name]
                .as_u64()
                .ok_or_else(|| error(format!("unknown StrataWeave budget {name}")))?;
            let limit = value
                .as_u64()
                .filter(|&v| v <= u64::from(u32::MAX))
                .ok_or_else(|| error(format!("budgets.{name} must be a uint32")))?;
            if name == "max_instances" {
                instance_limit = instance_limit.min(limit);
            } else if actual > limit {
                violations.push(json!({"metric":name,"actual":actual,"limit":limit}));
            }
        }
    }
    let instances = metrics["max_instances"].as_u64().unwrap();
    if instances > instance_limit {
        violations
            .push(json!({"metric":"max_instances","actual":instances,"limit":instance_limit}));
    }
    let mut report = json!({"passed":violations.is_empty(),"scenes":scenes,"roots":roots,
        "meshes":data.mesh_triangles.len(),"primitives":data.primitives,
        "morph_targets":data.morph_targets,"textures":textures});
    report["metrics"] = metrics;
    let exceeded = !violations.is_empty();
    report["violations"] = Value::Array(violations);
    if exceeded {
        return Err(Error::new(
            "runtime_budget_exceeded",
            "StrataWeave runtime maxima exceeded",
        )
        .details(report));
    }
    report["mandrel"] = mandrel;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_selection_multiplies_gpu_rows_and_roots_without_summing_lods() {
        let doc = json!({
            "scene":1, "scenes":[{"nodes":[0]},{"nodes":[1]},{"nodes":[2]}],
            "nodes":[{"mesh":0},{"mesh":1},{"children":[3]},{"mesh":0,"extensions":{
                "EXT_mesh_gpu_instancing":{"attributes":{"TRANSLATION":0}}
            }}],
            "accessors":[{"count":5}]
        });
        let selected = levels(
            &doc,
            &json!({"lods":[{"scene":2,"distance":10}]}),
            &[2, 12],
            3,
        )
        .unwrap();
        assert_eq!(
            json!(selected),
            json!([
                {"scene":1,"instances":3,"drawn_triangles":36},
                {"scene":2,"instances":15,"drawn_triangles":30}
            ])
        );
        let selected = levels(&doc, &json!({"scene":0}), &[2, 12], 1).unwrap();
        assert_eq!(
            json!(selected),
            json!([{"scene":0,"instances":1,"drawn_triangles":2}])
        );
    }
}
