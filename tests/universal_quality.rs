//! Public CLI, MCP and Studio. No installed assets or graphics adapter required.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn asset() -> Value {
    json!({"materials":[{"id":"plain","color":[100,130,150]}],
        "parts":[{"part_id":"a17","material":"plain","shape":{"type":"box","size":[6,2,8]}}]})
}

fn fixture(name: &str, pair: bool) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/universal-quality")
        .join(std::process::id().to_string())
        .join(name);
    fs::create_dir_all(&dir).unwrap();
    let mut doc = asset();
    if pair {
        let mut other = doc["parts"][0].clone();
        other["part_id"] = json!("b_5");
        other["translate"] = json!([7, 0, 0]);
        doc["parts"].as_array_mut().unwrap().push(other);
    }
    fs::write(dir.join("asset.json"), doc.to_string()).unwrap();
    dir
}

fn run(dir: &Path, args: &[&str], success: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{args:?}: {} {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(if success { &out.stdout } else { &out.stderr }).unwrap();
    if success { v } else { v["error"].clone() }
}
fn check(dir: &Path, policy: Value, success: bool) -> Value {
    fs::write(dir.join("quality.json"), policy.to_string()).unwrap();
    let r = run(
        dir,
        &["check", "asset.json", "--profile", "quality.json"],
        success,
    );
    if success {
        r["quality_gate"]["profile"].clone()
    } else {
        r
    }
}
fn row<'a>(report: &'a Value, name: &str) -> &'a Value {
    report["measurements"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["rule_id"] == name)
        .unwrap()
}

#[test]
fn strict_is_opt_out_only_and_nonlegacy_profiles_do_not_need_a_bake() {
    let dir = fixture("minimal", false);
    let default = run(&dir, &["check", "asset.json"], false);
    assert_eq!(default["code"], "perfunctory_geometry");
    let legacy = run(&dir, &["check", "asset.json", "--profile", "legacy"], false);
    assert_eq!(default["message"], legacy["message"]);
    assert_eq!(
        check(&dir, json!({"preset":"legacy"}), false)["code"],
        default["code"]
    );
    for preset in [
        "basic",
        "custom",
        "engineering",
        "game_lowpoly",
        "game_highpoly",
        "stylized",
        "architecture",
        "organic",
        "print",
        "manufacturing",
    ] {
        let v = run(&dir, &["check", "asset.json", "--profile", preset], true);
        assert_eq!(v["quality_status"], "pass");
        let report = &v["quality_gate"]["profile"];
        assert_eq!(report["basic"]["triangles"], 12);
        if preset == "print" {
            assert_eq!(row(report, "wall_thickness_mm")["location"]["samples"], 12);
            assert_eq!(row(report, "closed")["actual"], 1);
            assert_eq!(row(report, "manifold")["actual"], 1);
        }
    }
    for preset in ["character", "production", "realistic"] {
        let e = run(&dir, &["check", "asset.json", "--profile", preset], false);
        assert_eq!(e["code"], "quality_profile_failed");
        if preset == "realistic" {
            assert_eq!(row(&e["details"], "texture_detail")["status"], "unverified");
        } else {
            assert_eq!(row(&e["details"], "triangles")["actual"], 12);
        }
    }
    assert_eq!(
        run(&dir, &["export", "asset.json", "-o", "ordinary.mgb"], true)["quality_status"],
        "not_checked"
    );
}

#[test]
fn presets_compose_and_report_all_findings_in_world_units() {
    let dir = fixture("rules", true);
    let mut policy = json!({"preset":"engineering","presets":["game_lowpoly"],"rules":{
        "manifold":{"enabled":false},
        "vertices":{"scope":"part","target":["a17","b_5"],"exceptions":["a17"],"threshold":{"max":7},"tolerance":1},
        "triangles":{"scope":"scene","threshold":23,"severity":"warning"},
        "width_mm":{"scope":"scene","threshold":[13000,13000]},
        "height_mm":{"target":"a17","threshold":{"min":2002},"severity":"info"},
        "gap_mm":{"scope":"pair","target":["a17","b_5"],"threshold":[999,1001]}
    }});
    let r = check(&dir, policy.clone(), true);
    assert_eq!(row(&r, "triangles")["actual"], 24);
    assert_eq!(r["summary"]["warnings"], 1);
    assert_eq!(row(&r, "height_mm")["error"], 2);
    assert_eq!(row(&r, "vertices")["affected_objects"], json!(["b_5"]));
    assert_eq!(row(&r, "vertices")["status"], "within_tolerance");
    assert_eq!(row(&r, "gap_mm")["actual"], 1000);
    assert!(
        r["measurements"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["rule_id"] != "manifold")
    );
    policy["rules"]["vertices"]["tolerance"] = json!(0);
    policy["rules"]["gap_mm"]["threshold"] = json!({"max":950});
    let e = check(&dir, policy, false);
    assert_eq!(e["code"], "quality_profile_failed");
    assert_eq!(e["details"]["summary"]["errors"], 2);
    let gap = row(&e["details"], "gap_mm");
    assert_eq!(gap["error"], 50);
    assert_eq!(gap["expected"]["max"], 950);
    assert_eq!(gap["location"]["witness_mm"].as_array().unwrap().len(), 2);
    assert!(gap["suggestions"][0].is_string());
    assert_eq!(gap["auto_repairable"], false);
}

