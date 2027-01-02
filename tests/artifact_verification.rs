#[path = "exact/compare.rs"]
mod compare;
mod exact;
use compare::Measure;
use exact::decimal;
fn native_job() -> Vec<Value> {
    let mut job = example();
    job[4]["encoding"] = json!("mgb");
    job[12]["path"] = json!("verified.mgb");
    job
}
fn first_x(bytes: &[u8], kind: u32) -> usize {
    let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let h: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
    let idx = |v: &Value| usize::try_from(v.as_u64().unwrap()).unwrap();
    let scene = &h["scenes"][idx(&h["scene"])];
    let node = &h["nodes"][idx(&scene["nodes"][0])];
    let prim = &h["meshes"][idx(&node["mesh"])]["primitives"][0];
    let a = &h["accessors"][idx(&prim["attributes"]["POSITION"])];
    assert_eq!(a["componentType"], kind);
    assert_eq!(a["type"], "VEC3");
    let view = &h["bufferViews"][idx(&a["bufferView"])];
    end + 8 + view.get("byteOffset").map_or(0, idx) + a.get("byteOffset").map_or(0, idx)
}
mod alignment_support;
use alignment_support::*;
use serde_json::{Value, json};
use std::{fs, process::Command};
#[test]
fn single_view_tamper() {
    let dir = fixture("tamper");
    let job = native_job();
    let r = run(&dir, &job, true);
    let verify = |ok| {
        let p = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&dir)
            .args([
                "studio",
                "verify_artifact",
                "expected.json",
                "verified.mgb",
                "verification.json",
            ])
            .output()
            .unwrap();
        assert_eq!(
            p.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&p.stderr)
        );
        if !ok {
            let e: Value = serde_json::from_slice(&p.stderr).unwrap();
            assert_eq!(e["error"]["code"], "post_save_mismatch");
        }
    };
    verify(true);
    let report = dir.join("verification.json");
    let original = fs::read(&report).unwrap();
    for ptr in [
        "/reload/max_upper_px",
        "/before_save/curves/0/redline_to_model/leaves/1",
        "/reload/render/readback_fingerprint",
        "/reload/units",
    ] {
        let mut fake = r[12].clone();
        *fake.pointer_mut(ptr).unwrap() = json!(0);
        fs::write(&report, serde_json::to_vec(&fake).unwrap()).unwrap();
        verify(false);
    }
    for (field, broken) in [
        ("t", json!([0, 0])),
        ("segment", json!(0)),
        ("bounds_px", json!([-1, 0])),
        ("bounds_px", json!([3, 1])),
        ("bounds_px", json!([null, null])),
        ("bounds_px", json!(["NaN", "Infinity"])),
    ] {
        let mut fake = r[12].clone();
        let leaf = &mut fake["reload"]["curves"][0]["model_to_redline"]["leaves"][1];
        assert_ne!(leaf[field], broken);
        leaf[field] = broken;
        fs::write(&report, serde_json::to_vec(&fake).unwrap()).unwrap();
        verify(false);
    }
    let mut fake = r[12].clone();
    fake["reload"]["curves"][0]
        .as_object_mut()
        .unwrap()
        .remove("budget_px")
        .unwrap();
    fs::write(&report, serde_json::to_vec(&fake).unwrap()).unwrap();
    verify(false);
    fs::write(&report, &original).unwrap();
    let model = dir.join("verified.mgb");
    let raw = fs::read(&model).unwrap();
    let mut other = job[..5].to_vec();
    other.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[decimal(1,1),0,0]}}));
    other.push(json!({"op":"save","path":"other.mgb"}));
    run(&dir, &other, true);
    let replacement = fs::read(dir.join("other.mgb")).unwrap();
    assert_ne!(raw, replacement);
    fs::write(&model, replacement).unwrap();
    verify(false);
    fs::write(&model, raw).unwrap();
    let src = dir.join("fixture.png");
    let mut image = fs::read(&src).unwrap();
    image.push(0);
    fs::write(src, image).unwrap();
    verify(false);
    assert_eq!(original, fs::read(report).unwrap());
}
#[test]
fn single_view_reject_scope() {
    let dir = fixture("scope");
    for (idx, k, val) in [
        (7, "limit_px", json!(decimal(51, 2))),
        (7, "scope", json!("selection")),
        (9, "bidirectional", json!(false)),
        (9, "visible_silhouette", json!(false)),
        (9, "max_error_px", json!(decimal(6, 1))),
        (9, "verified", json!(true)),
        (9, "keys", json!([])),
    ] {
        let mut job = native_job();
        job.remove(8);
        if idx == 9 {
            job[8]["spec"][k] = val
        } else {
            job[idx][k] = val
        }
        let err = run(&dir, &job, false);
        assert_eq!(err["code"], "invalid_studio");
        assert!(err["message"].as_str().unwrap().contains(if idx == 9 {
            "align_until"
        } else {
            "freeze_contract"
        }));
        assert!(!dir.join("expected.json").exists());
        assert!(!dir.join("verified.mgb").exists())
    }
}
#[test]
fn single_view_atomic() {
    let dir = fixture("atomic");
    let mut a = native_job();
    a.push(json!({"op":"invalid"}));
    assert_eq!(run(&dir, &a, false)["code"], "invalid_studio");
    assert!(!dir.join("before.png").exists());
    a.pop();
    a[12]["report"] = json!("absent/output.json");
    let err = run(&dir, &a, false);
    assert_eq!(err["code"], "io");
    assert!(!dir.join("expected.json").exists());
    assert!(!dir.join("verified.mgb").exists());
    fs::write(dir.join("verified.mgb"), b"previous").unwrap();
    let mut job = native_job();
    job.remove(10);
    job.remove(8);
    assert_eq!(run(&dir, &job, false)["code"], "io");
    assert_eq!(fs::read(dir.join("verified.mgb")).unwrap(), b"previous");
    assert!(!dir.join("verification.json").exists());
}
#[test]
fn single_view_budget_and_invalidation() {
    let dir = fixture("budget");
    let mut a = native_job();
    a[9]["spec"]["max_iterations"] = json!(1);
    a[9]["spec"]["max_step_px"] = json!(1);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "alignment_budget_exhausted");
    assert_eq!(e["details"]["iterations"].as_array().unwrap().len(), 1);
    assert_eq!(e["details"]["verified"], false);
    assert!(!dir.join("verified.mgb").exists());
    let mut job = native_job();
    job.remove(10);
    job.remove(8);
    job.insert(job.len() - 1, job[6].clone());
    let e = run(&dir, &job, false);
    assert_eq!(e["code"], "precision_unverified");
    assert_eq!(e["details"]["status"], "fail");
    assert!(!dir.join("verification.json").exists());
}

