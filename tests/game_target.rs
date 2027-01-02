//! Exercise the complete delivery set via public commands, without a host engine.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
};
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "mandrel-sw-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        let dir = Self(path);
        dir.put("scene.json",&json!({"materials":[{"id":"metal","color":[150,90,50]}],"parts":[{"part_id":"unit","material":"metal","shape":{"type":"box","size":[2,2,2]}}]}));
        dir
    }
    fn put(&self, path: &str, v: &Value) {
        fs::write(self.0.join(path), serde_json::to_vec(v).unwrap()).unwrap();
    }
    fn get(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
    }
    fn run(&self, args: &[&str], ok: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            ok,
            "{args:?} {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if ok {
            serde_json::from_slice(&out.stdout).unwrap()
        } else {
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].take()
        }
    }
    fn export(&self, extra: &[&str], ok: bool) -> Value {
        let mut args = vec![
            "export",
            "scene.json",
            "-o",
            "unit.glb",
            "--preset",
            "strataweave",
            "--metadata",
            "metadata.json",
        ];
        args.extend_from_slice(extra);
        self.run(&args, ok)
    }
    fn validate(&self, ok: bool) -> Value {
        self.run(
            &["validate-target", "unit.glb", "--target", "strataweave"],
            ok,
        )
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
#[test]
fn delivery_preview_roundtrip_and_corruption() {
    let d = Dir::new("bundle");
    let config = json!({"asset_id":"assembly/12","asset_type":"assembly","custom_properties":{"sku":103},
        "sockets":[{"name":"mount/A","node":0,"translation":[0,1,0],"rotation":[0,0,0,1],"scale":[1,1,1]}],
        "node_bindings":[{"node":0,"id":"my-instance","material_overrides":[{"primitive":0,"material":0}]}],
        "instances":[{},{"translation":[2,0,0]}],"anchors":[{"name":"root"}],
        "budgets":{"max_drawn_triangles":24},"collision":{"kind":"box"},"lod":{"ratio":1,"distance":10}});
    d.put("metadata.json", &config);
    let preview = d.export(&["--dry-run"], true);
    assert_eq!(preview["status"], "planned");
    assert_eq!(fs::read_dir(&d.0).unwrap().count(), 2);
    d.put("unit.strataweave.report.json", &json!({"owner":"engine"}));
    let report = d.export(&[], true);
    assert_eq!(
        d.get("unit.strataweave.report.json"),
        json!({"owner":"engine"})
    );
    assert_eq!(report["files"], preview["files"]);
    assert_eq!(report["verification"], "verified");
    let meta = d.get("unit.swasset.json");
    assert_eq!(meta["schema_version"], "strataweave.asset.v1");
    for k in [
        "asset_id",
        "asset_type",
        "sockets",
        "instances",
        "custom_properties",
        "budgets",
    ] {
        assert_eq!(meta[k], config[k]);
    }
    assert_eq!(meta["colliders"][0]["half_extents"], json!([1, 1, 1]));
    assert_eq!(meta["lods"], json!([{"scene":1,"distance":10}]));
    assert!(!d.0.join("unit.lod1.glb").exists());
    assert_eq!(meta["source"], "unit.glb");
    for field in ["protocol_status", "collision_options", "node_bindings"] {
        assert!(meta.get(field).is_none());
    }
    let production = d.get("unit.mandrel.report.json");
    assert_eq!(production["precision"], report["precision"]);
    assert_eq!(production["node_bindings"], config["node_bindings"]);
    let verified = d.validate(true);
    for field in [
        "engine_import_verified",
        "gpu_render_verified",
        "runtime_verified",
        "schema_valid",
    ] {
        assert_eq!(verified[field], "not_verified");
    }
    assert_eq!(verified["capability_compatible"], "verified");
    assert_eq!(verified["file_identity"], "verified");
    assert_eq!(
        verified["strataweave_budget"]["metrics"]["max_drawn_triangles"],
        24
    );
    let mut forged = meta.clone();
    forged["asset_id"] = json!("changed");
    d.put("unit.swasset.json", &forged);
    assert!(
        d.validate(false)["message"]
            .as_str()
            .unwrap()
            .contains("identity")
    );
    // Remove the production stamp to exercise semantic rejection independently.
    fs::remove_file(d.0.join("unit.mandrel.report.json")).unwrap();
    for (key, bad) in [
        ("/sockets/0/node", json!(40)),
        ("/sockets/0/rotation", json!([0, 0, 0, 2])),
        ("/instances/0", json!({"node":0,"id":"old"})),
        ("/units/length", json!("mm")),
        ("/coordinate_system/up", json!("Z")),
        ("/source", json!({"uri":"unit.glb"})),
        ("/source", json!("../unit.glb")),
        ("/lods/0/scene", json!(99)),
        ("/colliders/0/node", json!(20)),
        ("/colliders/0/half_extents", json!([1, 0, 1])),
    ] {
        let mut forged = meta.clone();
        *forged.pointer_mut(key).unwrap() = bad;
        d.put("unit.swasset.json", &forged);
        assert_eq!(d.validate(false)["code"], "invalid_exchange", "{key}");
    }
    d.put("unit.swasset.json", &meta);
    let mut bad_report = production;
    bad_report["source"]["sha256"] = json!("0".repeat(64));
    d.put("unit.mandrel.report.json", &bad_report);
    assert!(
        d.validate(false)["message"]
            .as_str()
            .unwrap()
            .contains("identity")
    );
}
#[test]
fn strict_preflight_blocks_before_publication() {
    let d = Dir::new("strict");
    d.put("metadata.json", &json!({"budgets":{"max_triangles":11}}));
    assert_eq!(d.export(&[], false)["code"], "runtime_budget_exceeded");
    d.put(
        "metadata.json",
        &json!({"required_features":["custom.shader"]}),
    );
    assert_eq!(
        d.export(&["--strict", "--allow-loss"], false)["code"],
        "target_incompatible"
    );
    assert!(!d.0.join("unit.glb").exists());
    assert_eq!(d.export(&[], false)["code"], "target_incompatible");
    d.put(
        "metadata.json",
        &json!({"optional_features":["custom.shader","KHR_materials_clearcoat"]}),
    );
    let r = d.export(&["--strict", "--allow-loss"], true);
    assert_eq!(
        r["compatibility"]["unsupported_optional"],
        json!(["KHR_materials_clearcoat", "custom.shader"])
    );
    assert_eq!(
        r["compatibility"]["retained_only"],
        json!(["KHR_materials_clearcoat"])
    );
    let mut scene = d.get("scene.json");
    scene["parts"][0]["shape"]["size"] = serde_json::from_str("[1.1,2,2]").unwrap();
    d.put("scene.json", &scene);
    d.put("metadata.json", &json!({}));
    let old = fs::read(d.0.join("unit.glb")).unwrap();
    let e = d.export(&["--strict"], false);
    assert_eq!(e["code"], "exchange_loss");
    assert!(e["details"]["precision"]["rounded"].as_u64().unwrap() > 0);
    assert_eq!(fs::read(d.0.join("unit.glb")).unwrap(), old);
    d.put(
        "metadata.json",
        &json!({"sockets":[{"node":0,"name":"A"},{"node":0,"name":"A"}]}),
    );
    assert_eq!(d.export(&[], false)["code"], "invalid_exchange");
}
#[test]
fn optimize_preserves_indices_and_rejects_source_overwrite() {
    let d = Dir::new("optimize");
    d.run(&["export", "scene.json", "-o", "unit.glb"], true);
    let before = d.run(&["inspect-runtime-budget", "unit.glb"], true);
    let r = d.run(&["optimize", "unit.glb", "--profile", "game"], true);
    assert_eq!(r["index_bytes_saved"], 72);
    assert_eq!(r["precision"]["rounded"], 0);
    let after = d.run(&["inspect-runtime-budget", "unit.game.glb"], true);
    assert_eq!(after["gpu_breakdown"]["index_bytes"], 72);
    for key in ["vertices", "triangles", "draw_calls", "instances"] {
        assert_eq!(after["metrics"][key], before["metrics"][key]);
    }
    assert_eq!(
        d.run(&["optimize", "unit.glb", "-o", "unit.glb"], false)["code"],
        "exchange_collision"
    );
    assert_eq!(
        d.run(&["optimize", "unit.game.glb", "--dry-run"], true)["index_bytes_saved"],
        0
    );
    let r = d.run(
        &[
            "convert",
            "unit.game.glb",
            "-o",
            "packed.glb",
            "--preset",
            "strataweave",
            "--strict",
        ],
        true,
    );
    assert_eq!(r["loss_ids"], json!([]));
    assert_eq!(
        d.run(&["validate-target", "packed.glb", "--strict"], true)["sidecar"],
        "validated"
    );
}
#[test]
fn prefab_preserves_children_sharing_and_local_overrides() {
    let d = Dir::new("prefab");
    d.run(&["export", "scene.json", "-o", "unit.gltf"], true);
    let mut doc = d.get("unit.gltf");
    doc["nodes"][0]["children"] = json!([1]);
    doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"leaf","mesh":0,"translation":[0,2,0]}));
    doc["materials"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"alternate","alphaMode":"BLEND"}));
    d.put("unit.gltf", &doc);
    let instance = json!({"op":"node_edit","node":0,"action":{"kind":"instantiate","name":"copy","translation_mm":[2000,0,0],"scale":[2,2,2]}});
    d.put("nodes.json",&json!([{"op":"open","path":"unit.gltf"},instance,{"op":"undo"},{"op":"redo"},
        {"op":"asset_edit","key":{"node":3,"primitive":0},"edits":[{"kind":"material","material":1}]},
        {"op":"save","path":"edit.mgb"}]));
    let result = d.run(&["studio", "nodes.json"], true);
    assert_eq!(result["results"][1]["copies"], json!({"0":2,"1":3}));
    d.run(&["convert", "edit.mgb", "-o", "out.gltf"], true);
    let out = d.get("out.gltf");
    assert_eq!(out["nodes"][2]["children"], json!([3]));
    assert_eq!(out["nodes"][2]["matrix"][12], 2);
    assert_eq!(out["nodes"][3]["translation"], json!([0, 2, 0]));
    assert_eq!(out["nodes"][1]["mesh"], out["nodes"][2]["mesh"]);
    assert_ne!(out["nodes"][3]["mesh"], out["nodes"][1]["mesh"]);
    assert_eq!(out["meshes"][1]["primitives"][0]["material"], 1);
    d.run(
        &[
            "convert",
            "edit.mgb",
            "-o",
            "packed.glb",
            "--preset",
            "strataweave",
        ],
        true,
    );
    assert_eq!(
        d.get("packed.mandrel.report.json")["node_bindings"][3]["id"],
        "copy.1"
    );
    assert!(d.get("packed.swasset.json").get("instances").is_none());
    let checked = d.run(&["validate-target", "packed.glb", "--strict"], true);
    assert_eq!(checked["strataweave_budget"]["metrics"]["max_instances"], 4);
    assert_eq!(checked["unsupported_features"], json!([]));
    d.put(
        "duplicate.json",
        &json!([{"op":"open","path":"unit.gltf"},instance,instance]),
    );
    assert_eq!(
        d.run(&["studio", "duplicate.json"], false)["code"],
        "invalid_studio"
    );
}

