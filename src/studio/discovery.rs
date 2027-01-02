//! Studio, direct CLI queries and MCP read the same command schemas.
use super::*;
include!(concat!(env!("OUT_DIR"), "/studio_schema.rs"));

macro_rules! commands {
    ($($variant:ident : $module:ident),+) => {
        pub(super) enum Universal { $($variant(Box<$module::Op>)),+ }
        impl Universal {
            pub(super) fn parse(name:&str, c:&Value)->Option<Result<Self>> {
                $(if $module::OPS.contains(&name) {
                    return Some(serde_json::from_value(c.clone()).map(Self::$variant).map_err(bad));
                })+
                None
            }
            pub(super) fn run(self,session:&mut Session)->Result<Value>{
                match self {$(Self::$variant(op)=>op.run(session)),+}
            }
            fn metadata(name:&str)->Option<Value> {
                $(if $module::OPS.contains(&name){return Some($module::describe(name));})+
                None
            }
        }
    }
}
commands!(Discovery:discovery, Overview:overview, Asset:asset, Selector:selector, Stack:stack, Solver:solver, Heal:heal, Fillet:fillet);

const OPS: &[&str] = &[
    "capabilities",
    "list_operations",
    "describe_operation",
    "describe_schema",
    "list_parameters",
    "list_examples",
    "query_limits",
    "query_supported_formats",
    "query_operation_support",
];
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Op {
    Capabilities,
    ListOperations {
        cursor: Option<usize>,
        limit: Option<usize>,
    },
    DescribeOperation {
        name: String,
    },
    DescribeSchema {
        name: String,
    },
    ListParameters {
        name: String,
    },
    ListExamples {
        name: String,
    },
    QueryLimits,
    QuerySupportedFormats,
    QueryOperationSupport(support::Request),
}

pub(crate) fn direct(name: &str) -> bool {
    OPS.contains(&name) || name == "query_asset_capabilities"
}

pub(crate) fn tools() -> impl Iterator<Item = Value> {
    OPS.iter()
        .copied()
        .chain(["query_asset_capabilities"])
        .map(|name| {
            let mut schema = schema(name).expect("registered operation");
            schema["properties"].as_object_mut().unwrap().remove("op");
            schema["required"]
                .as_array_mut()
                .unwrap()
                .retain(|v| v != "op");
            let metadata = Universal::metadata(name).unwrap();
            json!({"name":name,"description":metadata["description"],"inputSchema":schema,"outputSchema":contracts::output(name)})
        })
}

pub(crate) fn cli(args: &[String]) -> Result<Value> {
    let name = &args[0];
    let input = match (name.as_str(), &args[1..]) {
        ("query_operation_support", [request]) => {
            strict_json(&crate::script::read(Path::new(request))?)?
        }
        ("query_operation_support", [path, operation, options @ ..]) => {
            let mut input = json!({"path":path,"operation":operation});
            let options = if let Some((target, flags)) =
                options.split_first().filter(|(t, _)| !t.starts_with("--"))
            {
                input["target_format"] = json!(target);
                flags
            } else {
                options
            };
            match options {
                [] => (),
                [flag] if flag == "--strict" => input["strict"] = json!(true),
                _ => {
                    return Err(bad(
                        "query_operation_support <asset> <operation> [target_format] [--strict] | <request.json>",
                    ));
                }
            }
            input
        }
        (_, []) => json!({}),
        ("query_asset_capabilities", [p]) => json!({"path":p}),
        ("list_operations", [cursor, limit]) => {
            json!({"cursor":cursor.parse::<usize>().map_err(bad)?,"limit":limit.parse::<usize>().map_err(bad)?})
        }
        (_, [n]) => json!({"name":n}),
        _ => return Err(bad(crate::guide::HELP)),
    };
    call(&mut Session::default(), name, input)
}

pub(crate) fn call(session: &mut Session, name: &str, mut args: Value) -> Result<Value> {
    if !args.is_object() || args.get("op").is_some() {
        return Err(bad("expected operation arguments without op"));
    }
    args["op"] = json!(name);
    session
        .dispatch(&args, false)
        .map_err(|e| failure(e, 0, &args, "not_started"))
}

pub(super) fn read_only(name: &str) -> bool {
    direct(name)
        || overview::OPS.contains(&name)
        || fillet::OPS.contains(&name) && !fillet::edits(name)
        || matches!(
            name,
            "runtime_asset"
                | "asset_fidelity"
                | "selector_frame"
                | "selector_query"
                | "selector_list"
                | "stack_query"
                | "stack_compare"
                | "diagnose_mesh"
                | "propose_repair"
        )
}

