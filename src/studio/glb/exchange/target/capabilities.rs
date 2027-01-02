use super::*;
use std::{env, process::Command};

// Mandrel's offline interoperability profile, not a probe of an installed SDK.
// Only supported imports are requirements. A retained extension is metadata.
fn offline() -> Value {
    json!({"engine":"StrataWeave","engine_version":"0.2.0","schema_version":SCHEMA,
        "features":["gltf","glb","pbr","skinning","morph_targets","animation","lods","sockets","anchors","colliders","instances","cpu_preview"],
        "extensions":{
            "KHR_lights_punctual":{"import":"supported"},"EXT_mesh_gpu_instancing":{"import":"supported"},
            "KHR_texture_transform":{"import":"supported"},"KHR_materials_emissive_strength":{"import":"supported"},"KHR_materials_unlit":{"import":"supported"},
            "KHR_materials_clearcoat":{"import":"retained"},"KHR_materials_transmission":{"import":"retained"},"KHR_materials_ior":{"import":"retained"},"KHR_materials_sheen":{"import":"retained"},"KHR_materials_anisotropy":{"import":"retained"}},
        "textures":{"PNG8":{"import":"supported"},"PNG16":{"import":"supported"},"JPEG":{"import":"build_optional"},"KTX2":{"import":"supported"},"GPU_compressed":{"import":"supported"},"HDR":{"import":"supported"},"EXR":{"import":"supported"}},
        "limits":{"uv_sets":2,"influence_sets":8,"influences_per_vertex":32,"morph_targets_per_primitive":256,"texture_dimension":4096,"input_bytes":134217728,"prefab_roots":65536,"expanded_prefab_mesh_instances":1000000},
        "materials":{"import_and_cpu_preview":["metallic_roughness","base_color","normal","occlusion","emissive","double_sided","OPAQUE","MASK","BLEND"]}})
}

fn invoke(tool: &Path, verb: &str, arg: &std::ffi::OsStr) -> Result<Vec<u8>> {
    let output = Command::new(tool)
        .arg(verb)
        .arg(arg)
        .output()
        .map_err(|e| Error::file(tool, e))?;
    if !output.status.success() {
        return Err(Error::new("strataweave_error",format!("{} {verb} failed: {}",tool.display(),output.status))
            .details(json!({"stdout":String::from_utf8_lossy(&output.stdout),"stderr":String::from_utf8_lossy(&output.stderr)})));
    }
    Ok(output.stdout)
}
pub(super) fn validate_file(tool: &Path, path: &Path) -> Result<Value> {
    let doc = strict_json(&invoke(tool, "validate", path.as_os_str())?)?;
    if doc["ok"] != true
        || doc["valid"] != true
        || doc["command"] != "validate"
        || doc["report_version"] != "strataweave.report.v1"
    {
        return Err(error("invalid sw-asset validation report").details(doc));
    }
    Ok(doc)
}
fn names<'a>(v: &'a Value, key: &str) -> Result<BTreeSet<&'a str>> {
    let mut out = BTreeSet::new();
    for item in list(v, key)? {
        let name = text(item, key)?;
        if !out.insert(name) {
            return Err(error(format!("duplicate {key}: {name}")));
        }
    }
    Ok(out)
}
fn required<'a>(src: &'a Source, meta: &Value) -> Result<BTreeSet<&'a str>> {
    let doc = &src.doc;
    let mut set = names(doc, "extensionsRequired")?;
    set.extend(["gltf", "glb"]);
    for (key, feature) in [
        ("materials", "pbr"),
        ("skins", "skinning"),
        ("animations", "animation"),
    ] {
        if !list(doc, key)?.is_empty() {
            set.insert(feature);
        }
    }
    if list(doc, "meshes")?
        .iter()
        .any(|m| m["primitives"][0].get("targets").is_some())
    {
        set.insert("morph_targets");
    }
    for key in ["sockets", "anchors", "instances", "colliders", "lods"] {
        if !list(meta, key)?.is_empty() {
            set.insert(key);
        }
    }
    Ok(set)
}
pub(super) fn declare(src: &Source, meta: &mut Value) -> Result<()> {
    let mut needed = required(src, meta)?;
    needed.extend(names(meta, "required_features")?);
    let mut optional = names(meta, "optional_features")?;
    optional.extend(
        names(&src.doc, "extensionsUsed")?
            .difference(&needed)
            .copied(),
    );
    if let Some(key) = needed.intersection(&optional).next() {
        return Err(error(format!("conflicting feature {key}")));
    }
    let optional = json!(optional);
    meta["required_features"] = json!(needed);
    meta["optional_features"] = optional;
    Ok(())
}