#[test]
fn local_material_variants_reuse_accessors_without_prefab_duplication() {
    let d = Dir::new("bindings");
    d.run(&["export", "scene.json", "-o", "unit.gltf"], true);
    let mut doc = d.get("unit.gltf");
    doc["nodes"] = json!([{"mesh":0},{"mesh":0,"translation":[3,0,0]},{"mesh":0,"scale":[-1,1,1]}]);
    doc["scenes"][0]["nodes"] = json!([0, 1, 2]);
    doc["materials"]
        .as_array_mut()
        .unwrap()
        .push(json!({"doubleSided":true,"emissiveFactor":[1,0,0],"alphaMode":"BLEND"}));
    d.put("unit.gltf", &doc);
    d.put(
        "metadata.json",
        &json!({"node_bindings":[
            {"node":1,"id":"left","material_overrides":[{"primitive":0,"material":1}]},
            {"node":2,"id":"right","material_overrides":[{"primitive":0,"material":1}]}
        ]}),
    );
    d.run(
        &[
            "convert",
            "unit.gltf",
            "-o",
            "unit.glb",
            "--preset",
            "strataweave",
            "--metadata",
            "metadata.json",
            "--strict",
            "--allow-loss",
        ],
        true,
    );
    let checked = d.validate(true);
    assert_eq!(checked["strataweave_budget"]["metrics"]["max_instances"], 3);
    assert_eq!(checked["strataweave_budget"]["meshes"], 2);
    assert!(d.get("unit.swasset.json").get("instances").is_none());
    d.run(&["convert", "unit.glb", "-o", "reopened.gltf"], true);
    let out = d.get("reopened.gltf");
    assert_eq!(out["nodes"][1]["mesh"], out["nodes"][2]["mesh"]);
    assert_eq!(out["nodes"][0]["mesh"], 0);
    assert_eq!(out["nodes"][2]["mesh"], 1);
    let original = &out["meshes"][0]["primitives"][0];
    let copy = &out["meshes"][1]["primitives"][0];
    assert_eq!(original["material"], 0);
    assert_eq!(copy["material"], 1);
    assert_eq!(original["indices"], copy["indices"]);
    assert_eq!(original["attributes"], copy["attributes"]);
}

