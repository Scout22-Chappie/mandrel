//! Public Studio CLI only. Encode Q127.128 fixtures independently of Mandrel.
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

struct Job(PathBuf);
impl Drop for Job {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}
fn fixed<const N: usize>(rows: &[[i32; N]]) -> Vec<u8> {
    let mut out = Vec::new();
    for &value in rows.iter().flatten() {
        out.extend([0; 16]);
        out.extend(i128::from(value).to_le_bytes());
    }
    out
}
fn fixture(points: &[[i32; 3]], faces: &[[u32; 3]], extra: &[(&str, &str, Vec<u8>)]) -> Job {
    let path = std::env::temp_dir().join(format!(
        "universal-heal-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let mut data = vec![];
    let mut views = vec![];
    let mut accessors = vec![];
    let mut append = |bytes: &[u8], kind: u32, shape: &str, n: usize| {
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        accessors
            .push(json!({"bufferView":views.len()-1,"componentType":kind,"type":shape,"count":n}));
        data.extend_from_slice(bytes);
        views.len() - 1
    };
    let mut streams = json!({"POSITION":append(&fixed(points),0x4d51,"VEC3",points.len())});
    for (name, shape, bytes) in extra {
        let kind = if name.starts_with("JOINTS_") {
            5121
        } else {
            0x4d51
        };
        streams[*name] = json!(append(bytes, kind, shape, points.len()));
    }
    let indices: Vec<_> = faces
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let id = append(&indices, 5125, "SCALAR", faces.len() * 3);
    let mut doc = json!({"asset":{"version":"2.0","format":"mandrel-binary-1"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":streams,"indices":id}]}],"buffers":[{"byteLength":data.len()}],"bufferViews":views,"accessors":accessors});
    if streams.get("JOINTS_0").is_some() {
        doc["nodes"] = json!([{"mesh":0,"skin":0},{}]);
        doc["skins"] = json!([{"joints":[1]}]);
        doc["scenes"][0]["nodes"] = json!([0, 1]);
    }
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut file = b"MGB\0".to_vec();
    for n in [1, 28 + header.len() + data.len(), header.len(), 0x4e4f534a] {
        file.extend((n as u32).to_le_bytes());
    }
    file.extend(header);
    file.extend((data.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(data);
    fs::write(path.join("source.mgb"), file).unwrap();
    Job(path)
}
impl Job {
    fn run(&self, commands: &[Value], success: bool) -> Value {
        fs::write(
            self.0.join("job.json"),
            serde_json::to_vec(commands).unwrap(),
        )
        .unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&self.0)
            .args(["studio", "job.json"])
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value =
            serde_json::from_slice(if success { &out.stdout } else { &out.stderr }).unwrap();
        v[if success { "results" } else { "error" }].clone()
    }
}
fn key() -> Value {
    json!({"node":0,"primitive":0})
}
fn open() -> Value {
    json!({"op":"open","path":"source.mgb"})
}
fn region(n: usize) -> Value {
    json!({"op":"region","key":key(),"vertices":(0..n).collect::<Vec<_>>(),"lock_boundary":false})
}
fn inspect() -> Value {
    json!({"op":"diagnose_mesh","key":key()})
}
fn heal(strategy: Value, budget: Value) -> Value {
    json!({"op":"heal_mesh","key":key(),"strategy":strategy,"budget":budget})
}

#[test]
fn sampled_wall_distinguishes_open_and_closed_surfaces() {
    let points = [
        [0, 0, 0],
        [2, 0, 0],
        [2, 3, 0],
        [0, 3, 0],
        [0, 0, 1],
        [2, 0, 1],
        [2, 3, 1],
        [0, 3, 1],
    ];
    let faces = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let check = |n| json!({"op":"diagnose_mesh","key":key(),"thresholds":{"min_wall_mm":n}});
    let j = fixture(&points, &faces, &[]);
    let r = j.run(&[open(), check(1000), check(1001)], true);
    assert_eq!(r[1]["counts"]["thin_walls"], 0);
    assert_eq!(r[2]["counts"]["thin_walls"], 4);
    assert_eq!(r[2]["wall_measurement"]["minimum_mm"], 1000);
    let opened = fixture(&points, &faces[1..], &[]);
    assert_eq!(
        opened.run(&[open(), check(1001)], false)["code"],
        "precision_unverified"
    );
}

#[test]
fn cleanup_plan_preview_undo_replay_and_reload() {
    let j = fixture(
        &[[0, 0, 0], [1, 0, 0], [0, 1, 0], [4, 4, 4]],
        &[[0, 1, 2], [1, 2, 0], [0, 1, 1]],
        &[],
    );
    let mut plan = heal(
        json!({"kind":"cleanup","remove":["duplicate_faces","degenerate","isolated_vertices"]}),
        json!({"max_removed_faces":2,"max_removed_vertices":1,"max_area_change_mm2":500000}),
    );
    plan["op"] = json!("propose_repair");
    let mut apply = heal(
        json!({"$step":3,"pointer":"/command/strategy"}),
        json!({"$step":3,"pointer":"/command/budget"}),
    );
    apply["revision"] = json!({"$step":3,"pointer":"/command/revision"});
    let r = j.run(
        &[
            open(),
            region(4),
            inspect(),
            plan.clone(),
            json!({"op":"preview","command":{"$step":3,"pointer":"/command"}}),
            inspect(),
            apply,
            inspect(),
            json!({"op":"undo"}),
            inspect(),
            json!({"op":"redo"}),
            inspect(),
            json!({"op":"session_save","path":"replay.json"}),
        ],
        true,
    );
    assert_eq!(r[2]["duplicate_faces"], json!([[0, 1]]));
    assert_eq!(r[2]["repeated_indices"], json!([2]));
    assert_eq!(r[2]["isolated_vertices"], json!([3]));
    assert_eq!(r[3]["committed"], false);
    assert_eq!(r[3]["delta"], r[4]["preview"]["delta"]);
    assert_eq!(r[6]["delta"], r[3]["delta"]);
    assert_eq!(r[6]["delta"]["area_change_mm2"], -500000);
    assert_eq!(r[6]["delta"]["removed_faces"], 2);
    assert_eq!(r[6]["delta"]["removed_vertices"], 1);
    assert_eq!(r[6]["delta"]["max_displacement_mm"], 0);
    assert_eq!(r[2], r[5]);
    assert_eq!(r[2], r[9]);
    assert_eq!(r[7]["vertices"], 3);
    assert_eq!(r[7]["faces"], 1);
    assert_eq!(r[7], r[11]);
    let replay = j.run(
        &[
            json!({"op":"session_load","path":"replay.json"}),
            inspect(),
            json!({"op":"save","path":"repaired.mgb"}),
        ],
        true,
    );
    assert_eq!(r[7], replay[1]);
    assert_eq!(
        r[7],
        j.run(
            &[json!({"op":"open","path":"repaired.mgb"}), inspect()],
            true
        )[1]
    );
    let mut stale = r[3]["command"].clone();
    stale["revision"] = json!("obsolete");
    assert_eq!(
        j.run(&[open(), region(4), stale], false)["code"],
        "stale_revision"
    );
    plan["budget"]["max_removed_faces"] = json!(1);
    assert_eq!(
        j.run(&[open(), region(4), plan], false)["code"],
        "repair_budget_exceeded"
    );
}

#[test]
fn opening_requires_intent_and_unknown_volume_fails_closed() {
    let j = fixture(
        &[[0, 0, 0], [3, 0, 0], [0, 3, 0], [0, 0, 3]],
        &[[0, 2, 1], [0, 1, 3], [0, 3, 2]],
        &[],
    );
    let mut c = heal(
        json!({"kind":"fill","ring":[1,2,3]}),
        json!({"max_added_faces":1}),
    );
    assert_eq!(
        j.run(&[open(), region(4), c.clone()], false)["code"],
        "constraint_conflict"
    );
    c["allow"] = json!({"openings":true});
    let r = j.run(&[open(), region(4), c.clone()], true);
    assert_eq!(r[2]["after"]["volume_mm3"], 4500000000i64);
    assert_eq!(r[2]["after"]["boundary"], json!([]));
    assert_eq!(r[2]["before"]["volume_status"], "unverified");
    assert!(r[2]["delta"]["volume_change_mm3"].is_null());
    c["budget"]["max_volume_change_mm3"] = json!(5000000000i64);
    assert_eq!(
        j.run(&[open(), region(4), c], false)["code"],
        "repair_budget_exceeded"
    );
}

#[test]
fn local_quality_repairs_count_replacements_not_only_net_growth() {
    let j = fixture(&[[0, 0, 0], [4, 0, 0], [2, 2, 0]], &[[0, 1, 2]], &[]);
    let mut c = heal(
        json!({"kind":"split_long","edge":[0,1]}),
        json!({"max_added_vertices":1,"max_added_faces":2,"max_removed_faces":1,"max_area_change_mm2":0}),
    );
    c["thresholds"] = json!({"max_edge_mm":3000});
    let r = j.run(&[open(), region(3), c], true);
    assert_eq!(r[2]["before"]["long_edges"][0]["length_mm"], 4000);
    assert_eq!(r[2]["after"]["long_edges"], json!([]));
    assert_eq!(r[2]["delta"]["added_faces"], 2);
    assert_eq!(r[2]["delta"]["removed_faces"], 1);
    let j = fixture(
        &[[0, 0, 0], [2, -1, 0], [4, 0, 0], [2, 2, 0]],
        &[[0, 1, 2], [0, 2, 3]],
        &[],
    );
    let mut c = heal(
        json!({"kind":"flip_diagonal","edge":[0,2]}),
        json!({"max_added_faces":2,"max_removed_faces":2}),
    );
    c["thresholds"] = json!({"max_aspect":3});
    let r = j.run(&[open(), region(4), c], true);
    assert_eq!(r[2]["before"]["skinny_faces"][0]["face"], 0);
    assert_eq!(r[2]["after"]["skinny_faces"], json!([]));
    assert_eq!(r[2]["delta"]["area_change_mm2"], 0);
}

#[test]
fn protected_seam_rejects_weld_and_explicit_rows_preserve_other_streams() {
    let mut normals = [[0, 0, 1]; 6];
    normals[3][2] = -1;
    let j = fixture(
        &[
            [0, 0, 0],
            [1, 0, 0],
            [0, 1, 0],
            [0, 0, 0],
            [-1, 0, 0],
            [0, -1, 0],
        ],
        &[[0, 1, 2], [3, 4, 5]],
        &[
            ("NORMAL", "VEC3", fixed(&normals)),
            (
                "TEXCOORD_0",
                "VEC2",
                fixed(&[[0, 0], [1, 0], [0, 1], [1, 0], [0, 1], [0, 0]]),
            ),
        ],
    );
    let w = heal(
        json!({"kind":"weld","keep":0,"remove":3}),
        json!({"max_removed_vertices":1,"max_added_faces":1,"max_removed_faces":1}),
    );
    let e = j.run(&[open(), region(6), w], false);
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("attribute discontinuity"),
        "{e}"
    );
    let mut n = heal(json!({"kind":"rebuild_normals","vertices":[3]}), json!({}));
    n["allow"] = json!({"normals":true});
    let mut u = heal(
        json!({"kind":"repair_uv","set":0,"values":[[3,[1,1]],[4,[0,1]],[5,[1,0]]]}),
        json!({}),
    );
    u["allow"] = json!({"uv":true});
    let r = j.run(
        &[
            open(),
            region(6),
            inspect(),
            n,
            u,
            json!({"op":"save","path":"attributes.mgb"}),
        ],
        true,
    );
    assert_eq!(r[2]["uv_seams"][0]["vertices"], json!([0, 3]));
    assert_eq!(r[2]["counts"]["uv_overlap"], 1);
    assert_eq!(r[2]["reversed_normals"], json!([3]));
    assert_eq!(r[3]["delta"]["attributes"]["uv_rows_changed"], 0);
    assert_eq!(r[4]["delta"]["attributes"]["uv_rows_changed"], 2);
    let reload = j.run(
        &[json!({"op":"open","path":"attributes.mgb"}), inspect()],
        true,
    );
    assert_eq!(reload[1]["uv_overlap"], json!([]));
    assert_eq!(reload[1]["normal_discontinuities"], json!([]));
    assert_eq!(reload[1]["reversed_normals"], json!([]));
    assert_eq!(reload[1]["counts"]["uv_seams"], 1);
}

#[test]
fn invalid_indices_never_enter_editable_geometry() {
    let j = fixture(&[[0, 0, 0], [1, 0, 0], [0, 1, 0]], &[[0, 1, 8]], &[]);
    let e = j.run(&[open(), inspect()], false);
    assert_eq!(e["details"]["face"], 0);
    assert_eq!(e["details"]["corner"], 2);
    assert_eq!(e["details"]["index"], 8);
}

#[test]
fn components_require_explicit_fan_partition_and_winding() {
    let j = fixture(
        &[[0, 0, 0], [1, 0, 0], [0, 1, 0], [-1, 0, 0], [0, -1, 0]],
        &[[0, 1, 2], [0, 3, 4]],
        &[],
    );
    let mut split = heal(
        json!({"kind":"separate_fan","vertex":0,"faces":[1]}),
        json!({"max_added_vertices":1,"max_added_faces":1,"max_removed_faces":1}),
    );
    split["allow"] = json!({"openings":true});
    let r = j.run(&[open(), region(5), split, inspect()], true);
    assert_eq!(
        r[2]["before"]["nonmanifold"],
        json!([{"disconnected_fan":0}])
    );
    assert_eq!(r[3]["nonmanifold"], json!([]));
    assert_eq!(r[3]["components"], 2);
    let j = fixture(
        &[[0, 0, 0], [1, 0, 0], [0, 1, 0], [0, 0, 1]],
        &[[0, 1, 2], [0, 3, 1], [0, 2, 3], [1, 3, 2]],
        &[],
    );
    let c = heal(
        json!({"kind":"flip_inward"}),
        json!({"max_added_faces":4,"max_removed_faces":4,"max_volume_change_mm3":0}),
    );
    let r = j.run(&[open(), region(4), c], true);
    assert_eq!(r[2]["before"]["inward"], true);
    assert_eq!(r[2]["after"]["inward"], false);
    assert_eq!(r[2]["delta"]["volume_change_mm3"], 0);
}

#[test]
fn invalid_weight_requires_opt_in_without_changing_joint_indices() {
    let j = fixture(
        &[[0, 0, 0], [1, 0, 0], [0, 1, 0]],
        &[[0, 1, 2]],
        &[
            ("JOINTS_0", "VEC4", vec![0; 12]),
            (
                "WEIGHTS_0",
                "VEC4",
                fixed(&[[2, 0, 0, 0], [1, 0, 0, 0], [1, 0, 0, 0]]),
            ),
        ],
    );
    let mut c = heal(json!({"kind":"normalize_weights"}), json!({}));
    assert_eq!(
        j.run(&[open(), region(1), c.clone()], false)["code"],
        "constraint_conflict"
    );
    c["allow"] = json!({"weights":true});
    let r = j.run(&[open(), region(1), c, inspect()], true);
    assert_eq!(r[2]["before"]["invalid_weights"][0]["vertex"], 0);
    assert_eq!(r[3]["invalid_weights"], json!([]));
    assert_eq!(r[2]["delta"]["attributes"]["weight_rows_changed"], 1);
    assert_eq!(
        r[2]["delta"]["attributes"]["streams"]["/attributes/JOINTS_0"]["changed_vertices"],
        json!([])
    );
}
