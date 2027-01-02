use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const CLI: &str = env!("CARGO_BIN_EXE_mandrel");
struct Work(PathBuf);
impl Work {
    fn new(id: &str) -> Self {
        let dir = PathBuf::from(format!("target/support-{id}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("scene.json"),
            include_str!("../examples/universal/scene.json"),
        )
        .unwrap();
        fs::write(
            dir.join("panel.OBJ"),
            "o panel\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nf 1/1 2/2 3/3\n",
        )
        .unwrap();
        Self(dir)
    }
    fn run(&self, args: &[&str], ok: bool) -> Value {
        let out = Command::new(CLI)
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?}: {} {}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        let mut response: Value =
            serde_json::from_slice(if ok { &out.stdout } else { &out.stderr }).unwrap();
        if ok {
            response
        } else {
            response["error"].take()
        }
    }
    fn batch(&self, commands: Value, ok: bool) -> Value {
        fs::write(self.0.join("job.json"), commands.to_string()).unwrap();
        let mut response = self.run(&["studio", "job.json"], ok);
        if ok {
            response["results"].take()
        } else {
            response
        }
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn loss_authorization_matches_real_delivery_and_never_writes_during_discovery() {
    let w = Work::new("loss");
    let plan = w.run(
        &["query_operation_support", "panel.OBJ", "save", "stl"],
        true,
    );
    assert_eq!(
        plan["attribute_preservation"]["uv"],
        "lost_or_reconstructed"
    );
    assert_eq!(plan["strict_ok"], false);
    assert_eq!(plan["resource_estimate"]["encoded_output_bytes"], 134);
    assert!(!w.0.join("asset.stl").exists());
    let denied = w.run(
        &[
            "query_operation_support",
            "panel.OBJ",
            "save",
            "stl",
            "--strict",
        ],
        false,
    );
    assert_eq!(denied["code"], "operation_loss");
    let save = |args: Value| json!([{"op":"open","path":"panel.OBJ"},args]);
    let blocked = w.batch(
        save(json!({"op":"save","path":"out.stl","strict":true})),
        false,
    );
    assert_eq!(blocked["code"], "operation_loss");
    assert_eq!(blocked["details"]["blocked_loss_ids"], plan["loss_ids"]);
    assert!(!w.0.join("out.stl").exists());
    let allowed = w.batch(
        save(json!({"op":"save","path":"out.stl","strict":true,"allow_loss":plan["loss_ids"]})),
        true,
    );
    assert_eq!(allowed[1]["lossless_save"], false);
    assert_eq!(allowed[1]["exchange"]["triangles"], 1);
    assert_eq!(fs::metadata(w.0.join("out.stl")).unwrap().len(), 134);
    let loaded = w.run(&["query_asset_capabilities", "out.stl"], true);
    assert_eq!(loaded["primitives"][0]["faces"], 1);
}

#[test]
fn trial_evaluates_the_live_region_without_changing_the_revision_or_selection() {
    let w = Work::new("trial");
    let key = json!({"node":0,"primitive":0});
    let edit = json!({"op":"move","motion":{"kind":"translate","delta_mm":[0,0,125]}});
    let query = json!({"op":"query","key":key,"vertices":[0]});
    let plan = json!({"op":"query_operation_support","command":edit,"key":key});
    let r=w.batch(json!([
        {"op":"open","path":"panel.OBJ"},plan,{"op":"region","key":key,"vertices":[0,1,2],"lock_boundary":false},
        {"op":"scene_query"},query,plan,{"op":"scene_query","revision":{"$step":3,"pointer":"/revision"}},query,
        {"op":"query_operation_support","command":{"op":"asset_edit","key":key,"edits":[{"kind":"uv","set":1,"vertex":0,"uv":[0,1]}]}},
        edit,query,{"op":"undo"},query
    ]),true);
    assert_eq!(r[1]["ready"], false);
    assert_eq!(r[5]["checked"], "disposable_trial");
    assert_eq!(r[5]["resource_estimate"]["triangles"], 1);
    assert_eq!(r[5]["resource_estimate"]["unlocked_vertices"], 3);
    assert_eq!(r[5]["attribute_preservation"]["uv"], "preserved");
    assert_eq!(r[3]["revision"], r[6]["revision"]);
    assert_eq!(r[4], r[7]);
    assert_eq!(r[8]["supported"], false);
    assert!(
        r[8]["failure"]["message"]
            .as_str()
            .unwrap()
            .contains("TEXCOORD_1")
    );
    assert_eq!(r[10]["vertices"][0]["world_mm"][2], 125);
    assert_eq!(r[4], r[12]);
}

#[test]
fn native_project_and_standalone_asset_probes_keep_their_own_units_and_views() {
    let w = Work::new("native");
    fs::write(w.0.join("request.json"),json!({"path":"scene.json","strict":true,"command":{"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/0","value":2}]}}).to_string()).unwrap();
    let request = w.run(&["query_operation_support", "request.json"], true);
    assert_eq!(request["target_format"], "json");
    assert_eq!(request["checked"], "disposable_trial");
    assert_eq!(request["resource_estimate"]["triangles"], 24);
    let r = w.batch(
        json!([{"op":"native_open","path":"scene.json"},
        {"op":"query_operation_support","path":"panel.OBJ","operation":"native_edit"},
        {"op":"query_operation_support","operation":"save","target_format":"mgb"},
        {"op":"native_query","pointer":"/parts/0/shape/size/0"}]),
        true,
    );
    assert_eq!(r[1]["supported"], false);
    assert_eq!(r[2]["loss_ids"], json!(["native_preview"]));
    assert_eq!(r[3]["value"], 1);
}