pub(super) fn previewable(name: &str) -> bool {
    matches!(
        name,
        "set_positions"
            | "region"
            | "form"
            | "blockout"
            | "node_edit"
            | "restore_region"
            | "mesh_edit"
            | "repair"
            | "native_edit"
            | "modify_region"
            | "move"
            | "adaptive_refine"
            | "rebuild"
            | "retopology"
            | "redline_edit"
            | "align_step"
            | "selector_apply"
            | "asset_edit"
            | "solve_constraints"
            | "heal_mesh"
    ) || fillet::OPS.contains(&name)
        || stack::OPS.contains(&name) && !read_only(name)
}

pub(super) fn failure(mut e: Error, i: usize, c: &Value, rollback: &str) -> Error {
    let name = c["op"].as_str();
    e.message = format!("operation {i} {}: {}", c["op"], e.message);
    if e.part_id.is_none() {
        e.part_id = c["id"].as_str().or(c["part"].as_str()).map(str::to_owned);
    }
    let d = e.details.get_or_insert_with(|| Box::new(json!({})));
    if !d.is_object() {
        **d = json!({"evidence":d.take()});
    }
    let m = d.as_object_mut().unwrap();
    m.insert("operation".into(), json!(name));
    m.insert("rollback_status".into(), json!(rollback));
    m.entry("location")
        .or_insert_with(|| json!({"step":i,"key":c["key"]}));
    m.entry("object_id")
        .or_insert_with(|| c["key"].get("node").unwrap_or(&c["node"]).clone());
    m.entry("part_id").or_insert_with(|| json!(e.part_id));
    let field = ["unknown field `", "missing field `", "duplicate field `"]
        .iter()
        .find_map(|prefix| {
            e.message
                .split_once(prefix)?
                .1
                .split_once('`')
                .map(|(k, _)| k)
        });
    m.entry("parameter")
        .or_insert_with(|| json!(field.unwrap_or("op")));
    let parameter = m["parameter"].as_str().unwrap_or("op");
    let actual = c[parameter].clone();
    m.entry("actual").or_insert(actual);
    m.entry("expected").or_insert_with(|| {
        json!(if field.is_some() {
            "use only fields declared by describe_schema; include all required fields"
        } else {
            "registered command matching its schema and current revision"
        })
    });
    m.entry("recoverable").or_insert_with(|| json!(true));
    // Suggestions must run in a fresh client. A rollback may have removed
    // the only open operation, so keep revision-dependent actions separate.
    if let Some(n) = name {
        if e.code == "revision_mismatch" && n == "scene_query" {
            m.entry("recovery_actions").or_insert_with(||json!(["Restore the intended scene, then restart scene_query without cursor or revision."]));
        } else if support::needs_region(n) || matches!(n, "asset_edit" | "save") {
            m.entry("recovery_actions").or_insert_with(||json!(["Open the intended revision and query_asset_capabilities before retrying the edit."]));
        }
    }
    m.entry("suggestions").or_insert_with(|| {
        if let Some(n) = name.filter(|n| NAMES.contains(n)) {
            json!([{"op":"describe_operation","name":n}])
        } else {
            json!([{"op":"list_operations"}])
        }
    });
    e
}

fn schema(name: &str) -> Result<Value> {
    if solver::OPS.contains(&name) || stack::OPS.contains(&name) {
        return Ok(Universal::metadata(name).unwrap()["inputSchema"].take());
    }
    let encoded = generated_schema(name).ok_or_else(|| {
        Error::new(
            "unknown_operation",
            format!("unknown Studio operation {name}"),
        )
    })?;
    let mut schema: Value = serde_json::from_str(encoded).map_err(bad)?;
    if name == "asset_edit" {
        schema["properties"]["strict"]["default"] = json!(true);
        schema["properties"]["edits"]["minItems"] = json!(1);
    }
    if matches!(name, "scene_query" | "list_operations") {
        schema["properties"]["limit"] = json!({"type":"integer","minimum":1,"maximum":256,"default":if name=="scene_query"{32}else{64}});
    }
    contracts::parameters(name, &mut schema);
    Ok(schema)
}

#[test]
fn published_examples_are_accepted_by_the_command_parser() {
    for &name in NAMES {
        let desc = operation(name).unwrap();
        if name == "resume_alignment" {
            assert_eq!(desc["example_from"], "/error/details/recovery/resume");
            continue;
        }
        let examples = desc["examples"].as_array().unwrap();
        assert!(!examples.is_empty(), "{name}: missing examples");
        for example in examples {
            alignment::parse_command(example).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            for key in desc["inputSchema"]["required"].as_array().unwrap() {
                assert!(
                    example.get(key.as_str().unwrap()).is_some(),
                    "{name}: missing {key}"
                );
            }
        }
    }
}

