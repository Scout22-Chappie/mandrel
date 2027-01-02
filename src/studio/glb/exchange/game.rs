//! File-based production operations. The CLI, MCP, and Studio all use this
//! entry point, including the staged publication and read-back policy.
use super::*;
use std::borrow::Cow;

const ACTIONS: [(&str, &str, &str); 5] = [
    (
        "inspect-runtime-budget",
        "inspect_runtime_budget",
        "Inspect submitted and unique geometry, rig, textures and GPU bytes. Options are inclusive integer maxima.",
    ),
    (
        "generate-lod",
        "generate_lod",
        "Produce constrained GLB levels. Mesh-local bind-pose error is in metres.",
    ),
    (
        "generate-collision",
        "generate_collision",
        "Fit world-space colliders in metres and report sampled error.",
    ),
    (
        "optimize",
        "optimize",
        "Game profile: compact index storage, preserving vertex order and scene bindings.",
    ),
    (
        "validate-target",
        "validate_target",
        "Check GLB, StrataWeave v1 sidecar, file identity and capabilities. Static checks do not verify engine import.",
    ),
];
pub(crate) fn is_cli(name: &str) -> bool {
    ACTIONS.iter().any(|a| a.0 == name)
}
pub(crate) fn actions() -> impl Iterator<Item = &'static str> {
    ACTIONS.iter().map(|a| a.1)
}
pub(crate) fn is_tool(name: &str) -> bool {
    actions().any(|a| a == name)
}
fn writes(action: &str) -> bool {
    matches!(action, "generate_lod" | "generate_collision" | "optimize")
}
pub(crate) fn tools() -> impl Iterator<Item = Value> {
    ACTIONS.into_iter().map(|(_, name, description)| {
        let positive = json!({"type":"integer","minimum":1});
        let limit = json!({"type":"number","minimum":0});
        let options = match name {
            "inspect_runtime_budget" => budget::schema(),
            "generate_collision" => json!({"type":"object","additionalProperties":false,"properties":{
                "kind":{"enum":["box","sphere","capsule","convex_hull","compound","static_triangle_mesh"]},
                "usage":{"enum":["static","dynamic","trigger","query"]},"nodes":{"type":"array","items":{"type":"integer","minimum":0},"uniqueItems":true},
                "max_colliders":positive,"max_parts":positive,"max_vertices":positive,"max_triangles":positive,
                "min_thickness_m":{"type":"number","exclusiveMinimum":0},"max_error_m":limit}}),
            "generate_lod" => {
                let level = json!({"type":"object","additionalProperties":false,"properties":{"target_triangles":positive,"ratio":{"type":"number","exclusiveMinimum":0,"maximum":1},"max_error_m":limit}});
                let mut options = level.clone();
                options["properties"]["levels"] = json!({"type":"array","minItems":1,"items":level});
                options
            }
            "validate_target" => json!({"type":"object","additionalProperties":false,"properties":{"target":{"const":"strataweave"},"strict":{"type":"boolean"},"capabilities":{"type":"string","minLength":1}}}),
            _ => json!({"type":"object","additionalProperties":false,"properties":{"profile":{"const":"game"}}}),
        };
        let mut properties = json!({"path":{"type":"string","minLength":1},"options":options});
        if writes(name) {
            properties["output"] = json!({"type":"string","minLength":1});
            properties["dry_run"] = json!({"type":"boolean","default":false});
        }
        let (result, ty) = match name {
            "generate_lod" => ("lods", "array"),
            "generate_collision" => ("colliders", "array"),
            "inspect_runtime_budget" => ("metrics", "object"),
            "validate_target" => ("unsupported_features", "array"),
            _ => ("index_bytes_saved", "integer"),
        };
        json!({"name":name,"description":description,
            "inputSchema":{"type":"object","additionalProperties":false,"required":["path"],"properties":properties},
            "outputSchema":{"type":"object","properties":{(result):{"type":ty},"status":{"type":"string"},"passed":{"type":"boolean"},"files":{"type":"array"},"error":{"type":"object"}}}})
    })
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    path: PathBuf,
    output: Option<PathBuf>,
    #[serde(default = "empty")]
    options: Value,
    #[serde(default)]
    dry_run: bool,
}
fn empty() -> Value {
    json!({})
}
pub(crate) fn call(name: &str, args: Value) -> Result<Value> {
    let request: Request = serde_json::from_value(args).map_err(error)?;
    run(
        name,
        &request.path,
        request.output.as_deref(),
        &request.options,
        request.dry_run,
    )
}
pub(crate) fn cli(args: &[String]) -> Result<Value> {
    let action = ACTIONS.iter().find(|a| a.0 == args[0]).unwrap().1;
    let path = args
        .get(1)
        .filter(|s| !s.starts_with('-'))
        .ok_or_else(|| error("expected asset path"))?;
    let mut output = None;
    let mut opts = empty();
    let mut executable = None;
    let mut seen = BTreeSet::new();
    let mut args = args[2..].iter();
    let mut inputs = Inputs::tracked();
    while let Some(k) = args.next() {
        if !seen.insert(k.as_str()) {
            return Err(error(format!("duplicate {k}")));
        }
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with('-'))
                .ok_or_else(|| error(format!("expected value for {k}")))
        };
        match k.as_str() {
            "-o" if writes(action) => output = Some(Path::new(value()?)),
            "--dry-run" if writes(action) => (),
            "--config"
                if matches!(
                    action,
                    "generate_lod" | "generate_collision" | "inspect_runtime_budget"
                ) =>
            {
                opts = strict_json(&inputs.read(value()?.as_ref())?)?
            }
            "--strict" if action == "validate_target" => opts["strict"] = json!(true),
            "--target" if action == "validate_target" => opts["target"] = json!(value()?),
            "--capabilities" if action == "validate_target" => {
                opts["capabilities"] = json!(value()?)
            }
            "--sw-asset" if action == "validate_target" => executable = Some(Path::new(value()?)),
            "--profile" if action == "optimize" => opts["profile"] = json!(value()?),
            _ => return Err(error(format!("unexpected {action} option {k}"))),
        }
    }
    // Only the process owner can select an executable. Never take a program
    // path from an asset, Studio job or remote MCP request.
    if let Some(exe) = executable {
        return target::validate(path.as_ref(), &opts, &mut inputs, Some(exe));
    }
    process(
        action,
        path.as_ref(),
        output,
        &opts,
        seen.contains("--dry-run"),
        inputs,
    )
}
pub(crate) fn run(
    action: &str,
    path: &Path,
    output: Option<&Path>,
    options: &Value,
    dry_run: bool,
) -> Result<Value> {
    process(action, path, output, options, dry_run, Inputs::tracked())
}
pub(super) fn inspect(src: &Source, options: &Value) -> Result<Value> {
    let report = budget::inspect(src, options)?;
    if report["passed"] != true {
        return Err(
            Error::new("runtime_budget_exceeded", "runtime maxima exceeded").details(report),
        );
    }
    Ok(report)
}
fn process(
    action: &str,
    path: &Path,
    output: Option<&Path>,
    options: &Value,
    dry_run: bool,
    mut inputs: Inputs,
) -> Result<Value> {
    if !is_tool(action)
        || !options.is_object()
        || (!writes(action) && (output.is_some() || dry_run))
    {
        return Err(error(format!("invalid runtime request for {action}")));
    }
    if action == "validate_target" {
        return target::validate(path, options, &mut inputs, None);
    }
    let src = open_validated(path, &mut inputs)?;
    let default = path.with_extension(match action {
        "generate_collision" => "collision.json",
        "generate_lod" => "lod1.glb",
        _ => "game.glb",
    });
    let dest = output.unwrap_or(&default);
    let mut pkg = match action {
        "inspect_runtime_budget" => return inspect(&src, options),
        "generate_collision" => {
            if ext(dest)? != "json" {
                return Err(error("collision output must be .json"));
            }
            let report = collider::generate(&src, options)?;
            let data = serde_json::to_vec_pretty(&report).map_err(error)?;
            Package {
                report,
                files: vec![(dest.into(), data)],
            }
        }
        "generate_lod" => {
            if ext(dest)? != "glb" {
                return Err(error("LOD output must be .glb"));
            }
            lod::generate(&src, options, dest)?
        }
        "optimize" => {
            if ext(path)? != "glb"
                || ext(dest)? != "glb"
                || !(options == &json!({}) || options == &json!({"profile":"game"}))
            {
                return Err(error("optimize requires GLB input/output and profile game"));
            }
            optimize(src, dest)?
        }
        _ => unreachable!(),
    };
    pkg.report["input"] = json!(path);
    pkg.report["output"] = json!(dest);
    policy::deliver(pkg, inputs, None, dry_run, false, false)
}

