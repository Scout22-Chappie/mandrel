use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// Two instances, two bones, noncontiguous interleaved UV/position,
// normalized colors and skin, sparse morph and a translation clip.
fn fixture(name: &str) -> PathBuf {
    let dir = PathBuf::from(format!(
        "target/universal-asset-{name}-{}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    let mut bytes = Vec::new();
    let one = 0x3f800000u32;
    let mut words = |values: &[u32]| {
        for v in values {
            bytes.extend(v.to_le_bytes())
        }
    };
    for (x, y) in [(0, 0), (one, 0), (0, one)] {
        words(&[x, y, 0, 0, x, y]);
    }
    words(&[0, one]);
    words(&[0, 0, 0, 0, 0, one]);
    words(&[0, 0, one]);
    bytes.extend([0, 1, 2, 0]);
    bytes.extend([0u8; 12]);
    bytes.extend([255, 0, 0, 0].repeat(3));
    bytes.extend([255, 0, 0, 255].repeat(3));
    bytes.extend([2, 0, 0, 0]);
    let doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1,2,3]}],
        "nodes":[{"mesh":0,"skin":0},{"mesh":0,"skin":0},{},{}],"skins":[{"joints":[2,3]}],"materials":[{"name":"original"},{"name":"local"}],
        "meshes":[{"weights":[1],"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1,"JOINTS_0":2,"WEIGHTS_0":3,"COLOR_0":4},"material":0,"indices":5,"targets":[{"POSITION":6}]}]}],
        "animations":[{"samplers":[{"input":7,"output":8}],"channels":[{"sampler":0,"target":{"node":3,"path":"translation"}}]}],
        "accessors":[{"bufferView":0,"count":3,"componentType":5126,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
        {"bufferView":0,"byteOffset":16,"count":3,"componentType":5126,"type":"VEC2"},
        {"bufferView":1,"count":3,"componentType":5121,"type":"VEC4"},
        {"bufferView":2,"count":3,"componentType":5121,"normalized":true,"type":"VEC4"},
        {"bufferView":3,"count":3,"componentType":5121,"normalized":true,"type":"VEC4"},
        {"bufferView":4,"count":3,"componentType":5121,"type":"SCALAR"},
        {"count":3,"componentType":5126,"type":"VEC3","min":[0,0,0],"max":[0,0,1],"sparse":{"count":1,"indices":{"bufferView":5,"componentType":5121},"values":{"bufferView":6}}},
        {"bufferView":7,"count":2,"componentType":5126,"type":"SCALAR","min":[0],"max":[1]},
        {"bufferView":8,"count":2,"componentType":5126,"type":"VEC3"}],
        "buffers":[{"uri":"data.bin","byteLength":bytes.len()}],"bufferViews":[{"buffer":0,"byteLength":72,"byteStride":24},
        {"buffer":0,"byteOffset":120,"byteLength":12},{"buffer":0,"byteOffset":132,"byteLength":12},{"buffer":0,"byteOffset":144,"byteLength":12},
        {"buffer":0,"byteOffset":116,"byteLength":3},{"buffer":0,"byteOffset":156,"byteLength":1},{"buffer":0,"byteOffset":104,"byteLength":12},
        {"buffer":0,"byteOffset":72,"byteLength":8},{"buffer":0,"byteOffset":80,"byteLength":24}]});
    fs::write(dir.join("data.bin"), bytes).unwrap();
    fs::write(dir.join("in.gltf"), doc.to_string()).unwrap();
    dir
}
fn run(dir: &Path, commands: Value) -> Result<Value, String> {
    fs::write(dir.join("commands.json"), commands.to_string()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(dir)
        .args(["studio", "commands.json"])
        .output()
        .unwrap();
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(serde_json::from_slice::<Value>(&out.stdout).unwrap()["results"].take())
}
#[test]
fn local_rows_material_and_animated_skin_survive_reopen() {
    let dir = fixture("local");
    let key = json!({"node":0,"primitive":0});
    let query = |node| json!({"op":"query","key":{"node":node,"primitive":0},"vertices":[0,2],"pose":{"animation":0,"time_s":1}});
    let r=run(&dir,json!([{"op":"query_asset_capabilities","path":"in.gltf"},{"op":"open","path":"in.gltf"},
        {"op":"asset_edit","key":key,"edits":[{"kind":"uv","set":0,"vertex":0,"uv":[-1,0]},
        {"kind":"attribute","vertex":0,"name":"COLOR_0","values":[0,1,0,1]},
        {"kind":"skin","vertex":0,"joints":[1],"weights":[1]},
        {"kind":"morph","vertex":0,"name":"POSITION","target":0,"delta":[0,0,1]},
        {"kind":"material","material":1}]},{"op":"asset_fidelity","strict":true},query(0),{"op":"undo"},query(0),{"op":"redo"},{"op":"save","path":"out.mgb"}])).unwrap();
    assert_eq!(r[0]["primitives"][0]["instances"], json!([0, 1]));
    assert_eq!(r[3]["poses"].as_array().unwrap().len(), 4);
    assert_eq!(
        r[3]["bindings"][0]["streams"]["/attributes/TEXCOORD_0"],
        "exact"
    );
    assert_ne!(r[4], r[6]);
    let q = run(
        &dir,
        json!([{"op":"open","path":"out.mgb"},query(0),query(1),{"op":"query_asset_capabilities"}]),
    )
    .unwrap();
    assert_eq!(q[1], r[4]);
    assert_eq!(q[2], r[6]);
    assert_eq!(q[3]["primitives"][0]["material"], 1);
    assert_eq!(q[3]["primitives"][1]["material"], 0);
    assert_ne!(q[0]["nodes"][0]["mesh"], q[0]["nodes"][1]["mesh"]);
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn topology_reads_live_morph_rows_before_compaction() {
    let dir = fixture("transfer");
    let key = json!({"node":0,"primitive":0});
    let half: Value = serde_json::from_str("0.5").unwrap();
    let probe = json!({"op":"query","key":key,"vertices":[3],"pose":{"time_s":0}});
    let r=run(&dir,json!([
        {"op":"open","path":"in.gltf"},
        {"op":"asset_edit","key":key,"edits":[{"kind":"morph","vertex":0,"name":"POSITION","target":0,"delta":[0,0,2]}]},
        {"op":"region","key":key,"vertices":[0,1,2],"lock_boundary":false},
        {"op":"mesh_edit","action":{"kind":"split_edge","edge":[0,1],"t":half}},
        probe,{"op":"asset_fidelity"},
        {"op":"query","key":key,"vertices":[3,2,3]},
        {"op":"query","key":key,"vertices":[3,2,3],"faces":[0]},
        {"op":"save","path":"out.mgb"}
    ])).unwrap();
    assert_eq!(r[5]["bindings"][0]["added"][0]["source"], json!([0, 1, 2]));
    assert_eq!(
        r[5]["bindings"][0]["streams"]["/targets/0/POSITION"],
        "reconstructed"
    );
    let q = run(&dir, json!([{"op":"open","path":"out.mgb"},probe])).unwrap();
    assert_eq!(r[6]["vertices"], r[7]["vertices"]);
    assert_eq!(r[6]["triangles"], 2);
    assert_eq!(r[6]["next_vertex"], 4);
    assert_eq!(r[6]["vertices"][0]["editable"], true);
    assert_eq!(
        q[1]["vertices"][0]["world_mm"],
        r[4]["vertices"][0]["world_mm"]
    );
    assert_ne!(
        q[1]["vertices"][0]["world_mm"][2],
        q[1]["vertices"][0]["local_mm"][2]
    );
    fs::remove_dir_all(dir).unwrap();
}
#[test]
fn strict_quantization_blocks_publication_and_bad_bones() {
    let dir = fixture("strict");
    let half: Value = serde_json::from_str("0.5").unwrap();
    let color = json!({"kind":"attribute","name":"COLOR_0","vertex":1,"values":[half,0,0,1]});
    let batch = |row: Value, strict: bool, gate: bool| json!([{"op":"open","path":"in.gltf"},{"op":"asset_edit","key":{"node":0,"primitive":0},"edits":[row],"strict":strict},{"op":"asset_fidelity","strict":gate},{"op":"save","path":"out.mgb"}]);
    assert!(run(&dir, batch(color.clone(), true, false)).is_err());
    assert!(run(&dir, batch(color.clone(), false, true)).is_err());
    assert!(
        run(
            &dir,
            batch(
                json!({"kind":"skin","vertex":0,"joints":[2],"weights":[1]}),
                false,
                false
            )
        )
        .is_err()
    );
    assert!(!dir.join("out.mgb").exists());
    let ok = run(&dir, batch(color, false, false)).unwrap();
    assert_eq!(
        ok[2]["bindings"][0]["streams"]["/attributes/COLOR_0"],
        "approximate"
    );
    fs::remove_dir_all(dir).unwrap();
}