fn describe(name: &str) -> Value {
    let purpose = match name {
        "capabilities" => "Discover Mandrel command families, precision and entry points",
        "list_operations" => "Page Studio operation names by zero-based cursor and limit (1..256)",
        "describe_operation" => "Read the input schema, effects and examples of an operation",
        "describe_schema" => "Read the generated input schema for a Studio operation",
        "list_parameters" => "Read required and optional operation parameters with units",
        "list_examples" => "Return documented command examples for the named operation",
        "query_limits" => "Read resource bounds and units",
        "query_supported_formats" => "List exchange formats and editing restrictions",
        "query_operation_support" => {
            "Assess an operation or trial a complete editable command on a path or active revision; report prerequisites, resource estimates and delivery losses without committing."
        }
        _ => unreachable!(),
    };
    let mut example = json!({"op":name});
    if name == "query_operation_support" {
        example = json!({"op":name,"operation":"save","path":"source.mgb","target_format":"glb"});
    }
    if matches!(
        name,
        "describe_operation" | "describe_schema" | "list_parameters" | "list_examples"
    ) {
        example["name"] = json!("move");
    }
    json!({"description":purpose,"example":example})
}

fn existing(name: &str) -> Value {
    let key = json!({"node":0,"primitive":0});
    let (what, args) = match name {
        "runtime_asset" => (
            "Inspect, validate or produce runtime files from an independent asset path. Must be last; cannot preview or replay.",
            json!({"action":"inspect_runtime_budget","path":"asset.glb","options":{}}),
        ),
        "open" => (
            "Open a scene for sparse edits",
            json!({"path":"source.mgb"}),
        ),
        "native_open" => ("Open editable project JSON", json!({"path":"scene.json"})),
        "native_edit" => (
            "Replace existing JSON pointers and re-evaluate the project",
            json!({"changes":[{"pointer":"/parts/0/shape/size/0","value":2}]}),
        ),
        "query" => (
            "Read source-index geometry at bind pose or an animation sample",
            json!({"key":key,"vertices":[0],"faces":[0]}),
        ),
        "region" => (
            "Select source vertices and locks",
            json!({"key":key,"vertices":[0,1,2],"lock_boundary":false}),
        ),
        "move" => (
            "Deform unlocked vertices, optionally weighted",
            json!({"motion":{"kind":"translate","delta_mm":[0,1,0]}}),
        ),
        "mesh_edit" => (
            "Edit selected topology and transfer attributes",
            json!({"action":{"kind":"subdivide","faces":[0]}}),
        ),
        "node_edit" => (
            "Change a node or isolate an instance",
            json!({"node":0,"action":{"kind":"isolate"}}),
        ),
        "inspect_defects" => ("Inspect triangle defects", json!({"key":key})),
        "checkpoint" | "branch" => ("Name the current snapshot", json!({"name":"before"})),
        "checkout" | "version_diff" | "restore_region" => {
            ("Use a named revision", json!({"name":"before"}))
        }
        "preview" => (
            "Execute an editable command in a disposable transaction",
            json!({"command":{"op":"move","motion":{"kind":"translate","delta_mm":[0,1,0]}}}),
        ),
        "session_save" | "session_load" => (
            "Persist or replay the session log",
            json!({"path":"session.json"}),
        ),
        "native_save" => (
            "Persist an editable project beside its input",
            json!({"path":"edited.json"}),
        ),
        "save" | "finish_asset" => (
            "Write a new asset; no quality preset by default",
            json!({"path":"edited.mgb"}),
        ),
        "resume_alignment" => {
            return json!({"description":"Replay a measured alignment recovery from its original frozen checkpoint","example_from":"/error/details/recovery/resume","documentation":"docs/STUDIO.md"});
        }
        _ => {
            static EXAMPLES: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| {
                serde_json::from_str(include_str!("../../examples/universal/commands.json"))
                    .expect("Studio examples")
            });
            let mut meta =
                json!({"description":name.replace('_'," "),"documentation":"docs/STUDIO.md"});
            if let Some(args) = EXAMPLES.get(name) {
                meta["example"] = args.clone();
                meta["example"]["op"] = json!(name);
            }
            return meta;
        }
    };
    let mut example = args;
    example["op"] = json!(name);
    json!({"description":what,"example":example})
}

