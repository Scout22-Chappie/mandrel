//! Semantics not expressible by the serde type projection in build.rs.
use super::*;

pub(super) fn runtime_actions() -> Value {
    json!(exchange::game::actions().collect::<Vec<_>>())
}

pub(super) fn mesh_examples() -> impl Iterator<Item = Value> {
    [
        json!({"kind":"solidify","faces":[0,1],"thickness_mm":2}),
        json!({"kind":"grid_fill","ring":[0,1,2,3,4,5,6,7],"span":2}),
        json!({"kind":"array","faces":[0,1],"count":3,"delta_mm":[100,0,0]}),
        json!({"kind":"decimate","faces":[0,1,2,3],"target_triangles":2,"max_error_mm":0}),
        json!({"kind":"remesh","faces":[0,1],"max_edge_mm":10,"max_splits":256}),
        json!({"kind":"bridge","first":[0,1,2],"second":[3,4,5],"segments":2}),
    ]
    .into_iter()
    .map(|action| json!({"op":"mesh_edit","action":action}))
}

pub(super) fn parameters(name: &str, schema: &mut Value) {
    if fillet::OPS.contains(&name) {
        return fillet::parameters(name, schema);
    }
    let p = &mut schema["properties"];
    if matches!(name, "query_operation_support" | "save") {
        p["allow_loss"] = json!({"type":"array","items":{"enum":support::LOSSES},"uniqueItems":true,"description":"Allow only the listed loss IDs, even when strict is false."});
    }
    match name {
        "query_operation_support" => {
            p["target_format"] = json!({"enum":support::FORMATS,"description":"Delivery extension. Defaults to the requested save extension, otherwise JSON for native edits or MGB for imported assets."});
            p["operation"] = json!({"type":"string","enum":discovery::NAMES});
            p["command"] = json!({"type":"object","required":["op"],"properties":{"op":{"enum":discovery::NAMES}},"description":"Complete Studio command. Editable commands run on a disposable revision. Must agree with operation if supplied."});
            schema["anyOf"] = json!([{"required":["operation"]},{"required":["command"]}]);
        }
        "runtime_asset" => {
            let mut actions = vec![];
            let mut choices = vec![];
            for mut tool in exchange::game::tools() {
                let action = tool["name"].take();
                let mut fields = tool["inputSchema"]["properties"].take();
                fields["action"] = json!({"const":action});
                if fields.get("output").is_none() {
                    fields["output"] = json!(false);
                    fields["dry_run"] = json!({"const":false});
                }
                actions.push(action);
                choices.push(json!({"properties":fields,"description":tool["description"]}));
            }
            p["action"]["enum"] = Value::Array(actions);
            p["options"] = json!({"type":"object","default":{},"description":"Action-specific parameters; see docs/GAME_ASSETS.md. No implicit use of the current revision."});
            schema["oneOf"] = Value::Array(choices);
        }
        "preview" | "estimate_effect" | "preview_operation" => {
            let names = discovery::NAMES
                .iter()
                .copied()
                .filter(|n| discovery::previewable(n))
                .collect::<Vec<_>>();
            p["command"] =
                json!({"type":"object","required":["op"],"properties":{"op":{"enum":names}}});
        }
        "scene_query" => {
            p["section"] = json!({"enum":["nodes","scenes","meshes","materials","textures","images","cameras","skins","animations","history","selections","constraints"],"default":"nodes"});
            p["fields"]["items"] = json!({"enum":["name","children","parent","mesh","skin","camera","extras","weights","local","world","geometry","attributes"]});
            p["fields"]["default"] = json!(["name", "children", "mesh", "skin"]);
            p["cursor"]["default"] = json!(0);
            schema["if"] = json!({"anyOf":[{"required":["fields"]},{"required":["object_ref"]}]});
            schema["then"] = json!({"properties":{"section":{"const":"nodes"}}});
        }
        "region" => {
            p["lock_boundary"]["default"] = json!(true);
            p["vertices"]["minItems"] = json!(1);
        }
        "spatial_relation" => {
            p["tolerance_mm"]["minimum"] = json!(0);
            p["tolerance_mm"]["default"] = json!(0);
            p["ground_y_mm"]["default"] = json!(0);
        }
        "selector_query" | "selector_apply" | "selector_list" => {
            p["limit"] = json!({"type":"integer","minimum":1,"maximum":4096,"default":256});
            if name != "selector_list" {
                p["domain"]["default"] = json!("vertex");
                schema["oneOf"] = json!([{"required":["expr"]},{"required":["selection_ref"]}]);
            }
        }
        "diagnose_mesh" => {
            p["limit"] = json!({"type":"integer","minimum":1,"maximum":4096,"default":32})
        }
        "repair_auto" => {
            p["candidates"]["minItems"] = json!(1);
            p["candidates"]["maxItems"] = json!(32);
            schema["oneOf"] = json!([{"required":["candidates"]},{"required":["policy"]}]);
        }
        "review_auto" => {
            p["size"] = json!({"type":"integer","minimum":64,"maximum":4096,"unit":"px"})
        }
        "mesh_edit" | "repair" => {
            for variant in p["action"]["oneOf"].as_array_mut().unwrap() {
                let fields = &mut variant["properties"];
                if fields.get("faces").is_some() {
                    fields["faces"]["minItems"] = json!(1);
                }
                if fields.get("wall_uv").is_some() {
                    fields["wall_uv"]["description"] = json!(
                        "[min,max] corners of a nondegenerate rectangle in the unit square for every UV set; required for textured wall generation."
                    );
                }
                match fields["kind"]["const"].as_str() {
                    Some("split_edge") => {
                        fields["t"]["exclusiveMinimum"] = json!(0);
                        fields["t"]["exclusiveMaximum"] = json!(1);
                    }
                    Some("bevel") => {
                        fields["segments"] =
                            json!({"type":"integer","minimum":1,"maximum":64,"default":1})
                    }
                    Some("bridge") => {
                        fields["segments"]["minimum"] = json!(1);
                        fields["segments"]["default"] = json!(1);
                    }
                    Some("decimate") => fields["max_error_mm"]["minimum"] = json!(0),
                    Some("remesh") => fields["max_edge_mm"]["exclusiveMinimum"] = json!(0),
                    _ => (),
                }
            }
        }
        _ => (),
    }
}