#[test]
fn single_view_float_reload() {
    let dir = fixture("float");
    let job = example();
    let mut a = job[..6].to_vec();
    a[1]["camera"]["target_mm"] = json!([8192000, 0, 0]);
    a[1]["camera"]["lens"]["px_per_mm"] = json!(1);
    a[2]["points_px"] = json!([
        [160, 40],
        [decimal(2225, 1), 40],
        [decimal(2225, 1), 165],
        [160, 165]
    ]);
    a.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[decimal(489,3),0,0]}}));
    // Reapply the old exchange lattice as an explicit measurement fault.
    // A 489 micrometre step at 8192 m rounds up to 1/1024 m. The
    // full-precision positive case is checked independently below.
    let rounded_steps = (489i128 * 1024 + 500000) / 1000000;
    let correction = decimal(rounded_steps * 9765625 - 4890000, 7);
    a.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[correction,0,0]}}));
    a.push(job[7].clone());
    a.push(json!({"op":"compare","reference":"front"}));
    a.push(json!({"op":"save","path":"quantized.mgb"}));
    let r = run(&dir, &a, true);
    assert_eq!(r[9]["status"], "fail");
    assert!(r[9]["max_lower_px"].scaled(10000) > 9765);
    let bytes = fs::read(dir.join("quantized.mgb")).unwrap();
    assert_eq!(&bytes[..4], b"MGB\0");
    let at = first_x(&bytes, 0x4d51);
    let numerator = num_bigint::BigInt::from_signed_bytes_le(&bytes[at..at + 32]);
    assert_eq!(
        numerator,
        num_bigint::BigInt::from(8192 * 1024 + 1) << 118usize
    );
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .args([
            "studio",
            "verify_artifact",
            "expected.json",
            "quantized.mgb",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let e: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(e["error"]["code"], "precision_unverified");
    assert_eq!(e["error"]["details"]["max_upper_px"], r[9]["max_upper_px"]);
    assert!(!dir.join("verification.json").exists())
}

#[test]
fn single_view_extra_semantics() {
    let dir = fixture("rejection");
    let job = native_job();
    let mut a = job[..3].to_vec();
    a[2]["points_px"] = json!([[48, 40], [102, 40], [80, 40], [160, 55]]);
    a[2]["role"] = json!("seam");
    a[2]["closed"] = json!(false);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "invalid_studio");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("crossing segments 0,2")
    );
    a[2]["points_px"] = json!([[48, 40], [102, 40], [80, 40]]);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "invalid_studio");
    assert!(e["message"].as_str().unwrap().contains("doubles back"));
    let mut b = job[..5].to_vec();
    b.extend([json!({"op":"redline_draw","reference":"front","id":"hole","part":"body","closed":true,"required":true,"role":"hole","points_px":[[100,95],[105,95],[105,105],[100,105]]}),json!({"op":"redline_lock","ids":["hole"]}),job[7].clone()]);
    let e = run(&dir, &b, false);
    assert_eq!(e["code"], "binding_invalid");
    assert!(e["message"].as_str().unwrap().contains("hole"));
    assert!(!dir.join("expected.json").exists());
    let mut c = job[..6].to_vec();
    c.push(json!({"op":"set_positions","world_mm":{"0":[decimal(49375,3),decimal(3675,2),6]}}));
    let e = run(&dir, &c, false);
    assert_eq!(e["code"], "invalid_studio");
    assert!(e["message"].as_str().unwrap().contains("collapsed"));
}