pub(super) fn operation(name: &str) -> Result<Value> {
    let input = schema(name)?;
    let mut info = Universal::metadata(name).unwrap_or_else(|| existing(name));
    let preview = previewable(name);
    let write = matches!(
        name,
        "native_save"
            | "runtime_asset"
            | "save"
            | "session_save"
            | "finish_asset"
            | "save_verified"
            | "path_save"
            | "freeze_contract"
            | "review"
            | "review_auto"
            | "review_crop"
            | "review_overlay"
            | "texture_review"
            | "redline_reverse"
            | "redline_compare"
            | "path_material"
            | "redline_query"
            | "image_evidence"
            | "material_from_reference"
            | "compare"
            | "verify_artifact"
            | "fit"
    );
    let topology = matches!(
        name,
        "mesh_edit"
            | "rebuild"
            | "retopology"
            | "native_edit"
            | "form"
            | "blockout"
            | "adaptive_refine"
            | "repair"
            | "heal_mesh"
            | "repair_auto"
            | "build_from_reference"
            | "align_until"
            | "amend"
            | "solve_constraints"
    ) || stack::OPS.contains(&name) && !read_only(name);
    let map = info.as_object_mut().unwrap();
    map.entry("changes_topology").or_insert(json!(topology));
    map.entry("undoable").or_insert(json!(
        preview
            || matches!(
                name,
                "checkout" | "redo" | "camera_lock" | "redline_draw" | "amend"
            )
    ));
    map.entry("outputSchema")
        .or_insert_with(|| contracts::output(name));
    map.entry("preconditions")
        .or_insert_with(|| contracts::preconditions(name));
    map.entry("affects_attributes").or_insert(json!(
        topology || matches!(name, "asset_edit" | "node_edit" | "move" | "set_positions")
    ));
    map.entry("side_effects").or_insert(json!(if write {
        "file_output"
    } else if read_only(name)
        || matches!(
            name,
            "query"
                | "native_query"
                | "help"
                | "version_diff"
                | "preview"
                | "diff"
                | "pick"
                | "inspect_defects"
                | "collision"
        )
    {
        "read_only"
    } else {
        "session"
    }));
    contracts::annotate(name, map, write);
    if !map.contains_key("example") && input["required"].as_array().is_some_and(|r| r.len() == 1) {
        map.insert("example".into(), json!({"op":name}));
    }
    let mut examples = info.get("example").cloned().into_iter().collect::<Vec<_>>();
    if name == "mesh_edit" {
        examples.extend(contracts::mesh_examples());
    }
    info["examples"] = Value::Array(examples);
    info["inputSchema"] = input;
    info["name"] = json!(name);
    info["version"] = json!(env!("CARGO_PKG_VERSION"));
    info["previewable"] = json!(preview);
    Ok(info)
}

impl Op {
    fn run(self, session: &mut Session) -> Result<Value> {
        match self {
            Self::QueryOperationSupport(request) => request.run(session),
            Self::Capabilities => Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"operations":NAMES.len(),"discovery":OPS.iter().copied().chain(["query_asset_capabilities"]).collect::<Vec<_>>(),"entry_points":["studio","mcp","skills","query_asset_capabilities","query_operation_support","runtime_asset"],"runtime_operations":contracts::runtime_actions(),"fillet_operations":fillet::OPS,"precision":"Q127.128","native_units":"m","studio_units":"mm","quality":"opt-in"}),
            ),
            Self::ListOperations { cursor, limit } => {
                let (start, n) = (cursor.unwrap_or(0), limit.unwrap_or(64));
                if start > NAMES.len() || !(1..=256).contains(&n) {
                    return Err(bad("invalid cursor or limit; limit is 1..256"));
                }
                let end = (start + n).min(NAMES.len());
                Ok(
                    json!({"operations":&NAMES[start..end],"total":NAMES.len(),"cursor":(end<NAMES.len()).then_some(end)}),
                )
            }
            Self::DescribeOperation { name } => operation(&name),
            Self::DescribeSchema { name } => schema(&name),
            Self::ListParameters { name } => {
                let mut s = schema(&name)?;
                s["properties"].as_object_mut().unwrap().remove("op");
                s["required"].as_array_mut().unwrap().retain(|k| k != "op");
                Ok(json!({"name":name,"parameters":s["properties"],"required":s["required"]}))
            }
            Self::ListExamples { name } => {
                let mut info = operation(&name)?;
                let examples = info["examples"].take();
                Ok(json!({"name":name,"examples":examples,"example_from":info["example_from"]}))
            }
            Self::QueryLimits => Ok(
                json!({"render_size_px":[64,4096],"motion_megapixels":128,"preview_fps":[1,240],"details_bytes":16777216,"studio_page":[1,256],"native_length":"m","studio_length":"mm","angles":"degrees unless specified","precision":"Q127.128"}),
            ),
            Self::QuerySupportedFormats => Ok(
                json!({"native":["json","rhai","mgb","mobj","mmtl"],"native_open":["json"],"studio_open":["mgb","glb","gltf","obj","mobj","stl","ply"],"studio_save":["mgb","glb","gltf","obj","stl","ply"],"static_only":["obj","mobj","stl","ply"],"textures":["png","jpeg","webp","bmp","tga","tiff","exr","hdr","dds","ktx2","basis"],"presets":["blender","maya","3ds_max","substance_painter","three_js","unity","unreal_engine","godot","strataweave"],"limitations":"docs/EXCHANGE.md"}),
            ),
        }
    }
}