fn shared_input(dir: &Path) {
    let mut bytes = Vec::new();
    for v in [0u32, 0, 0, 0x3f800000, 0, 0, 0, 0x3f800000, 0] {
        bytes.extend(v.to_le_bytes());
    }
    bytes.extend([0, 1, 2, 0]);
    bytes.extend([255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255]);
    let gltf = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],"nodes":[{"mesh":0},{"mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"COLOR_0":2},"indices":1}]}],
        "accessors":[{"bufferView":0,"count":3,"componentType":5126,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
                     {"bufferView":1,"count":3,"componentType":5121,"type":"SCALAR"},
                     {"bufferView":2,"count":3,"componentType":5121,"type":"VEC4","normalized":true}],
        "buffers":[{"uri":"scene.bin","byteLength":bytes.len()}],"bufferViews":[{"buffer":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":3},{"buffer":0,"byteOffset":40,"byteLength":12}]});
    fs::write(dir.join("scene.bin"), bytes).unwrap();
    fs::write(dir.join("scene.gltf"), gltf.to_string()).unwrap();
}

#[test]
fn normalized_rows_are_gateable_even_for_mgb_and_instance_local_writes() {
    let w = Work::new("shared");
    shared_input(&w.0);
    let half: Value = serde_json::from_str("0.5").unwrap();
    let edit = json!({"op":"asset_edit","key":{"node":0,"primitive":0},"strict":false,"edits":[{"kind":"attribute","name":"COLOR_0","vertex":0,"values":[half,0,0,1]}]});
    let open = json!({"op":"open","path":"scene.gltf"});
    let r=w.batch(json!([open,{"op":"query_operation_support","command":edit},{"op":"asset_fidelity","strict":true}]),true);
    assert_eq!(
        r[1]["attribute_preservation"]["shared_instances"],
        "copy_on_write"
    );
    assert_eq!(r[1]["attribute_preservation"]["colors"], "edited");
    assert_eq!(r[1]["loss_ids"], json!(["attribute_rounding"]));
    assert_eq!(r[2]["byte_identical"], true);
    let rejected = w.batch(
        json!([open,edit,{"op":"save","path":"bad.mgb","strict":true}]),
        false,
    );
    assert_eq!(rejected["details"]["blocked_loss_ids"], r[1]["loss_ids"]);
    assert!(!w.0.join("bad.mgb").exists());
    w.batch(json!([open,edit,{"op":"save","path":"local.mgb","strict":true,"allow_loss":["attribute_rounding"]}]),true);
    let reopened = w.run(&["query_asset_capabilities", "local.mgb"], true);
    assert_eq!(reopened["has_shared_mesh"], false);
    assert_eq!(reopened["primitives"][1]["instances"], json!([1]));
}

#[test]
fn runtime_production_cannot_run_in_preview_or_before_another_command() {
    let w = Work::new("runtime");
    let op = json!({"op":"runtime_asset","action":"generate_collision","path":"panel.OBJ","output":"out.json"});
    let rejected = w.batch(json!([op,{"op":"help"}]), false);
    assert_eq!(rejected["details"]["rollback_status"], "not_started");
    assert_eq!(rejected["details"]["operation"], "runtime_asset");
    let rejected = w.batch(json!([{"op":"preview_operation","command":op}]), false);
    assert!(rejected["message"].as_str().unwrap().contains("preview"));
    assert!(!w.0.join("out.json").exists());
}