pub(super) fn preconditions(name: &str) -> Value {
    json!(match name {
        "query_asset_capabilities" | "query_operation_support" =>
            "readable path or active Studio revision",
        "runtime_asset" =>
            "readable input path; no pending Studio files; last command in the batch",
        "open" => "supported readable scene file; no pending outputs",
        "native_open" => "static JSON project with readable dependencies; no pending outputs",
        "native_edit" => "native_open and nonempty changes using existing JSON pointers",
        "native_save" => "active native project; new JSON file beside its input; last in batch",
        "native_query" | "validate" => "active native project",
        "asset_edit" =>
            "existing instance and streams; affected vertices unlocked in a matching region; nonempty unique writes",
        "asset_fidelity" =>
            "open mesh bindings with evaluable pose streams; compares the working revision to MGB, not to its pre-edit shape",
        "save" | "finish_asset" | "save_verified" =>
            "active scene; new output paths and existing parent directories; last in batch",
        "mesh_edit" | "rebuild" | "retopology" =>
            "indexed triangles and matching unlocked region; respect boundary, seam, thickness and attribute transfer constraints",
        "node_edit" =>
            "single imported scene without a frozen contract; action-specific animation and hierarchy constraints",
        "estimate_effect" | "preview_operation" | "preview" =>
            "a complete previewable command satisfying its own preconditions",
        "compare_revision" | "version_diff" | "checkout" =>
            "named checkpoint or branch in the active session",
        "scene_query" => "open scene; use a matching revision for stable pagination",
        "spatial_relation" => "two triangle bindings; camera space requires a locked camera",
        "help" | "reference_open" | "session_load" | "estimate_camera" | "analyze_reference" =>
            "no active scene required",
        _ if discovery::direct(name) => "no active scene required",
        _ if support::needs_region(name) => "active matching region with editable vertices",
        _ if name.starts_with("redline_") || name.starts_with("camera_") =>
            "active reference; image coordinates use the original raster",
        _ => "active Studio session; resolve source IDs and dependencies before editing",
    })
}

