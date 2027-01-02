//! Exercise the public CLI. No private fixtures, installed codecs or GPU.
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

struct Work(PathBuf);
impl Work {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "mandrel-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&path).unwrap();
        fs::write(
            path.join("source.ObJ"),
            "mtllib finish.MTL\no mesh\nv 0 0 0\nv 0.1 0 0\nv 0 1 0\nusemtl tint\nf -3 -2 -1\n",
        )
        .unwrap();
        fs::write(path.join("finish.MTL"), "newmtl tint\nKd 1 0 0\nd 0.5\n").unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str], success: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&self.0)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{:?}: {} {}",
            args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if success {
            serde_json::from_slice(&out.stdout).unwrap()
        } else {
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].take()
        }
    }
    fn batch(&self, job: &Value, success: bool) -> Value {
        fs::write(self.0.join("jobs.json"), serde_json::to_vec(job).unwrap()).unwrap();
        self.run(&["exchange", "jobs.json"], success)
    }
    fn read(&self, path: &str) -> Vec<u8> {
        fs::read(self.0.join(path)).unwrap()
    }
    fn clean(&self) {
        for entry in fs::read_dir(&self.0).unwrap() {
            assert!(
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".mandrel-exchange-")
            );
        }
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn mixed_formats_dry_run_strict_budget_and_resume() {
    let w = Work::new("exchange-policy");
    let mut job = json!({"dry_run":true,"atomic_batch":true,"verify_after_write":true,"jobs":[
        {"input":"source.ObJ","output":"view.glTF"},{"input":"source.ObJ","output":"packed.GlB"},
        {"input":"source.ObJ","output":"editable.MgB"},{"input":"source.ObJ","output":"flat.STL"},
        {"input":"source.ObJ","output":"flat.pLy"},{"input":"source.ObJ","output":"mesh.OBJ"}
    ]});
    let plan = w.batch(&job, true);
    let scene = &plan["results"][0];
    assert_eq!(scene["status"], "planned");
    assert!(scene["precision"]["rounded"].as_u64().unwrap() > 0);
    assert_eq!(scene["inputs"].as_array().unwrap().len(), 2);
    assert_eq!(scene["resources"], json!(["view.bin"]));
    assert_eq!(scene["counts"]["materials"], 1);
    assert_eq!(plan["results"][3]["material_changes"], "not_representable");
    assert_eq!(fs::read_dir(&w.0).unwrap().count(), 3);
    job["dry_run"] = json!(false);
    job["strict"] = json!(true);
    job["allow_loss"] = json!(["source_layout"]);
    assert_eq!(w.batch(&job, false)["code"], "exchange_loss");
    job["allow_loss"] = json!(true);
    job["max_output_bytes"] = json!(plan["output_bytes"].as_u64().unwrap() - 1);
    assert_eq!(w.batch(&job, false)["code"], "exchange_budget");
    assert_eq!(fs::read_dir(&w.0).unwrap().count(), 3);
    job["max_output_bytes"] = plan["output_bytes"].clone();
    let written = w.batch(&job, true);
    for (a, b) in plan["results"]
        .as_array()
        .unwrap()
        .iter()
        .zip(written["results"].as_array().unwrap())
    {
        assert_eq!(b["status"], "written");
        assert_eq!(b["verification"], "verified");
        assert_eq!(a["files"], b["files"]);
        for file in b["files"].as_array().unwrap() {
            let data = w.read(file["path"].as_str().unwrap());
            let hash = data.iter().fold(0xcbf29ce484222325u64, |h, &n| {
                (h ^ u64::from(n)).wrapping_mul(0x100000001b3)
            });
            assert_eq!(file["bytes"], data.len());
            assert_eq!(file["fingerprint"], format!("{hash:016x}"));
        }
    }
    job["overwrite"] = json!(false);
    assert_eq!(w.batch(&job, false)["code"], "exchange_exists");
    job["resume"] = json!(true);
    assert!(
        w.batch(&job, true)["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["status"] == "skipped")
    );
    let bin = w.read("view.bin");
    fs::write(w.0.join("view.bin"), b"stale").unwrap();
    assert_eq!(w.batch(&job, false)["code"], "exchange_exists");
    assert_eq!(w.read("view.bin"), b"stale");
    job["overwrite"] = json!(true);
    assert_eq!(w.batch(&job, true)["results"][0]["status"], "written");
    assert_eq!(w.read("view.bin"), bin);
    for f in [
        "view.glTF",
        "packed.GlB",
        "flat.STL",
        "flat.pLy",
        "mesh.OBJ",
    ] {
        let r = w.run(
            &["convert", f, "-o", "readback.MGB", "--verify-after-write"],
            true,
        );
        assert_eq!(r["counts"]["meshes"], 1);
    }
    w.clean();
}

#[test]
fn collision_checks_cover_referenced_inputs_and_generated_resources() {
    let w = Work::new("exchange-conflicts");
    let mtl = w.read("finish.MTL");
    for jobs in [
        json!([{"input":"source.ObJ","output":"finish.obj"}]),
        json!([{"input":"source.ObJ","output":"A.gltf"},{"input":"source.ObJ","output":"./a.GLTF"}]),
        json!([{"input":"source.ObJ","output":"a.glb","preset":"unity"},{"input":"source.ObJ","output":"A.gltf","preset":"unity"}]),
        json!([{"input":"source.ObJ","output":"SOURCE.OBJ"}]),
    ] {
        assert_eq!(
            w.batch(&json!({"jobs":jobs,"atomic_batch":true}), false)["code"],
            "exchange_collision"
        );
        assert_eq!(w.read("finish.MTL"), mtl);
        assert_eq!(fs::read_dir(&w.0).unwrap().count(), 3);
    }
    w.run(&["convert", "source.ObJ", "-o", "archive.gltf"], true);
    fs::rename(w.0.join("archive.gltf"), w.0.join("renamed.Gltf")).unwrap();
    let payload = w.read("archive.bin");
    assert_eq!(
        w.run(&["convert", "renamed.Gltf", "-o", "archive.gltf"], false)["code"],
        "exchange_collision"
    );
    assert_eq!(w.read("archive.bin"), payload);
    fs::hard_link(w.0.join("source.ObJ"), w.0.join("alias.obj")).unwrap();
    w.run(&["convert", "source.ObJ", "-o", "alias.obj"], false);
    assert_eq!(w.read("source.ObJ"), w.read("alias.obj"));
    w.clean();
}

#[test]
fn ordered_continue_and_atomic_failure_have_distinct_publication_semantics() {
    let w = Work::new("exchange-errors");
    let mut job = json!({"continue_on_error":true,"atomic_batch":true,"jobs":[
        {"input":"missing.obj","output":"first.obj"},{"input":"source.ObJ","output":"kept.glb"},
        {"input":"source.ObJ","output":"unsupported.USD"}
    ]});
    let e = w.batch(&job, false);
    assert_eq!(e["details"]["failed"], 2);
    assert!(!w.0.join("kept.glb").exists());
    job["atomic_batch"] = json!(false);
    let e = w.batch(&job, false);
    assert_eq!(e["details"]["results"][1]["status"], "written");
    assert!(w.read("kept.glb").starts_with(b"glTF"));
    let e=w.batch(&json!({"jobs":[{"input":"kept.glb","output":"next.mgb"},{"input":"next.mgb","output":"next.gltf"}]}),true);
    assert_eq!(e["results"][1]["counts"]["materials"], 1);
    let mut doc: Value = serde_json::from_slice(&w.read("next.gltf")).unwrap();
    doc["meshes"][0]["primitives"][0]["extensions"] =
        json!({"KHR_draco_mesh_compression":{"bufferView":0}});
    fs::write(w.0.join("unknown.GLTF"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let e = w.run(
        &[
            "convert",
            "unknown.GLTF",
            "-o",
            "invalid.mgb",
            "--allow-loss",
        ],
        false,
    );
    assert_eq!(e["code"], "unsupported_exchange");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("KHR_draco_mesh_compression")
    );
    assert!(!w.0.join("invalid.mgb").exists());
    w.clean();
}

#[test]
fn texture_resources_are_protected_and_corrupt_images_do_not_publish() {
    let w = Work::new("exchange-textures");
    let mut encoded = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut encoded, 2, 1);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[17, 211])
            .unwrap();
    }
    for name in ["a.PNg", "b.PNg", "c.PNg"] {
        fs::write(w.0.join(name), &encoded).unwrap();
    }
    let mut batch = json!({"atomic_batch":true,"verify_after_write":true,"jobs":[
        {"input":"a.PNg","output":"B.png","operations":[{"op":"pack_orm","roughness":"b.PNg","metallic":"c.PNg"}]}
    ]});
    assert_eq!(w.batch(&batch, false)["code"], "exchange_collision");
    assert_eq!(w.read("b.PNg"), encoded);
    batch["jobs"][0]["output"] = json!("orm.tIFf");
    let report = w.batch(&batch, true);
    assert_eq!(report["results"][0]["inputs"].as_array().unwrap().len(), 3);
    assert_eq!(report["results"][0]["channels"], 3);
    fs::write(w.0.join("bad.PnG"), b"\x89PNG\r\n\x1a\nshort").unwrap();
    fs::write(w.0.join("finish.MTL"), "newmtl tint\nmap_Kd bad.PnG\n").unwrap();
    w.run(
        &["convert", "source.ObJ", "-o", "bad.GLb", "--atomic-batch"],
        false,
    );
    assert!(!w.0.join("bad.GLb").exists());
    w.clean();
}

