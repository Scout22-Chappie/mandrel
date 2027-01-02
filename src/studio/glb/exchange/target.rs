//! StrataWeave v1. The GLB owns scene data; only prefab metadata travels in
//! the sidecar. File identities and production measurements belong to Mandrel.
use super::*;
use crate::{digest::sha256, material::fingerprint};
use std::fmt::Write;

mod capabilities;
mod contract;
mod levels;

const SCHEMA: &str = "strataweave.asset.v1";
const MAX_SIDECAR: usize = 4 << 20;

fn hash(data: &[u8]) -> Result<String> {
    let mut hex = String::with_capacity(64);
    for b in sha256(data)? {
        write!(hex, "{b:02x}").unwrap();
    }
    Ok(hex)
}
fn stamp(path: &Path, data: &[u8]) -> Result<Value> {
    let uri = path
        .file_name()
        .and_then(|p| p.to_str())
        .ok_or_else(|| error("expected UTF-8 filename"))?;
    Ok(
        json!({"uri":uri,"bytes":data.len(),"fnv1a64":format!("{:016x}",fingerprint(data)),"sha256":hash(data)?}),
    )
}
fn object(v: &Value, name: &str, allowed: &[&str]) -> Result<()> {
    let fields = v
        .as_object()
        .ok_or_else(|| error(format!("expected object for {name}")))?;
    for (key, value) in fields {
        if !allowed.contains(&key.as_str()) || value.is_null() {
            return Err(error(format!("unknown or null {name}.{key}")));
        }
    }
    Ok(())
}
fn text<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v.as_str()
        .filter(|s| !s.is_empty() && !s.bytes().any(|x| x < 32))
        .ok_or_else(|| {
            error(format!(
                "expected nonempty {name} without control characters"
            ))
        })
}
fn units() -> Value {
    json!({"length":"m","time":"s"})
}
fn axes() -> Value {
    json!({"handedness":"right","up":"Y","quaternion":"XYZW"})
}

// Split only the mesh descriptor, never its accessor streams. If every user
// requests an override, reuse the original index for one variant as well.
pub(super) fn bindings(doc: &mut Value, config: &mut Value, report: &mut Value) -> Result<()> {
    if !config.is_object() {
        return Err(error("expected metadata object"));
    }
    let mut supplied = BTreeMap::new();
    for entry in take_list(config, "node_bindings")? {
        object(
            &entry,
            "node_binding",
            &["id", "node", "material_overrides"],
        )?;
        let i = field(&entry, "node")?;
        if supplied.insert(i, entry).is_some() {
            return Err(error(format!("duplicate binding for node {i}")));
        }
    }
    remove(config, "node_bindings");
    let has_overrides = supplied
        .values()
        .any(|v| v.get("material_overrides").is_some());
    let mut ids = BTreeSet::new();
    let mut entries = Vec::new();
    let mut variants = BTreeMap::<usize, BTreeMap<BTreeMap<usize, usize>, Vec<usize>>>::new();
    for (i, n) in array(&doc["nodes"])?.iter().enumerate() {
        if n.get("mesh").is_none() {
            continue;
        }
        let mesh = field(n, "mesh")?;
        let mut entry = supplied.remove(&i).unwrap_or_else(|| json!({"node":i}));
        if entry.get("id").is_none() {
            entry["id"] = match n["extras"]["mandrel_id"]
                .as_str()
                .or_else(|| n["extras"]["part_id"].as_str())
            {
                Some(id) => json!(id),
                None => json!(format!("node:{i}")),
            };
        }
        let id = text(&entry["id"], "node_binding.id")?;
        if !ids.insert(id.to_owned()) {
            return Err(error(format!("duplicate node id {id}")));
        }
        let mut slots = BTreeMap::new();
        let primitives = &doc["meshes"][mesh]["primitives"];
        for binding in list(&entry, "material_overrides")? {
            object(binding, "material_override", &["primitive", "material"])?;
            let prim = field(binding, "primitive")?;
            let material = field(binding, "material")?;
            if primitives.get(prim).is_none()
                || doc["materials"].get(material).is_none()
                || slots.insert(prim, material).is_some()
            {
                return Err(error(format!(
                    "invalid node {id} override for primitive {prim} material {material}"
                )));
            }
        }
        slots.retain(|&p, m| primitives[p]["material"].as_u64() != Some(*m as u64));
        if has_overrides {
            variants
                .entry(mesh)
                .or_default()
                .entry(slots)
                .or_default()
                .push(i);
        }
        entries.push(entry);
    }
    if !supplied.is_empty() {
        return Err(error("node_bindings must reference mesh nodes"));
    }
    report["node_bindings"] = Value::Array(entries);
    let mut changed = false;
    for (mesh, groups) in variants {
        // Empty override map sorts first; process that group last so clones
        // always inherit the original materials, including untouched slots.
        for (idx, (slots, nodes)) in groups.into_iter().enumerate().rev() {
            if slots.is_empty() {
                continue;
            }
            changed = true;
            let dest = if idx == 0 {
                mesh
            } else {
                let copy = doc["meshes"][mesh].clone();
                push(&mut doc["meshes"], copy)
            };
            for (p, m) in slots {
                doc["meshes"][dest]["primitives"][p]["material"] = json!(m);
            }
            for node in nodes {
                doc["nodes"][node]["mesh"] = json!(dest);
            }
        }
    }
    if changed {
        report["material_changes"] = json!("node_material_overrides");
    }
    Ok(())
}