pub(super) fn annotate(name: &str, map: &mut serde_json::Map<String, Value>, write: bool) {
    let native = name.starts_with("native_") || matches!(name, "solve_constraints" | "validate");
    let read = map["side_effects"] == "read_only";
    map.entry("asset_types").or_insert_with(|| {
        if native {
            json!(["json"])
        } else if discovery::direct(name)
            && !matches!(name, "query_asset_capabilities" | "query_operation_support")
        {
            json!([])
        } else if matches!(name, "open" | "node_edit" | "asset_edit" | "runtime_asset") {
            json!(["mgb", "glb", "gltf", "obj", "mobj", "stl", "ply"])
        } else {
            json!(["json", "mgb", "glb", "gltf", "obj", "mobj", "stl", "ply"])
        }
    });
    map.entry("coordinate_space").or_insert_with(||json!(match name {
        "asset_edit"|"asset_fidelity"=>"asset-local attributes and source vertex slots; sampled pose error in world mm",
        "scene_query"=>"local transform translations in metres; world translations and geometry in mm",
        "spatial_relation"=>"world; local displacement in B's frame, camera displacement in locked camera frame",
        "move"=>"world by default; local or locked camera frame when the motion accepts space; screen uses pixels",
        "runtime_asset"=>"exchange coordinates, right-handed Y-up metres",
        _ if native=>"native project coordinates (metres)",
        _ if discovery::direct(name)=>"metadata; no transform applied",
        _=>"Studio world mm; source indices zero based; screen pixels from top left",
    }));
    map.entry("units").or_insert_with(||json!({"length":if native || name=="runtime_asset" {"m"}else{"mm"},"native_length":"m","position_morph_delta":"m","angle":"deg","time":"s","image":"px","uv":"dimensionless","memory":"bytes"}));
    map.entry("postconditions").or_insert_with(||json!(match name {
        "query_operation_support"=>"No files or revision changes. Check supported, ready, checked and loss_ids before applying the exact command.",
        "runtime_asset"=>"Independent runtime report or files; dry_run publishes nothing; Studio revision and replay log unchanged.",
        "save"=>"Publishes the working scene and referenced resources only after loss authorization. No implicit quality certification.",
        "mesh_edit"|"rebuild"=>"Updated topology in source-slot space. Insertions append; removals compact on save. Inspect asset_fidelity before delivery.",
        "asset_edit"=>"Only requested bindings are patched. Shared geometry separates on write when necessary.",
        "open"|"native_open"=>"Replaces the active scene, history and selection state.",
        _ if read=>"Returns evidence without changing the Studio revision.",
        _ if write=>"Reports the requested delivery or evidence. File output is not undoable.",
        _=>"Updates session state on success; a failed batch rolls back the session.",
    }));
    map.entry("error_codes").or_insert_with(|| match name {
        "query_operation_support" | "save" => json!([
            "invalid_studio",
            "unknown_operation",
            "io",
            "invalid_exchange",
            "unsupported_exchange",
            "operation_unavailable",
            "operation_loss"
        ]),
        "scene_query" => json!(["invalid_studio", "revision_mismatch"]),
        "describe_schema" | "describe_operation" | "list_parameters" | "list_examples" => {
            json!(["invalid_studio", "unknown_operation"])
        }
        "runtime_asset" => json!([
            "invalid_studio",
            "io",
            "invalid_exchange",
            "unsupported_exchange",
            "runtime_budget_exceeded"
        ]),
        "open" | "query_asset_capabilities" => json!([
            "invalid_studio",
            "io",
            "invalid_exchange",
            "unsupported_exchange"
        ]),
        "native_edit" | "mesh_edit" | "repair" => {
            json!(["invalid_studio", "binding_invalid", "constraint_conflict"])
        }
        _ if write || native => json!(["invalid_studio", "io"]),
        _ => json!(["invalid_studio"]),
    });
    let mut actions = vec![json!({"op":"describe_schema","name":name})];
    if name == "scene_query" {
        actions.push(json!({"op":"scene_query"}));
    }
    if support::needs_region(name)
        || matches!(
            name,
            "asset_edit" | "save" | "asset_fidelity" | "query_operation_support"
        )
    {
        actions.push(json!({"op":"query_asset_capabilities"}));
    }
    if native && name != "native_open" {
        actions.push(json!({"op":"native_query"}));
    }
    map.insert("recovery_actions".into(), Value::Array(actions));
}