#[test]
fn sharing_violation_restores_previous_files_and_removes_new_sidecars() {
    use std::os::windows::fs::OpenOptionsExt;
    let w = Work::new("exchange-rollback");
    fs::create_dir(w.0.join("other")).unwrap();
    fs::write(w.0.join("old.gltf"), b"previous").unwrap();
    fs::write(w.0.join("other/held.glb"), b"locked").unwrap();
    // Let preflight open and fingerprint the second file, but refuse DELETE
    // access so that its move fails after the first package has committed.
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(w.0.join("other/held.glb"))
        .unwrap();
    let job = json!({"atomic_batch":true,"jobs":[{"input":"source.ObJ","output":"old.gltf"},{"input":"source.ObJ","output":"other/held.glb"}]});
    let e = w.batch(&job, false);
    assert_eq!(e["details"]["rollback_status"], "rolled_back", "{e}");
    assert_eq!(w.read("old.gltf"), b"previous");
    assert_eq!(w.read("other/held.glb"), b"locked");
    assert!(!w.0.join("old.bin").exists());
    assert_eq!(fs::read_dir(w.0.join("other")).unwrap().count(), 1);
    w.clean();
    drop(locked);
    w.batch(&job, true);
    assert!(w.read("other/held.glb").starts_with(b"glTF"));
    w.clean();
}