// Repack only index streams. An accessor can be shared across primitives;
// never change a vertex/instance attribute even if used also as indices.
fn optimize(src: Source, dest: &Path) -> Result<Package> {
    let mut pkg = Package::new(dest);
    scene::attributes_report(&src.doc, "glb", &mut pkg)?;
    let mut protected = scene::attributes(&src.doc)?;
    for n in list(&src.doc, "nodes")? {
        if let Some(attrs) = n["extensions"]["EXT_mesh_gpu_instancing"]["attributes"].as_object() {
            for value in attrs.values() {
                protected.insert(number(value, "attribute")?);
            }
        }
    }
    let mut indices = BTreeSet::new();
    for m in array(&src.doc["meshes"])? {
        for p in array(&m["primitives"])? {
            if let Some(i) = p.get("indices") {
                indices.insert(number(i, "indices")?);
            }
        }
    }
    let mut packed = Vec::new();
    let mut updates = Vec::new();
    let mut saved = 0usize;
    for &id in indices.difference(&protected) {
        let s = src.stream(id)?;
        // 0xffff is reserved by the glTF primitive restart rule.
        if s.kind != 5125
            || (0..s.count)
                .any(|i| u32::from_le_bytes(s.row(i).try_into().unwrap()) >= u16::MAX as u32)
        {
            continue;
        }
        let start = packed.len().next_multiple_of(4);
        packed.resize(start, 0);
        for i in 0..s.count {
            packed.extend_from_slice(&s.row(i)[..2]);
        }
        updates.push((id, start, s.count));
        saved += 2 * s.count;
    }
    let mut doc = src.doc;
    for &(id, start, count) in &updates {
        let a = &doc["accessors"][id];
        let mut view = doc["bufferViews"][field(a, "bufferView")?].clone();
        view["buffer"] = json!(1);
        view["byteOffset"] = json!(start);
        view["byteLength"] = json!(count * 2);
        remove(&mut view, "byteStride");
        let new = push_array(&mut doc, "bufferViews", view);
        let a = &mut doc["accessors"][id];
        remove(a, "byteOffset");
        a["bufferView"] = json!(new);
        a["componentType"] = json!(5123);
    }
    pkg.report["index_bytes_saved"] = json!(saved);
    pkg.report["narrowed_accessors"] = json!(updates.iter().map(|u| u.0).collect::<Vec<_>>());
    pkg.report["changes_topology"] = json!(false);
    scene::export_buffers(
        doc,
        vec![Cow::Borrowed(&src.bytes[src.bin]), Cow::Owned(packed)],
        dest,
        pkg,
    )
}
