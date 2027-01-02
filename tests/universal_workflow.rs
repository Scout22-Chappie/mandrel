use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
const CLI: &str = env!("CARGO_BIN_EXE_mandrel");
fn dir(test: &str) -> PathBuf {
    let path = PathBuf::from(format!(
        "target/universal-workflow-{}-{test}",
        std::process::id()
    ));
    fs::create_dir_all(&path).unwrap();
    fs::write(
        path.join("source.json"),
        include_str!("../examples/universal/scene.json"),
    )
    .unwrap();
    path
}
fn batch(d: &Path, cmd: Value, ok: bool) -> Value {
    fs::write(d.join("commands.json"), cmd.to_string()).unwrap();
    let output = Command::new(CLI)
        .current_dir(d)
        .args(["studio", "commands.json"])
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut r: Value =
        serde_json::from_slice(if ok { &output.stdout } else { &output.stderr }).unwrap();
    r[if ok { "results" } else { "error" }].take()
}
#[test]
fn paged_workflow_replays_preview_and_exports_actual_delta() {
    let d = dir("workflow");
    let mut steps: Value =
        serde_json::from_str(include_str!("../examples/universal/workflow.json")).unwrap();
    steps[0]["path"] = json!("source.json");
    steps[14]["path"] = json!("export.MgB");
    let r = batch(&d, steps, true);
    let g = &r[1]["items"][0]["geometry"][0];
    assert_eq!(g["area_mm2"], 6000000);
    assert_eq!(g["signed_volume_mm3"], 1000000000);
    assert_eq!(r[2]["items"][0]["name"], "rail");
    assert_eq!(r[3]["surface_distance_mm"], 1000);
    assert_eq!(r[6]["before"], json!([]));
    assert_eq!(r[6]["after"][0]["positions"], 8);
    assert_eq!(r[7]["committed"], false);
    assert_eq!(r[9]["delta"][0]["vertices"], 8);
    assert_eq!(r[12]["surface_distance_mm"], 750);
    assert_eq!(r[14]["quality_status"], "pass");
    let saved = batch(
        &d,
        json!([{"op":"open","path":"export.MgB"},{"op":"scene_query","fields":["geometry"]}]),
        true,
    );
    assert_eq!(
        saved[1]["items"][0]["geometry"][0]["dimensions_mm"],
        json!([1500, 1000, 1000])
    );
}
#[test]
fn rpc_stale_cursor_rolls_back_and_returns_actionable_command() {
    let d = dir("rpc");
    let mut child = Command::new(CLI)
        .current_dir(&d)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (id,(tool,args)) in [
        ("describe_schema",json!({"name":"move"})),
        ("studio",json!({"commands":[{"op":"native_open","path":"source.json"}]})),
        ("studio",json!({"commands":[{"op":"scene_query"},{"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/0","value":2}]},{"op":"scene_query","revision":{"$step":0,"pointer":"/revision"}}]})),
        ("studio",json!({"commands":[{"op":"native_query","pointer":"/parts/0/shape/size/0"}]})),
         ("query_operation_support",json!({"command":{"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/0","value":2}]}})),
         ("studio",json!({"commands":[{"op":"native_query","pointer":"/parts/0/shape/size/0"}]})),
    ].into_iter().enumerate(){
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":tool,"arguments":args}})).unwrap();
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    let r = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["result"]["structuredContent"].take())
        .collect::<Vec<_>>();
    assert!(
        r[0]["properties"]["motion"]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["properties"]["kind"]["const"] == "deform")
    );
    assert_eq!(r[2]["error"]["code"], "revision_mismatch");
    let details = &r[2]["error"]["details"];
    assert_eq!(details["rollback_status"], "session_rolled_back");
    assert_eq!(details["location"]["step"], 2);
    assert_eq!(r[3]["results"][0]["value"], 1);
    assert_eq!(r[4]["checked"], "disposable_trial");
    assert_eq!(r[4]["committed"], false);
    assert_eq!(r[5]["results"][0]["value"], 1);
    let help = batch(&d, details["suggestions"].clone(), true);
    assert_eq!(
        help[0]["inputSchema"]["properties"]["revision"]["type"],
        "string"
    );
}
#[test]
fn open_patch_projection_and_weighted_falloff_preserve_unselected_rows() {
    let d = dir("project");
    fs::write(d.join("input.ObJ"),"o lower\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\no upper\nv 0 0 1\nv 1 0 1\nv 0 1 1\nf 4 5 6\n").unwrap();
    let k = json!({"node":0,"primitive":0});
    let t = json!({"node":1,"primitive":0});
    let r = batch(
        &d,
        json!([{"op":"open","path":"input.ObJ"},{"op":"spatial_relation","a":k,"b":t,"faces":[0,0]},
        {"op":"region","key":k,"vertices":[0,1],"lock_boundary":false},
        {"op":"move","motion":{"kind":"deform","spec":{"center_mm":[0,0,0],"axis":[0,0,1],"action":{"kind":"surface_project","target":t},"falloff":[[0,1],[500,0]]}}},
        {"op":"query","key":k,"vertices":[0,1,2]},{"op":"undo"},{"op":"query","key":k,"vertices":[0]}]),
        true,
    );
    assert_eq!(r[1]["containment"]["status"], "unverified");
    assert_eq!(r[1]["normal_angle_deg"], 0);
    assert_eq!(r[4]["vertices"][0]["world_mm"][2], 1000);
    assert_eq!(r[4]["vertices"][1]["world_mm"][2], 0);
    assert_eq!(r[4]["vertices"][2]["world_mm"][2], 0);
    assert_eq!(r[6]["vertices"][0]["world_mm"][2], 0);
}
#[test]
fn frame_deformations_are_transactional_and_restore_selected_geometry() {
    let d = dir("deform");
    let key = json!({"node":0,"primitive":0});
    let read = json!({"op":"query","key":key,"vertices":[0,1,3,6]});
    let mut steps = vec![
        json!({"op":"native_open","path":"source.json"}),
        json!({"op":"selector_apply","key":key,"expr":{"kind":"all"}}),
        read.clone(),
    ];
    let actions = [
        json!({"kind":"shear","slope":1,"direction":[1,0,0]}),
        json!({"kind":"taper","slope":serde_json::from_str::<Value>("0.0005").unwrap()}),
        json!({"kind":"twist","degrees_per_mm":serde_json::from_str::<Value>("0.01").unwrap()}),
        json!({"kind":"bend","radius_mm":5000,"toward":[1,0,0]}),
        json!({"kind":"curve_deform","up":[0,0,1],"path_mm":[[0,-500,0],[100,0,0],[100,500,0]]}),
        json!({"kind":"proportional_edit","delta_mm":[0,0,2]}),
    ];
    for action in actions {
        let center = if action["kind"] == "curve_deform" {
            -500
        } else {
            0
        };
        steps.extend([json!({"op":"move","motion":{"kind":"deform","spec":{"space":"local","center_mm":[0,center,0],"axis":[0,1,0],"action":action}}}),read.clone(),json!({"op":"undo"}),read.clone()]);
    }
    let r = batch(&d, Value::Array(steps), true);
    for group in r.as_array().unwrap()[3..].as_chunks::<4>().0 {
        assert_ne!(group[1]["vertices"], r[2]["vertices"]);
        assert_eq!(group[3]["vertices"], r[2]["vertices"]);
    }
    let bad = batch(
        &d,
        json!([{"op":"native_open","path":"source.json"},{"op":"selector_apply","key":key,"expr":{"kind":"all"}},{"op":"move","motion":{"kind":"deform","spec":{"center_mm":[0,0,0],"axis":[0,1,0],"action":{"kind":"bend","radius_mm":200,"toward":[1,0,0]}}}},{"op":"save","path":"broken.mgb"}]),
        false,
    );
    assert_eq!(bad["details"]["rollback_status"], "session_rolled_back");
    assert!(!d.join("broken.mgb").exists());
}

