//! Exercise real HLSL sampling, LSCM packing and multi-view reuse, not a CPU stand-in.
#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn sculpt_atlas_and_render_set() {
    let dir = std::path::Path::new("target/cli-tests")
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        })
        .join("sculpt");
    fs::create_dir_all(&dir).unwrap();
    let write = |file: &str, value: Value| {
        fs::write(dir.join(file), serde_json::to_vec(&value).unwrap()).unwrap()
    };
    let run = |args: &[&str]| {
        let r = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            r.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&r.stderr)
        );
        serde_json::from_slice::<Value>(&r.stdout).unwrap()
    };
    let spec = json!({
        "bake":{"resolution":512,"seed":713,"ao_samples":3,"ao_radius":decimal(12,3),"edge_width":decimal(1,3)},
        "materials":[{"id":"foam","color":[255,255,255],"roughness":decimal(88,2),
          "finish":{"id":"cells","pattern":"eva","period_mm":decimal(9,1),"relief_mm":decimal(8,2),"roughness_variation":decimal(16,2)}}],
        "parts":[{"part_id":"test","material":"foam","shape":{
            "type":"sdf","cell_mm":decimal(16,1),"edge_mm":decimal(185,2),"bounds_mm":[[-24,-24,-24],[24,24,24]],
            "field":{"type":"torus","center":[0,0,0],"axis":[0,0,1],"major":13,"minor":5}
        }}]
    });
    write("ring.json", spec);
    let audit = run(&["inspect", "ring.json"]);
    let ring = &audit["parts"][0];
    assert_eq!(ring["euler_characteristic"], 0);
    assert_eq!(ring["uv"]["overlap_ratio"], decimal(0, 0));
    assert!(ring["uv"]["stretch_mean"].scaled(100) < 115);
    assert!(ring["max_edge_altitude_ratio"].scaled(1) < 4);
    let probe = run(&[
        "render",
        "ring.json",
        "--adapter",
        "hardware",
        "--pass",
        "part_id",
        "--size",
        "64",
        "-o",
        "probe.png",
    ]);
    assert_eq!(probe["adapter"]["actual"], "hardware");
    {
        let device = "hardware";
        let bake = run(&["bake", "ring.json", "--adapter", device]);
        assert_eq!(bake["adapter"]["actual"], device);
        let passes = [
            "shaded",
            "wireframe",
            "uv_checker",
            "curvature",
            "tangent_normal",
        ];
        write(
            "views.json",
            json!(passes.map(|p| json!([
                "--adapter",
                device,
                "--size",
                "256",
                "--pass",
                p,
                "--view",
                "front",
                "-o",
                format!("{device}-{p}.png")
            ]))),
        );
        let views = run(&["render-set", "ring.json", "views.json"]);
        for (i, p) in passes.iter().enumerate() {
            assert_eq!(views[i]["pass"], *p);
            assert_eq!(views[i]["adapter"]["actual"], device);
            assert_eq!(views[i]["bake_key"], bake["key"]);
            assert!(views[i]["foreground_pixels"].as_u64().unwrap() > 9000);
        }
    }
}
