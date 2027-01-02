#[path = "exact/frozen.rs"]
mod frozen;
use serde_json::Value;
use std::{fs, path::Path, process::Command};
#[test]
fn animated_portraits_keep_split_corner_target_correspondence() {
    let dir = Path::new("models/head_01_east_asian_portrait");
    let work = Path::new("target/cli-tests")
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        })
        .join("portrait");
    fs::create_dir_all(&work).unwrap();
    for (style, n) in [("bare", 0), ("worn", 1)] {
        let out = work.join(format!("{style}.mgb"));
        let result = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .arg("export")
            .arg(dir.join("portrait.json"))
            .args(["--set", &format!("glasses={n}"), "-o"])
            .arg(&out)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let bytes = fs::read(&out).unwrap();
        let len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let g: Value = serde_json::from_slice(&bytes[20..20 + len]).unwrap();
        let nodes = g["nodes"].as_array().unwrap();
        assert_eq!(nodes.iter().any(|v| v["name"] == "rims"), n == 1);
        assert!(g["skins"][0]["joints"].as_array().unwrap().len() >= 5);
        let animation = &g["animations"][0];
        let mut count = 0;
        for channel in animation["channels"].as_array().unwrap() {
            if channel["target"]["path"] != "weights" {
                continue;
            }
            count += 1;
            let node = &nodes[channel["target"]["node"].as_u64().unwrap() as usize];
            assert_eq!(node["skin"], 0);
            let m = &g["meshes"][node["mesh"].as_u64().unwrap() as usize];
            let p = &m["primitives"][0];
            let targets = p["targets"].as_array().unwrap();
            let sample = &animation["samplers"][channel["sampler"].as_u64().unwrap() as usize];
            let accessor = |k: &Value| &g["accessors"][k.as_u64().unwrap() as usize];
            assert_eq!(m["extras"]["targetNames"][0], "blink");
            assert_eq!(targets.len(), if node["name"] == "head" { 3 } else { 1 });
            assert_eq!(
                accessor(&sample["output"])["count"].as_u64().unwrap(),
                accessor(&sample["input"])["count"].as_u64().unwrap() * targets.len() as u64
            );
            for t in targets {
                for key in ["POSITION", "NORMAL"] {
                    assert_eq!(
                        accessor(&p["attributes"][key])["count"],
                        accessor(&t[key])["count"]
                    );
                }
                assert_ne!(
                    accessor(&t["POSITION"])["min"],
                    accessor(&t["POSITION"])["max"]
                );
            }
        }
        assert_eq!(count, 5);
        frozen::compare(dir.join(format!("{style}.glb")), &out);
    }
}