#[test]
fn discovery_pagination_and_unrecognized_commands() {
    let d = dir("registry");
    let r = batch(
        &d,
        json!([{"op":"list_operations","limit":2},{"op":"list_operations","cursor":{"$step":0,"pointer":"/cursor"},"limit":256}]),
        true,
    );
    let names = r[0]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .chain(r[1]["operations"].as_array().unwrap())
        .map(|x| x.as_str().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(r[0]["total"], names.len());
    let e = batch(&d, json!([{"op":"save_scene_with_magic"}]), false);
    assert_eq!(e["details"]["rollback_status"], "not_started");
    assert_eq!(e["details"]["suggestions"][0]["op"], "list_operations");
    let invalid = batch(
        &d,
        json!([{"op":"query_operation_support","operation":"move","bogus":4}]),
        false,
    );
    assert_eq!(invalid["details"]["parameter"], "bogus");
    assert_eq!(invalid["details"]["actual"], 4);
    let r = batch(
        &d,
        json!([
            {"op":"describe_operation","name":"query_operation_support"},
            {"op":"list_parameters","name":"spatial_relation"},
            {"op":"list_examples","name":"mesh_edit"},
            {"op":"describe_operation","name":"runtime_asset"},
            {"op":"query_supported_formats"}
        ]),
        true,
    );
    assert_eq!(
        r[0]["outputSchema"]["properties"]["resource_estimate"]["type"],
        "object"
    );
    assert_eq!(r[1]["parameters"]["tolerance_mm"]["unit"], "mm");
    assert_eq!(r[1]["parameters"]["tolerance_mm"]["minimum"], 0);
    for kind in [
        "grid_fill",
        "solidify",
        "decimate",
        "remesh",
        "array",
        "bridge",
    ] {
        assert!(
            r[2]["examples"]
                .as_array()
                .unwrap()
                .iter()
                .any(|example| example["action"]["kind"] == kind)
        );
    }
    assert_eq!(r[3]["previewable"], false);
    assert_eq!(r[3]["undoable"], false);
    assert!(
        r[4]["presets"]
            .as_array()
            .unwrap()
            .contains(&json!("strataweave"))
    );
}
