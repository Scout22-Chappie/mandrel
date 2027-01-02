//! All texture inputs start with an actual hardware bake. The negative load
//! tests deliberately corrupt ONE channel, updating the content checksum
//! to exercise the pixel audit independently of manifest verification.
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{fs, io::Cursor, path::PathBuf, process::Command};

fn dir(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/quality")
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        })
        .join(name);
    fs::create_dir_all(&path).unwrap();
    path
}
fn run(name: &str, op: &str, expected: Option<&str>) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mandrel"));
    let mut args = op.split_whitespace();
    cmd.current_dir(dir(name))
        .arg(args.next().unwrap())
        .arg("asset.json")
        .args(args);
    if op == "bake" {
        cmd.args(["--adapter", "hardware"]);
    }
    let o = cmd.output().unwrap();
    if let Some(code) = expected {
        assert!(!o.status.success(), "{op} unexpectedly accepted {name}");
        let e = serde_json::from_slice::<Value>(&o.stderr).unwrap()["error"].clone();
        assert_eq!(e["code"], code, "{name} {op}: {e}");
        assert!(!dir(name).join("rejected.mgb").exists());
        e
    } else {
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice(&o.stdout).unwrap()
    }
}
fn write(name: &str, spec: &Value) {
    fs::write(
        dir(name).join("asset.json"),
        serde_json::to_vec(spec).unwrap(),
    )
    .unwrap();
}
#[test]
fn reject_puppet_and_eighty_thousand_triangle_sphere() {
    for (name, shape) in [
        (
            "puppet",
            json!({"type":"box","size":[decimal(5,1),decimal(15,1),decimal(2,1)]}),
        ),
        (
            "inflated",
            json!({"type":"sphere","radius":1,"segments":400,"rings":101}),
        ),
    ] {
        let mut spec = json!({"grade":"character","materials":[{"id":"plain","color":[180,140,120]}],
 "parts":[{"part_id":"torso","material":"plain","shape":shape}]});
        if name == "puppet" {
            spec["parts"].as_array_mut().unwrap().push(json!({"part_id":"head","material":"plain","translate":[0,decimal(91,2),0],"shape":{"type":"sphere","radius":decimal(16,2),"segments":8,"rings":5}}));
        }
        write(name, &spec);
        for cmd in ["check", "check --geometry-only", "check --adapter hardware"] {
            let e = run(name, cmd, Some("perfunctory_geometry"));
            if name == "inflated" {
                assert_eq!(e["details"]["bare_area_ratio"], decimal(10, 1));
            }
            assert!(e["part_id"].is_string());
        }
        assert_eq!(run(name, "inspect", None)["quality_status"], "not_checked");
        let exported = run(name, "export -o ordinary.mgb", None);
        assert_eq!(exported["quality_status"], "not_checked");
        assert_eq!(exported["verified"], false);
        let audit = Command::new("python")
            .args(["-B", "acceptance/mgb_oracle.py"])
            .arg(dir(name).join("ordinary.mgb"))
            .output()
            .unwrap();
        assert!(
            audit.status.success(),
            "{}",
            String::from_utf8_lossy(&audit.stderr)
        );
        let report: Value = serde_json::from_slice(&audit.stdout).unwrap();
        assert_eq!(
            report["primitives"],
            spec["parts"].as_array().unwrap().len()
        );
        assert!(report["triangles"].as_u64().unwrap() >= 12);
    }
}

fn lamp() -> Value {
    let bytes = fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/01_desk_lamp/lamp.json"
    ))
    .unwrap();
    let mut s: Value = serde_json::from_slice(&bytes).unwrap();
    s["bake"]["resolution"] = json!(1024);
    s["bake"]["ao_samples"] = json!(2);
    s["grade"] = json!("production");
    s
}
#[test]
fn reject_brdf_aliases_and_raw_gpu_outputs() {
    let mut spec = lamp();
    for p in spec["parts"].as_array_mut().unwrap() {
        p.as_object_mut()
            .unwrap()
            .retain(|k, _| k != "decal" && k != "high");
    }
    for m in spec["materials"].as_array_mut().unwrap().iter_mut() {
        *m = json!({"id":m["id"],"color":[84,85,92],"roughness":decimal(5,1)});
    }
    write("aliases", &spec);
    for cmd in ["check", "check --geometry-only", "check --adapter hardware"] {
        run("aliases", cmd, Some("perfunctory_materials"));
    }
    for (i, m) in spec["materials"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        m["metallic"] = json!(decimal(i as i128, 1));
    }
    for channel in ["base_color", "tangent_normal", "roughness"] {
        for (i, m) in spec["materials"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            if channel != "base_color" {
                m["color"] = json!([80 + i * 9, 120, 133]);
                m["finish"] = json!({"id":"finish","pattern":"paint","period_mm":decimal(17,1),
                "relief_mm":if channel=="roughness"{decimal(12,2)}else{decimal(0,1)},"roughness_variation":0});
            }
        }
        write(channel, &spec);
        let e = run(
            channel,
            "check --adapter hardware",
            Some("perfunctory_texture"),
        );
        assert_eq!(e["details"]["channel"], channel, "{e}");
    }
}
#[test]
fn reject_flat_maps_even_with_matching_manifest() {
    let name = "reload";
    write(name, &lamp());
    run(name, "bake", None);
    let root = dir(name).join("asset.maps");
    let manifest = root.join("manifest.json");
    let original: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    for (channel, file) in [
        ("base_color", "base_color"),
        ("tangent_normal", "normal"),
        ("roughness", "orm"),
        ("ao", "orm"),
    ] {
        let path = root.join(format!("{file}.png"));
        let bytes = fs::read(&path).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        for p in pixels.as_chunks_mut::<3>().0 {
            match channel {
                "base_color" => p.copy_from_slice(&[105, 95, 88]),
                "tangent_normal" => p.copy_from_slice(&[128, 128, 255]),
                "roughness" => p[1] = 120,
                "ao" => p[0] = 255,
                _ => unreachable!(),
            }
        }
        let mut buf = vec![];
        {
            let mut enc = png::Encoder::new(&mut buf, info.width, info.height);
            enc.set_color(png::ColorType::Rgb);
            enc.write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        fs::write(&path, &buf).unwrap();
        let mut altered = original.clone();
        let hash = buf.iter().fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ *b as u64).wrapping_mul(0x100000001b3)
        });
        altered["maps"][file]["fingerprint"] = json!(format!("{hash:016x}"));
        fs::write(&manifest, serde_json::to_vec(&altered).unwrap()).unwrap();
        let e = run(name, "check", Some("perfunctory_texture"));
        assert_eq!(e["details"]["channel"], channel, "{e}");
        let ordinary = run(name, "export -o ordinary.mgb", None);
        assert_eq!(ordinary["quality_status"], "not_checked");
        assert_eq!(ordinary["textures"], "baked");
        let e = run(name, "check", Some("perfunctory_texture"));
        assert_eq!(e["details"]["channel"], channel, "{e}");
        fs::write(path, bytes).unwrap();
    }
    fs::write(manifest, serde_json::to_vec(&original).unwrap()).unwrap();
}
