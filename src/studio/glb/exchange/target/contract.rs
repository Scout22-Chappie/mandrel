//! Closed v1 sidecar objects. External Draft 2020-12 validation is a separate
//! acceptance step; this checks the wire contract and resolved GLB references.
use super::*;

fn scalar(v: &Value, key: &str) -> Result<Q> {
    if !v.is_number() {
        return Err(error(format!("expected number for {key}")));
    }
    Q::deserialize(v).map_err(error)
}
fn vector<const N: usize>(v: &Value, key: &str) -> Result<[Q; N]> {
    if !v
        .as_array()
        .is_some_and(|a| a.len() == N && a.iter().all(Value::is_number))
    {
        return Err(error(format!("expected {N} numbers for {key}")));
    }
    let mut result = [ZERO; N];
    for (i, x) in result.iter_mut().enumerate() {
        *x = scalar(&v[i], key)?;
    }
    Ok(result)
}
fn transform(item: &Value) -> Result<()> {
    if let Some(t) = item.get("translation") {
        vector::<3>(t, "translation")?;
    }
    if let Some(s) = item.get("scale")
        && vector::<3>(s, "scale")?.contains(&ZERO)
    {
        return Err(error("singular scale"));
    }
    if let Some(q) = item.get("rotation") {
        let r = vector::<4>(q, "rotation")?;
        if r.iter().any(|x| x.abs() > ONE)
            || (r.into_iter().map(|x| x * x).fold(ZERO, |a, b| a + b) - ONE).abs()
                > ONE / num(10000)
        {
            return Err(error("expected unit XYZW rotation"));
        }
    }
    Ok(())
}
fn physics(value: &Value) -> Result<()> {
    object(
        value,
        "physics",
        &[
            "motion",
            "density",
            "friction",
            "restitution",
            "group",
            "mask",
            "trigger",
        ],
    )?;
    if value
        .get("motion")
        .is_some_and(|v| !matches!(v.as_str(), Some("dynamic" | "static" | "kinematic")))
        || value.get("trigger").is_some_and(|v| !v.is_boolean())
    {
        return Err(error("invalid physics motion or trigger"));
    }
    for key in ["density", "friction", "restitution"] {
        if let Some(v) = value.get(key) {
            let x = scalar(v, key)?;
            if x < ZERO || (key == "density" && x == ZERO) || (key == "restitution" && x > ONE) {
                return Err(error(format!("invalid physics.{key}")));
            }
        }
    }
    for key in ["group", "mask"] {
        if let Some(v) = value.get(key)
            && number(v, key)? == 0
            && key == "group"
        {
            return Err(error("physics.group must be positive"));
        }
    }
    Ok(())
}
fn collider(doc: &Value, c: &Value, meta: &Value) -> Result<()> {
    let kind = text(&c["type"], "collider.type")?;
    let mut keys = vec!["name", "node", "type", "translation", "rotation", "scale"];
    match kind {
        "box" => {
            keys.push("half_extents");
            if vector::<3>(&c["half_extents"], "half_extents")?
                .iter()
                .any(|&x| x <= ZERO)
            {
                return Err(error("box half_extents must be positive"));
            }
        }
        "sphere" | "capsule" => {
            keys.push("radius");
            if scalar(&c["radius"], "radius")? <= ZERO {
                return Err(error("radius must be positive"));
            }
            if kind == "capsule" {
                keys.push("height");
                if scalar(&c["height"], "height")? <= ZERO {
                    return Err(error("capsule height must be positive"));
                }
            }
        }
        "convex_hull" | "triangle_mesh" => {
            keys.push("mesh");
            if doc["meshes"].get(field(c, "mesh")?).is_none() {
                return Err(error("collider mesh out of range"));
            }
            if kind == "triangle_mesh" && meta["physics"]["motion"] == "dynamic" {
                return Err(error("dynamic triangle_mesh is unsupported"));
            }
        }
        _ => return Err(error(format!("unknown collider type {kind}"))),
    }
    object(c, "collider", &keys)
}
pub(super) fn validate(src: &Source, meta: &Value, path: &Path) -> Result<()> {
    object(
        meta,
        "sidecar",
        &[
            "$schema",
            "schema_version",
            "asset_id",
            "asset_type",
            "source",
            "units",
            "coordinate_system",
            "scene",
            "lods",
            "colliders",
            "sockets",
            "anchors",
            "physics",
            "instances",
            "required_features",
            "optional_features",
            "budgets",
            "custom_properties",
        ],
    )?;
    let source = text(&meta["source"], "source")?;
    if meta["schema_version"] != SCHEMA
        || meta["units"] != units()
        || meta["coordinate_system"] != axes()
        || !source.ends_with(".glb")
        || source == ".glb"
        || source.contains([':', '/', '\\'])
        || Some(source) != path.file_name().and_then(|s| s.to_str())
    {
        return Err(error(
            "sidecar schema, units, coordinate system or relative GLB source mismatch",
        ));
    }
    text(&meta["asset_id"], "asset_id")?;
    text(&meta["asset_type"], "asset_type")?;
    if let Some(s) = meta.get("$schema") {
        text(s, "$schema")?;
    }
    if meta
        .get("custom_properties")
        .is_some_and(|p| !p.is_object())
    {
        return Err(error("custom_properties must be an object"));
    }
    if let Some(p) = meta.get("physics") {
        physics(p)?;
    }
    if let Some(roots) = meta.get("instances") {
        let items = array(roots)?;
        if !(1..=65536).contains(&items.len()) {
            return Err(error("expected 1..65536 prefab instances"));
        }
        for item in items {
            object(item, "instance", &["translation", "rotation", "scale"])?;
            transform(item)?;
        }
    }
    for key in ["sockets", "anchors", "colliders"] {
        let mut names = BTreeSet::new();
        for item in list(meta, key)? {
            let name = text(&item["name"], key)?;
            if !names.insert(name) {
                return Err(error(format!("duplicate {key} name {name}")));
            }
            if key == "colliders" {
                collider(&src.doc, item, meta)?;
            } else {
                object(
                    item,
                    key,
                    &["name", "node", "translation", "rotation", "scale"],
                )?;
            }
            if let Some(n) = item.get("node")
                && src.doc["nodes"].get(number(n, "node")?).is_none()
            {
                return Err(error(format!("missing node {n} for {key}.{name}")));
            }
            transform(item)?;
        }
    }
    Ok(())
}