#[test]
fn closed_v1_contract_and_capability_sources() {
    let d = Dir::new("profile");
    for invalid in [
        json!({"protocol_status":"draft"}),
        json!({"collision_options":{}}),
        json!({"lod":{"ratio":1}}),
        json!({"instances":[]}),
        json!({"instances":[{"id":"part","node":0}]}),
        json!({"instances":[{"scale":[1,0,1]}]}),
        json!({"anchors":[{"name":"root","custom_properties":{}}]}),
        json!({"physics":{"restitution":2}}),
        json!({"colliders":[{"name":"bad","type":"sphere","radius":-1}]}),
        json!({"colliders":[{"name":"bad","type":"capsule","radius":1}]}),
        json!({"colliders":[{"name":"bad","type":"triangle_mesh","mesh":4}]}),
        json!({"node_bindings":[{"node":0,"material_overrides":[{"primitive":0,"material":7}]}]}),
        json!({"required_features":["glb"],"optional_features":["glb"]}),
    ] {
        d.put("metadata.json", &invalid);
        d.export(&[], false);
        assert!(!d.0.join("unit.glb").exists(), "{invalid}");
    }
    d.put(
        "metadata.json",
        &json!({"optional_features":["KHR_materials_ior"]}),
    );
    d.export(&[], true);
    let mut caps = json!({"engine":"StrataWeave","schema_version":"strataweave.asset.v1","features":["gltf","pbr"],"textures":{},"extensions":{"KHR_materials_ior":{"import":"retained"}}});
    let cmd = [
        "validate-target",
        "unit.glb",
        "--strict",
        "--capabilities",
        "caps.json",
    ];
    d.put("caps.json", &caps);
    assert_eq!(d.run(&cmd, false)["code"], "invalid_exchange");
    caps["engine_version"] = json!("0.2.0");
    d.put("caps.json", &caps);
    assert_eq!(
        d.run(&cmd, false)["details"]["unsupported_features"],
        json!(["feature:glb"])
    );
    caps["features"].as_array_mut().unwrap().push(json!("glb"));
    d.put("caps.json", &caps);
    let v = d.run(&cmd, true);
    assert_eq!(v["profile"]["source"], "manifest");
    assert_eq!(v["retained_only"], json!(["KHR_materials_ior"]));
    assert_eq!(v["engine_import_verified"], "not_verified");
    assert_eq!(
        d.run(
            &["validate-target", "unit.glb", "--sw-asset", "absent.exe"],
            false
        )["code"],
        "io"
    );
}

#[test]
fn runtime_tools_agree_with_studio_and_mcp() {
    let d = Dir::new("tools");
    d.run(&["export", "scene.json", "-o", "unit.glb"], true);
    d.put(
        "studio.json",
        &json!([{"op":"runtime_asset","action":"inspect_runtime_budget","path":"unit.glb"}]),
    );
    let expected = d.run(&["inspect-runtime-budget", "unit.glb"], true);
    assert_eq!(
        d.run(&["studio", "studio.json"], true)["results"][0]["metrics"],
        expected["metrics"]
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("mcp")
        .current_dir(&d.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_runtime_budget","arguments":{"path":"unit.glb"},"_meta":{"mandrel":{"mode":"full"}}}})).unwrap();
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let message: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        message["result"]["structuredContent"]["metrics"], expected["metrics"],
        "{message}"
    );
}