pub(super) struct Profile {
    manifest: Value,
    origin: &'static str,
    sha: String,
}
impl Profile {
    pub(super) fn load(
        file: Option<&Path>,
        exe: Option<&Path>,
        inputs: &mut Inputs,
    ) -> Result<Self> {
        let configured = file.is_some() || exe.is_some();
        let env_file = env::var_os("MANDREL_STRATAWEAVE_CAPABILITIES");
        let env_exe = env::var_os("MANDREL_SW_ASSET");
        let (file, exe) = if configured {
            (file, exe)
        } else {
            (
                env_file.as_deref().map(Path::new),
                env_exe.as_deref().map(Path::new),
            )
        };
        let (origin, data) = match (file, exe) {
            (Some(_), Some(_)) => {
                return Err(error("choose a capability manifest or sw-asset, not both"));
            }
            (Some(p), None) => ("manifest", inputs.read(p)?),
            (None, Some(p)) => ("sw-asset", invoke(p, "capabilities", "--json".as_ref())?),
            (None, None) => (
                "offline_profile",
                serde_json::to_vec(&offline()).map_err(error)?,
            ),
        };
        let manifest = strict_json(&data)?;
        let version = text(&manifest["engine_version"], "engine_version")?;
        if manifest["engine"] != "StrataWeave"
            || manifest["schema_version"] != SCHEMA
            || version.split('.').count() != 3
            || !version.split('.').all(|s| s.parse::<u32>().is_ok())
            || !manifest["features"].is_array()
            || !manifest["extensions"].is_object()
            || !manifest["textures"].is_object()
            || manifest.get("units").is_some_and(|u| *u != units())
            || manifest
                .get("coordinate_system")
                .is_some_and(|a| *a != axes())
            || manifest.get("gltf_version").is_some_and(|v| v != "2.0")
        {
            return Err(error(
                "expected a versioned StrataWeave v1 capability manifest",
            ));
        }
        Ok(Self {
            manifest,
            origin,
            sha: hash(&data)?,
        })
    }
    pub(super) fn compare(
        &self,
        src: &Source,
        meta: &Value,
        runtime: &Value,
        budget: &Value,
        size: usize,
    ) -> Result<Value> {
        let m = &self.manifest;
        let doc = &src.doc;
        let mut supported = names(m, "features")?;
        let mut retained = BTreeSet::new();
        for k in ["extensions", "textures"] {
            for (name, info) in m[k].as_object().unwrap() {
                match text(&info["import"], "import")? {
                    "supported" => {
                        supported.insert(name);
                    }
                    "retained" => {
                        retained.insert(name.as_str());
                    }
                    "unsupported" | "build_optional" => (),
                    status => {
                        return Err(error(format!("unknown {k}.{name}.import status {status}")));
                    }
                }
            }
        }
        let requested = names(meta, "required_features")?;
        let mut optional = names(meta, "optional_features")?;
        if let Some(key) = requested.intersection(&optional).next() {
            return Err(error(format!("conflicting feature {key}")));
        }
        let mut needed = required(src, meta)?;
        needed.extend(requested);
        optional.extend(names(doc, "extensionsUsed")?.difference(&needed).copied());
        let mut issues = BTreeSet::new();
        let limit = |key: &str, fallback: usize| -> Result<usize> {
            m["limits"]
                .get(key)
                .map_or(Ok(fallback), |v| number(v, key))
        };
        let uv_sets = limit("uv_sets", 2)?;
        let influences = limit("influence_sets", 8)?;
        let targets = limit("morph_targets_per_primitive", 256)?;
        for (key, count, maximum) in [
            ("nodes", list(doc, "nodes")?.len(), 65536),
            ("input_bytes", size, limit("input_bytes", 128 << 20)?),
            (
                "texture_dimension",
                field(&runtime["metrics"], "max_texture_dimension")?,
                limit("texture_dimension", 4096)?,
            ),
            (
                "influences_per_vertex",
                field(&runtime["metrics"], "max_influences_per_vertex")?,
                limit("influences_per_vertex", 32)?,
            ),
            (
                "prefab_roots",
                list(meta, "instances")?.len().max(1),
                limit("prefab_roots", 65536)?,
            ),
            (
                "expanded_prefab_mesh_instances",
                field(&budget["metrics"], "max_instances")?,
                limit("expanded_prefab_mesh_instances", 1000000)?,
            ),
        ] {
            if count > maximum {
                issues.insert(format!("{key}:{count}>{maximum}"));
            }
        }
        for (id, node) in list(doc, "nodes")?.iter().enumerate() {
            if node.get("matrix").is_some() {
                let basis = Source::local_transform(node)?.basis.0;
                if basis.iter().any(|v| v.length_squared() == ZERO) {
                    issues.insert(format!("singular_matrix:node:{id}"));
                } else {
                    let [a, b, c] = basis.map(|v| v.normalize());
                    if [a.dot(b), a.dot(c), b.dot(c)]
                        .into_iter()
                        .any(|x| !x.is_finite() || x.abs() >= ONE / num(100000))
                    {
                        issues.insert(format!("shear:node:{id}"));
                    }
                }
            }
            if let Some(ext) = node["extensions"].get("EXT_mesh_gpu_instancing")
                && (node.get("mesh").is_none()
                    || node.get("skin").is_some()
                    || !["TRANSLATION", "ROTATION", "SCALE"]
                        .iter()
                        .any(|k| ext["attributes"].get(*k).is_some()))
            {
                issues.insert(format!("invalid_gpu_instances:node:{id}"));
            }
        }
        let materials = names(&m["materials"], "import_and_cpu_preview")?;
        let mut material_uv = Vec::new();
        for material in list(doc, "materials")? {
            let mut used_uv = BTreeSet::new();
            if !materials.is_empty() {
                let alpha = material["alphaMode"].as_str().unwrap_or("OPAQUE");
                for (used, feature) in [
                    (true, alpha),
                    (material["doubleSided"] == true, "double_sided"),
                    (
                        material.get("emissiveFactor").is_some()
                            || material.get("emissiveTexture").is_some(),
                        "emissive",
                    ),
                ] {
                    if used && !materials.contains(feature) {
                        issues.insert(format!("material:{feature}"));
                    }
                }
            }
            for info in [
                &material["normalTexture"],
                &material["emissiveTexture"],
                &material["occlusionTexture"],
                &material["pbrMetallicRoughness"]["baseColorTexture"],
                &material["pbrMetallicRoughness"]["metallicRoughnessTexture"],
            ] {
                if info.is_null() {
                    continue;
                }
                let coord = info["extensions"]["KHR_texture_transform"]
                    .get("texCoord")
                    .or_else(|| info.get("texCoord"))
                    .map_or(Ok(0), |v| number(v, "texCoord"))?;
                if coord >= uv_sets {
                    issues.insert(format!("texture_uv:{coord}"));
                }
                used_uv.insert(format!("TEXCOORD_{coord}"));
                let texture = &doc["textures"][field(info, "index")?];
                let Some(source) = texture.get("source") else {
                    issues.insert("texture:missing_core_source".to_owned());
                    continue;
                };
                let image = &doc["images"][number(source, "source")?];
                needed.insert(match image["mimeType"].as_str() {
                    Some("image/png") => {
                        let view = &doc["bufferViews"][field(image, "bufferView")?];
                        if src.payload()[offset(view)? + 24] == 16 {
                            "PNG16"
                        } else {
                            "PNG8"
                        }
                    }
                    Some("image/jpeg") => "JPEG",
                    Some("image/ktx2") => {
                        let view = &doc["bufferViews"][field(image, "bufferView")?];
                        let data = slice(src.payload(), offset(view)?, field(view, "byteLength")?)?;
                        if !matches!(word(data, 12)?, 37 | 43 | 131..=134 | 137 | 138 | 141)
                            || word(data, 44)? != 0
                        {
                            issues.insert("texture:unsupported_ktx2_layout".to_owned());
                        }
                        "KTX2"
                    }
                    _ => "WebP",
                });
            }
            material_uv.push(used_uv);
        }
        for (id, mesh) in list(doc, "meshes")?.iter().enumerate() {
            for (p, prim) in list(mesh, "primitives")?.iter().enumerate() {
                if prim.get("mode").is_some_and(|m| m != 4) {
                    issues.insert(format!("non_triangles:{id}/{p}"));
                }
                if list(prim, "targets")?.len() > targets {
                    issues.insert(format!("morph_targets:{id}/{p}"));
                }
                let attrs = prim["attributes"].as_object().unwrap();
                if let Some(material) = prim.get("material") {
                    for uv in &material_uv[number(material, "material")?] {
                        if !attrs.contains_key(uv) {
                            issues.insert(format!("missing_material_uv:{id}/{p}/{uv}"));
                        }
                    }
                }
                for key in attrs.keys() {
                    let accepted = match key.split_once('_') {
                        Some(("TEXCOORD", n)) => n.parse::<usize>().is_ok_and(|i| i < uv_sets),
                        Some(("JOINTS" | "WEIGHTS", n)) => {
                            n.parse::<usize>().is_ok_and(|i| i < influences)
                        }
                        _ => matches!(key.as_str(), "POSITION" | "NORMAL" | "TANGENT" | "COLOR_0"),
                    };
                    if !accepted {
                        issues.insert(format!("attribute:{key}"));
                    }
                }
            }
        }
        if let Some(key) = optional.intersection(&needed).next() {
            return Err(error(format!("asset requires optional feature {key}")));
        }
        issues.extend(
            needed
                .difference(&supported)
                .map(|k| format!("feature:{k}")),
        );
        let compatible = issues.is_empty();
        Ok(
            json!({"target":"strataweave","schema_version":SCHEMA,"asset_id":meta["asset_id"],
            "passed":compatible,"scope":"v1_contract_and_capabilities","schema_valid":"not_verified",
            "capability_compatible":if compatible {"verified"} else {"incompatible"},
            "engine_import_verified":"not_verified","runtime_verified":"not_verified","gpu_render_verified":"not_verified",
            "profile":{"source":self.origin,"engine_version":m["engine_version"],"sha256":self.sha},
            "unsupported_features":issues,"unsupported_optional":optional.difference(&supported).collect::<Vec<_>>(),
            "retained_only":optional.intersection(&retained).collect::<Vec<_>>(),
            "required_features":needed,"optional_features":optional}),
        )
    }
}