fn metadata(src: &Source, path: &Path, mut config: Value) -> Result<Value> {
    object(
        &config,
        "metadata",
        &[
            "$schema",
            "asset_id",
            "asset_type",
            "scene",
            "lods",
            "sockets",
            "anchors",
            "instances",
            "colliders",
            "physics",
            "budgets",
            "required_features",
            "optional_features",
            "custom_properties",
        ],
    )?;
    let obj = config.as_object_mut().unwrap();
    obj.entry("asset_id")
        .or_insert_with(|| json!(path.file_stem().and_then(|s| s.to_str())));
    obj.entry("asset_type").or_insert_with(|| json!("scene"));
    obj.entry("scene")
        .or_insert_with(|| src.doc.get("scene").cloned().unwrap_or(json!(0)));
    config["schema_version"] = json!(SCHEMA);
    config["source"] = json!(path.file_name().and_then(|s| s.to_str()));
    config["coordinate_system"] = axes();
    config["units"] = units();
    Ok(config)
}

fn compatibility(
    src: &Source,
    meta: &Value,
    path: &Path,
    size: usize,
    caps: &capabilities::Profile,
) -> Result<Value> {
    contract::validate(src, meta, path)?;
    levels::validate(src, meta)?;
    let mut budget = budget::strataweave(src, meta)?;
    let runtime = budget.as_object_mut().unwrap().remove("mandrel").unwrap();
    let mut report = caps.compare(src, meta, &runtime, &budget, size)?;
    report["runtime_budget"] = runtime;
    report["strataweave_budget"] = budget;
    Ok(report)
}
pub(super) fn require_supported(report: &Value) -> Result<()> {
    if !list(report, "unsupported_features")?.is_empty() {
        return Err(Error::new(
            "target_incompatible",
            "required features outside the selected StrataWeave capability profile",
        )
        .details(report.clone()));
    }
    Ok(())
}
fn glb(path: &Path, bytes: &[u8]) -> Result<Source> {
    scene::embedded_glb(path, bytes)
}

pub(super) fn options(config: Option<&Path>, inputs: &mut Inputs) -> Result<Value> {
    match config {
        Some(file) => strict_json(&inputs.read(file)?),
        None => Ok(json!({})),
    }
}