#[test]
fn single_view_wrong_decisions() {
    // A narrow outward spike. The chord is within 0.1 px of the target
    // everywhere, but the spike's tip is 0.75 px from the chord.
    let dir = draw("mutations", |x, y| {
        (40 * 8..240 * 8).contains(&x)
            && y < 190 * 8
            && 2 * y >= 2 * 40 * 8 - (12 - 15 * (x - 140 * 8).abs()).max(0)
    });
    let job = native_job();
    let mut a = job[..6].to_vec();
    a[2]["points_px"] = json!([[40, 40], [240, 40], [240, 190], [40, 190]]);
    let mut baseline = a.clone();
    baseline.extend([
        job[7].clone(),
        json!({"op":"compare","reference":"front"}),
        job[12].clone(),
    ]);
    let ok = run(&dir, &baseline, true);
    assert_eq!(ok[7]["status"], "pass");
    assert_eq!(ok[8]["reload"]["status"], "pass");
    a.extend([
 json!({"op":"redline_unlock","ids":["body.outer"]}),
 json!({"op":"redline_edit","id":"body.outer","edit":{"kind":"replace","start":0,"end":2,"points_px":[[40,40],[decimal(1399,1),40],[140,decimal(3925,2)],[decimal(1401,1),40],[240,40]]}}),
 job[3].clone(),json!({"op":"bind_curve","id":"body.outer","key":job[5]["key"],"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}),
 json!({"op":"freeze_contract","scope":"full_scene","reference":"front","path":"spike.json"}),
 json!({"op":"compare","reference":"front"})]);
    let failed = &run(&dir, &a, true)[11];
    assert_eq!(failed["status"], "fail");
    let curve = &failed["curves"][0];
    assert!(curve["redline_to_model"]["lower_px"].scaled(100) > 74);
    let miss = curve["redline_to_model"]["leaves"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| !matches!(l["segment"].as_u64(), Some(1 | 2)))
        .all(|l| l["bounds_px"][1].scaled(2) <= 1);
    // Incorrect verdicts exist only here. They all disagree with a known case.
    for (name, prediction) in [
        (
            "one way",
            curve["model_to_redline"]["upper_px"].scaled(2) <= 1,
        ),
        ("rms only", failed["rms_px"].scaled(2) <= 1),
        ("omitted peak", miss),
        ("wrong reload", ok[8]["reload"]["status"] == "pass"),
        ("always pass", true),
    ] {
        assert!(prediction, "{name} did not distinguish the counterexample")
    }
    assert_ne!(ok[8]["reload"]["status"], "inconclusive");
    let e = run(
        &dir,
        &[json!({"op":"verify_artifact","path":"verified.mgb","contract":"spike.json"})],
        false,
    );
    assert_eq!(e["code"], "post_save_mismatch");
}

#[test]
fn single_view_native_reload_keeps_submillimetres() {
    use num_bigint::BigInt;
    for (name, n, d, expected) in [
        ("fine", 489, 1000, "pass"),
        ("over", 9765625, 10000000, "fail"),
    ] {
        let dir = fixture(name);
        let job = native_job();
        let mut a = job[..6].to_vec();
        a[1]["camera"]["target_mm"] = json!([8192000, 0, 0]);
        a[1]["camera"]["lens"]["px_per_mm"] = json!(1);
        a[2]["points_px"] = json!([
            [160, 40],
            [decimal(2225, 1), 40],
            [decimal(2225, 1), 165],
            [160, 165]
        ]);
        let dx = decimal(n, if d == 1000 { 3 } else { 7 });
        a.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[dx,0,0]}}));
        a.extend([
            job[7].clone(),
            json!({"op":"compare","reference":"front"}),
            json!({"op":"save","path":"quantized.mgb"}),
        ]);
        let r = run(&dir, &a, true);
        assert_eq!(r[8]["status"], expected);
        let bytes = fs::read(dir.join("quantized.mgb")).unwrap();
        let at = first_x(&bytes, 0x4d51);
        let value = BigInt::from_signed_bytes_le(&bytes[at..at + 32]);
        let unit = BigInt::from(1) << 128usize;
        let divisor = BigInt::from(d) * 1000i32;
        assert_eq!(
            value,
            &unit * 8192i32 + (&unit * n + &divisor / 2i32) / divisor
        );
        if expected == "fail" {
            let error = run(
                &dir,
                &[
                    json!({"op":"verify_artifact","contract":"expected.json","path":"quantized.mgb"}),
                ],
                false,
            );
            assert_eq!(error["code"], "post_save_mismatch");
            let child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
                .current_dir(&dir)
                .args([
                    "studio",
                    "verify_artifact",
                    "expected.json",
                    "quantized.mgb",
                ])
                .output()
                .unwrap();
            assert!(!child.status.success());
            let failure: Value = serde_json::from_slice(&child.stderr).unwrap();
            let error = &failure["error"];
            assert_eq!(error["code"], "precision_unverified");
            assert!(error["details"]["max_lower_px"].scaled(10000) > 9765);
            assert_eq!(error["details"]["max_upper_px"], r[8]["max_upper_px"]);
        }
    }
}