// Optional fields describe mode-dependent results. Never require a field absent in another mode.
pub(super) fn output(name: &str) -> Value {
    let fields = match name {
        "capabilities" => {
            "version:string operations:integer discovery:array entry_points:array runtime_operations:array fillet_operations:array precision:string native_units:string studio_units:string quality:string"
        }
        "describe_operation" => {
            "name:string version:string inputSchema:object outputSchema:object description:string previewable:boolean changes_topology:boolean affects_attributes:boolean undoable:boolean examples:array recovery_actions:array error_codes:array"
        }
        "describe_schema" => {
            "type:string properties:object required:array additionalProperties:boolean"
        }
        "list_operations" => "operations:array total:integer cursor:integer?",
        "list_examples" => "name:string examples:array example_from:string?",
        "list_parameters" => "name:string parameters:object required:array",
        "query_supported_formats" => {
            "native:array native_open:array studio_open:array studio_save:array presets:array textures:array static_only:array limitations:string"
        }
        "query_limits" => {
            "render_size_px:array motion_megapixels:integer preview_fps:array details_bytes:integer studio_page:array native_length:string studio_length:string angles:string precision:string"
        }
        "query_asset_capabilities" => {
            "read:boolean save:string local_edit:boolean topology_edit:boolean material_edit:boolean material_slots:integer has_skin:boolean has_animation:boolean has_morph:boolean has_shared_mesh:boolean lossless_export:object risks:array primitives:array parts:array bones:array animations:array source_bytes:integer"
        }
        "query_operation_support" => {
            "requested_operation:string supported:boolean ready:boolean checked:string committed:boolean reasons:array key:object? changes_topology:boolean vertex_numbering:string attribute_preservation:object resource_estimate:object target_format:string loss_ids:array lossless_save:boolean? strict_ok:boolean previewable:boolean undoable:boolean recovery_actions:array failure:object exchange:object"
        }
        "runtime_asset" => {
            return json!({"type":"object","anyOf":exchange::game::tools().map(|mut t|t["outputSchema"].take()).collect::<Vec<_>>()});
        }
        "help" => "usage:string commands:array discovery:object coordinates:string",
        "open" => "nodes:array source_bytes:integer fingerprint:string exchange:object",
        "native_open" | "native_save" => "catalog:object scene:object path:string verified:boolean",
        "native_query" => "pointer:string parts:array materials:array",
        "native_edit" | "solve_constraints" => "changes:array scene:object rebind_required:boolean",
        "query" => {
            "nodes:array source_bytes:integer vertices:array count:integer triangles:integer faces:object next_vertex:integer removed:array"
        }
        "region" => "key:object editable:integer",
        "asset_edit" => {
            "key:object changed_rows:integer affected_primitives:integer poses_checked:array material:integer? node_skin:integer? rounded:object strict:boolean"
        }
        "asset_fidelity" => {
            "scope:string poses:array bindings:array byte_identical:boolean strict_ok:boolean"
        }
        "move" => "selected:integer",
        "set_positions" => "requested:integer",
        "retopology" => "triangles:integer",
        "rebuild" => {
            "inserted:array removed:array transfer:array rebuilt_faces:array moved_faces:object count:integer triangles:integer boundary_edges:integer"
        }
        "mesh_edit" => {
            "key:object audit:object changed_vertices:array removed:array transfer:array"
        }
        "node_edit" => "node:integer deleted:boolean info:object",
        "inspect_defects" => "boundary:array degenerate:array coincident_pairs:array",
        "repair" | "repair_auto" => "before:object after:object remaining:integer rejected:array",
        "estimate_effect" => "before:array after:array effect:object committed:boolean",
        "preview" | "preview_operation" => "preview:object diff:object? committed:boolean",
        "compare_revision" => "name:string delta:array undo:integer redo:integer",
        "version_diff" => {
            "version:string geometry:array history:array versions:array undo:integer redo:integer"
        }
        "checkpoint" | "branch" => "checkpoint:string",
        "undo" | "checkout" | "stack_restore" => "undo:boolean",
        "redo" => "redo:boolean",
        "session_load" | "session_save" => "commands:integer verified:boolean",
        "stack_query" => "nodes:array total:integer next:integer? detached:boolean versions:array",
        "stack_apply" => "applied:array disabled:array",
        "stack_compare" => {
            "name:string geometry:array added:array changed:array removed:array recomputed:array common_root:boolean detached:boolean"
        }
        _ if name.starts_with("stack_") => {
            "evaluated:array reused:array blocked:array revision:integer order:array"
        }
        "diff" | "save" => {
            "bindings:array layouts:array byte_identical:boolean exchange:object verified:boolean loss_ids:array strict_ok:boolean lossless_save:boolean"
        }
        "finish_asset" => "expanded:array quality_status:string verified:boolean",
        "scene_query" => "section:string revision:string items:array total:integer cursor:integer?",
        "spatial_relation" => {
            "a:object b:object space:string a_minus_b_mm:array surface_distance_mm:number tolerance_mm:number within_tolerance:boolean ground_gap_mm:number normal_angle_deg:number? containment:object"
        }
        "validate" => {
            "summary:object measurements:array basic:object presets:array input_fingerprint:string"
        }
        "reference_open" => "reference:object origin:string pixel_center:array",
        "camera_calibrate" | "camera_lock" => "camera:object locked:boolean",
        "redline_draw" | "redline_trace" | "redline_edit" => {
            "id:string line:object review_segments:array image_edge_status:string"
        }
        "path_save" => "path:string model:string",
        "release_constraint" => "released:string",
        "solve_regions" => "regions:array",
        "freeze_contract" => "task:string path:string limit_px:number",
        "silhouette_extract" => {
            "pose:object? diagnostic:boolean verified:boolean visibility:object"
        }
        "align_step" | "align_until" | "fit_auto" | "refine_region" | "resume_alignment" => {
            "iterations:array after:object status:string verified:boolean best_revision:string"
        }
        "analyze_reference" => "reference:object analysis:object expanded:array",
        "review_auto" => "expanded:array contact_sheet:string views:array quality_status:string",
        "review_overlay" => "render:object zoom:object",
        _ => {
            return json!({"type":"object","description":format!("Mode-dependent {name} evidence. See docs/STUDIO.md for the selected mode's fields.")});
        }
    };
    let mut schema = json!({"type":"object","properties":{}});
    for item in fields.split_whitespace() {
        let (key, ty) = item.split_once(':').unwrap();
        let mut spec = if let Some(t) = ty.strip_suffix('?') {
            json!({"type":[t,"null"]})
        } else {
            json!({"type":ty})
        };
        if let Some((_, unit @ ("mm" | "deg" | "px" | "bytes"))) = key.rsplit_once('_') {
            spec["unit"] = json!(unit);
        }
        schema["properties"][key] = spec;
    }
    if name == "query_operation_support" {
        schema["required"] = json!([
            "requested_operation",
            "supported",
            "ready",
            "checked",
            "committed",
            "attribute_preservation",
            "resource_estimate",
            "loss_ids",
            "strict_ok"
        ]);
    }
    schema
}