pub(super) fn attach(
    pkg: &mut Package,
    path: &Path,
    mut options: Value,
    inputs: &mut Inputs,
) -> Result<()> {
    let fields = options.as_object_mut().unwrap();
    let lod = fields.remove("lod");
    let collision = fields.remove("collision");
    let mut src = glb(path, &pkg.files.last().unwrap().1)?;
    let mut meta = metadata(&src, path, options)?;
    if let Some(opts) = collision {
        if meta.get("colliders").is_some() {
            return Err(error("choose collision generation or explicit colliders"));
        }
        let mut result = collider::local(&src, &opts)?;
        meta["colliders"] = result.as_object_mut().unwrap().remove("colliders").unwrap();
        pkg.report["collision"] = result;
    }
    if let Some(opts) = lod {
        if meta.get("lods").is_some() {
            return Err(error("choose lod generation or explicit lods"));
        }
        let merged = levels::append(&src, path, &opts, &mut meta, pkg)?;
        pkg.files.last_mut().unwrap().1 = merged;
        drop(src);
        src = glb(path, &pkg.files.last().unwrap().1)?;
    }
    capabilities::declare(&src, &mut meta)?;
    let caps = capabilities::Profile::load(None, None, inputs)?;
    let bytes = &pkg.files.last().unwrap().1;
    let info = compatibility(&src, &meta, path, bytes.len(), &caps)?;
    require_supported(&info)?;
    // Include capabilities resolved from actual material image bindings.
    meta["required_features"] = info["required_features"].clone();
    pkg.report["compatibility"] = info;
    pkg.report["producer"] = json!({"name":"Mandrel","version":env!("CARGO_PKG_VERSION"),"arch":std::env::consts::ARCH,"debug_assertions":cfg!(debug_assertions)});
    pkg.report["protocol_status"] = json!("released");
    pkg.report["bytes"] = json!(bytes.len());
    pkg.report["source"] = stamp(path, bytes)?;
    let sidecar = path.with_extension("swasset.json");
    let report = path.with_extension("mandrel.report.json");
    let data = serde_json::to_vec_pretty(&meta).map_err(error)?;
    if data.len() > MAX_SIDECAR {
        return Err(error("sidecar exceeds 4 MiB"));
    }
    pkg.report["sidecar"] = stamp(&sidecar, &data)?;
    pkg.report["resources"] = json!([sidecar, report]);
    pkg.files.push((sidecar, data));
    pkg.files.push((
        report,
        serde_json::to_vec_pretty(&pkg.report).map_err(error)?,
    ));
    Ok(())
}

pub(super) fn validate(
    path: &Path,
    opts: &Value,
    inputs: &mut Inputs,
    exe: Option<&Path>,
) -> Result<Value> {
    object(opts, "options", &["target", "strict", "capabilities"])?;
    if ext(path)? != "glb"
        || opts.get("target").is_some_and(|v| v != "strataweave")
        || opts.get("strict").is_some_and(|v| !v.is_boolean())
    {
        return Err(error("expected GLB, target strataweave and boolean strict"));
    }
    let file = opts
        .get("capabilities")
        .map(|v| text(v, "capabilities").map(Path::new))
        .transpose()?;
    let caps = capabilities::Profile::load(file, exe, inputs)?;
    let bytes = inputs.read(path)?;
    let src = glb(path, &bytes)?;
    let sidecar = path.with_extension("swasset.json");
    let production = path.with_extension("mandrel.report.json");
    let present = sidecar.try_exists().map_err(|e| Error::file(&sidecar, e))?;
    let mut identity = "not_verified";
    let meta = if present {
        let data = inputs.read(&sidecar)?;
        if data.len() > MAX_SIDECAR {
            return Err(error("sidecar exceeds 4 MiB"));
        }
        let meta = strict_json(&data)?;
        if production
            .try_exists()
            .map_err(|e| Error::file(&production, e))?
        {
            let producer = strict_json(&inputs.read(&production)?)?;
            if producer["source"] != stamp(path, &bytes)?
                || producer["sidecar"] != stamp(&sidecar, &data)?
            {
                return Err(error(
                    "GLB or sidecar identity differs from Mandrel production report",
                ));
            }
            identity = "verified";
        }
        meta
    } else {
        let mut inferred = metadata(&src, path, json!({}))?;
        capabilities::declare(&src, &mut inferred)?;
        inferred
    };
    let mut report = compatibility(&src, &meta, path, bytes.len(), &caps)?;
    report["sidecar"] = json!(if present { "validated" } else { "absent" });
    report["file_identity"] = json!(identity);
    if opts["strict"] == true || present {
        require_supported(&report)?;
    }
    if let Some(tool) = exe {
        report["engine_glb"] = capabilities::validate_file(tool, path)?;
        if present {
            report["engine_sidecar"] = capabilities::validate_file(tool, &sidecar)?;
        }
        report["engine_import_verified"] = json!("verified");
    }
    Ok(report)
}