#[test]
fn coincident_shells_are_not_reported_as_face_contact() {
    let dir = fixture("overlap", true);
    let policy = json!({"rules":{"contact":{},"collision":{}}});
    let path = dir.join("asset.json");
    let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    doc["parts"][1]["translate"] = json!([6, 0, 0]);
    fs::write(&path, doc.to_string()).unwrap();
    let r = check(&dir, policy.clone(), true);
    assert_eq!(row(&r, "contact")["actual"], 1);
    assert_eq!(row(&r, "collision")["actual"], 0);
    doc["parts"][1]["translate"] = json!([0, 0, 0]);
    fs::write(&path, doc.to_string()).unwrap();
    let e = check(&dir, policy, false);
    assert_eq!(row(&e["details"], "collision")["actual"], 1);
    assert_eq!(row(&e["details"], "contact")["actual"], 0);
}

#[test]
fn contract_without_grade_checks_dimensions_axes_and_contacts() {
    let dir = fixture("contract", true);
    let part = json!({"material":"plain","size_mm":[6000,2000,8000],"tolerance_mm":0,"roughness":[0,1],"metallic":[0,1]});
    let mut policy = json!({"kind":"assembly","parts":{"a17":part,"b_5":part},
        "axes":[{"part":"a17","origin_mm":[0,0,0],"direction":[0,1,0],"ring":[0,1,2],"radius_mm":5000,"tolerance_mm":0}],
        "gaps":[{"a":"a17","b":"b_5","range_mm":[1000,1000]}]});
    let report = check(&dir, policy.clone(), true);
    assert_eq!(report["contacts"][0]["distance_mm"], 1000);
    assert_eq!(report["axes"][0]["radial_error_mm"], 0);
    assert_eq!(report["parts"]["a17"]["area_m2"], 152);
    policy["axes"][0]["radius_mm"] = json!(4998);
    let e = check(&dir, policy, false);
    assert_eq!(e["code"], "profile_axis_mismatch");
    assert_eq!(e["details"]["measurement"]["error"], 2);
}

#[test]
fn overrides_are_explicit_and_malformed_targets_never_pass() {
    let dir = fixture("validation", true);
    let r = check(
        &dir,
        json!({"preset":"production","rules":[
            {"id":"vertices","enabled":false},{"id":"brdf_count","enabled":false},{"id":"bare_area_ratio","enabled":false},
            {"id":"triangles","target":"a17","threshold":{"max":12}},
            {"id":"triangles","target":"b_5","threshold":{"min":13},"severity":"warning"}
        ]}),
        true,
    );
    assert_eq!(r["summary"]["warnings"], 1);
    assert_eq!(r["measurements"][1]["affected_objects"], json!(["b_5"]));
    for bad in [
        json!({"preset":"legacy","rules":{"triangles":{"enabled":false}}}),
        json!({"preset":"unknown"}),
        json!({"rules":{"unknown":{}}}),
        json!({"rules":{"triangles":{"threshold":{"max":-1}}}}),
        json!({"rules":{"triangles":{"threshold":[20,10]}}}),
        json!({"rules":{"manifold":{"enabled":null}}}),
        json!({"rules":{"manifold":{"target":"A17"}}}),
        json!({"rules":{"manifold":{"exceptions":["missing"]}}}),
        json!({"rules":{"manifold":{"severity":"warnng"}}}),
        json!({"rules":{"manifold":{"tolerance":-1}}}),
        json!({"rules":{"manifold":{"scope":"pair"}}}),
        json!({"rules":{"contact":{"target":["a17"]}}}),
        json!({"rules":{"closed":{"enabeld":true}}}),
    ] {
        assert_eq!(check(&dir, bad, false)["code"], "invalid_quality_profile");
    }
}

#[test]
fn raw_cage_limit_is_legacy_but_broken_references_are_never_optional() {
    let dir = fixture("raw", false);
    let mut doc = asset();
    doc["parts"][0]["shape"] = json!({"type":"control_cage","levels":1,"positions":vec![[0,0,0];513],"faces":[[0,[1,2,513]]]});
    fs::write(dir.join("asset.json"), doc.to_string()).unwrap();
    assert_eq!(
        run(&dir, &["check", "asset.json", "--profile", "legacy"], false)["code"],
        "perfunctory_geometry"
    );
    assert_eq!(
        run(&dir, &["check", "asset.json", "--profile", "basic"], false)["code"],
        "invalid_cage"
    );
}

#[test]
fn studio_finish_does_not_publish_on_profile_failure() {
    let dir = fixture("studio", false);
    let path = format!(
        "out-{}.mgb",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut job = json!([{"op":"native_open","path":"asset.json"},{"op":"finish_asset","profile":"production","path":path,"without_maps":true}]);
    fs::write(dir.join("job.json"), job.to_string()).unwrap();
    assert_eq!(
        run(&dir, &["studio", "job.json"], false)["code"],
        "quality_profile_failed"
    );
    assert!(!dir.join(&path).exists());
    job[1]["profile"] = json!("basic");
    fs::write(dir.join("job.json"), job.to_string()).unwrap();
    let v = run(&dir, &["studio", "job.json"], true);
    assert_eq!(v["results"][1]["quality_status"], "pass");
    assert_eq!(&fs::read(dir.join(&path)).unwrap()[..4], b"MGB\0");
}

#[test]
fn mcp_failed_check_does_not_infect_the_next_profile() {
    let dir = fixture("mcp", false);
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (id, (name, args)) in [
        ("new", json!({"path":"test.json","project":asset()})),
        ("check", json!({"args":["--profile","legacy"]})),
        ("check", json!({"args":["--profile","basic"]})),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":id+1,"method":"tools/call","params":{"name":name,"arguments":args,"_meta":{"mandrel":{"mode":"full"}}}})).unwrap();
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    let responses = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["result"].clone())
        .collect::<Vec<_>>();
    assert_eq!(responses[1]["isError"], true);
    assert_eq!(responses[2]["isError"], false, "{}", responses[2]);
    assert_eq!(
        responses[2]["structuredContent"]["quality_gate"]["profile"]["basic"]["triangles"],
        12
    );
}
