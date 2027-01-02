//! Public CLI and MCP only; no renderer, fixture library or linked geometry code.
#[path = "exact/compare.rs"]
mod compare;
mod exact;
use compare::Measure;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
};

fn dir(case: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/universal-sculpt")
        .join(std::process::id().to_string())
        .join(case);
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn project(shape: Value, ops: Value) -> Value {
    json!({"materials":[{"id":"ocher","color":[171,124,61]}],"parts":[{"part_id":"study-31","material":"ocher","shape":shape}],"ops":ops})
}
fn sphere() -> Value {
    json!({"type":"sphere","radius":1,"segments":16,"rings":8})
}
fn stroke(brush: &str) -> Value {
    json!({"type":"sculpt_stroke","part_id":"study-31","path":[[0,0,1]],"radius":decimal(8,1),"strength":decimal(2,2),"brush":brush,"direction":[0,0,1]})
}
fn inspect(case: &str, doc: &Value, ok: bool) -> Value {
    let d = dir(case);
    fs::write(d.join("shape.json"), doc.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(d)
        .args(["inspect", "shape.json"])
        .output()
        .unwrap();
    assert_eq!(
        result.status.success(),
        ok,
        "{doc}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(if ok { &result.stdout } else { &result.stderr }).unwrap()
}

#[test]
fn deformation_signs_pressure_and_seed_replay() {
    for brush in [
        "deflate", "pinch", "flatten", "scrape", "elastic", "twist", "noise",
    ] {
        let mut op = stroke(brush);
        match brush {
            "scrape" => op["plane_offset"] = decimal(-1, 1),
            "elastic" => op["delta"] = json!([0, 0, 1]),
            "twist" => op["strength"] = json!(5),
            "noise" => op["seed"] = json!(897),
            _ => (),
        }
        op["pressure"] = json!([decimal(5, 1)]);
        let doc = project(sphere(), json!([op]));
        let report = inspect(brush, &doc, true);
        let part = &report["parts"][0];
        let change = &part["edit_metrics"][0];
        assert_eq!(change["topology_changed"], false);
        assert!(change["max_stroke_displacement_m"].scaled(1) > 0, "{brush}");
        assert_eq!(change["uv"], "preserved");
        assert_eq!(part["material"], "ocher");
        match brush {
            "deflate" | "scrape" => assert!(part["aabb"]["max"][2].scaled(1) < 1),
            "flatten" => assert!(change["volume_delta_m3"].scaled(1) > 0),
            "elastic" => {
                let high = part["aabb"]["max"][2].scaled(1_000_000);
                assert!(high > 1_009_999 && high < 1_010_001);
            }
            "noise" => {
                assert_eq!(report, inspect(brush, &doc, true));
                let mut other = doc;
                other["ops"][0]["seed"] = json!(898);
                assert_ne!(
                    change["volume_delta_m3"],
                    inspect(brush, &other, true)["parts"][0]["edit_metrics"][0]["volume_delta_m3"]
                );
            }
            _ => (),
        }
    }
}

#[test]
fn radial_and_mirror_copies_transform_directions_without_stacking() {
    let mut op = stroke("draw");
    op["symmetry"] = json!(["x", "z"]);
    op["radial"] = json!({"axis":[0,1,0],"count":4});
    op["radius"] = decimal(1, 1);
    op["pressure"] = decimal(5, 1);
    op["texture"] = json!([[1, 0], [0, 1]]);
    op["falloff"] = json!([1, 1, 0]);
    let report = inspect("replicas", &project(sphere(), json!([op])), true);
    let part = &report["parts"][0];
    let metrics = &part["edit_metrics"][0];
    assert_eq!(metrics["copies"], 16);
    assert_eq!(metrics["moved_vertices"], 4);
    for axis in [0, 2] {
        let max = part["aabb"]["max"][axis].scaled(1_000_000);
        let min = part["aabb"]["min"][axis].scaled(1_000_000);
        assert!(max > 1_004_999 && max < 1_005_001);
        assert!(min < -1_004_999 && min > -1_005_001);
    }
    assert_eq!(part["aabb"]["max"][1], 1);
}

#[test]
fn cuts_preserve_closed_surface_volume_and_uv_seams() {
    let cube = json!({"type":"box","size":[2,2,2]});
    for (mut op, triangles) in [
        (
            json!({"operator":"split_edges","edges":[[0,1]],"factor":decimal(3,1)}),
            14,
        ),
        (
            json!({"operator":"subdivide","select":{"faces":[0]},"levels":1}),
            18,
        ),
        (
            json!({"operator":"quadrangulate","select":{"faces":[0]}}),
            20,
        ),
    ] {
        op["type"] = json!("topo_edit");
        op["part_id"] = json!("study-31");
        let result = inspect("local-cuts", &project(cube.clone(), json!([op])), true);
        let part = &result["parts"][0];
        assert_eq!(part["triangles"], triangles);
        assert_eq!(part["euler_characteristic"], 2);
        let volume = part["signed_volume"].scaled(1_000_000_000);
        assert!(volume > 7_999_999_999 && volume < 8_000_000_001);
        let trace = &part["edit_metrics"][0];
        assert_eq!(trace["seam_length_m"][0], trace["seam_length_m"][1]);
        assert_eq!(trace["uv"], "interpolated");
        assert!(trace["surface_vertex_sample_max_m"].scaled(1_000_000_000) < 1);
    }
}

#[test]
fn adaptive_refinement_and_budgeted_simplification() {
    let mut op = stroke("draw");
    op["levels"] = json!(2);
    op["edge_length"] = decimal(2, 1);
    op["curvature"] = decimal(6, 1);
    op["path"] = json!([[0, 0, 1], [decimal(2, 1), 0, 1]]);
    op["pressure"] = json!([0, 1]);
    op["select"] = json!({"cone":[[0,0,1],40]});
    let result = inspect("adaptive", &project(sphere(), json!([op])), true);
    let trace = &result["parts"][0]["edit_metrics"][0];
    let initial = trace["triangles"][0].as_u64().unwrap();
    let final_count = trace["triangles"][1].as_u64().unwrap();
    assert!(final_count > initial && final_count < initial * 16);
    assert_eq!(result["parts"][0]["euler_characteristic"], 2);
    assert_eq!(result["parts"][0]["aabb"]["min"][2], -1);
    let mut spec = project(
        sphere(),
        json!([{"type":"topo_edit","operator":"decimate","part_id":"study-31","select":{"connected":0},"count":1,"max_error":1}]),
    );
    let simpler = inspect("adaptive", &spec, true);
    assert_eq!(simpler["parts"][0]["triangles"], initial - 2);
    assert_eq!(simpler["parts"][0]["euler_characteristic"], 2);
    spec["ops"][0]["max_error"] = decimal(1, 5);
    assert_eq!(
        inspect("adaptive", &spec, false)["error"]["code"],
        "budget_exceeded"
    );
}

#[test]
fn smooth_relax_and_projected_remeshing_preserve_boundaries() {
    for name in ["smooth", "relax", "remesh"] {
        let mut op = json!({"type":"topo_edit","part_id":"study-31","operator":name,"select":{"connected":0}});
        if name == "remesh" {
            op["levels"] = json!(1);
            op["edge_length"] = decimal(4, 1);
        } else {
            op["factor"] = decimal(1, 1);
            op["iterations"] = json!(1);
        }
        let report = inspect(name, &project(sphere(), json!([op])), true);
        let part = &report["parts"][0];
        let trace = &part["edit_metrics"][0];
        assert_eq!(part["euler_characteristic"], 2);
        let seam = &trace["seam_length_m"];
        let difference = seam[0].scaled(1_000_000) - seam[1].scaled(1_000_000);
        assert!(difference > -1 && difference < 1);
        if name == "remesh" {
            assert_eq!(trace["topology_changed"], true);
        } else {
            assert_eq!(trace["topology_changed"], false);
            assert!(trace["moved_vertices"].as_u64().unwrap() > 0);
        }
        if name == "smooth" {
            assert!(trace["volume_delta_m3"].scaled(1) < 0);
        }
    }
}

#[test]
fn masks_survive_native_save_and_failed_mcp_edits_roll_back() {
    let d = dir("transaction");
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&d)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    {
        let mut request = |method: &str, params: Value| {
            writeln!(
                stdin,
                "{}",
                json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
            )
            .unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            let mut response: Value = serde_json::from_str(&line).unwrap();
            response["result"].take()
        };
        request("initialize", json!({}));
        let mut call = |name: &str, args: Value, ok: bool| {
            let mut result = request("tools/call", json!({"name":name,"arguments":args}));
            assert_eq!(result["isError"], !ok, "{name}: {result}");
            result["structuredContent"].take()
        };
        let original = call(
            "new",
            json!({"path":"source.json","project":project(sphere(),json!([]))}),
            true,
        );
        let args = json!({"part_id":"study-31","brush":"mask","path":[[0,0,1]],"radius":decimal(2,1),"strength":1,"falloff":"constant"});
        let painted = call("sculpt_stroke", args.clone(), true);
        assert_eq!(painted["parts"][0]["edit_metrics"][0]["masked_vertices"], 1);
        assert_eq!(painted["total"], original["total"]);
        let mut drag = args;
        drag["brush"] = json!("draw");
        drag["strength"] = decimal(1, 2);
        let blocked = call("sculpt_stroke", drag.clone(), false);
        assert_eq!(blocked["error"]["code"], "invalid_edit");
        assert_eq!(call("inspect", json!({}), true)["parts"], painted["parts"]);
        drag["radius"] = decimal(7, 1);
        let done = call("sculpt_stroke", drag.clone(), true);
        assert_eq!(done["parts"][0]["aabb"]["max"][2], 1);
        assert!(done["parts"][0]["edit_metrics"][1]["volume_delta_m3"].scaled(1) > 0);
        for (key, value) in [
            ("pressure", json!([0, 1])),
            ("symmetry", json!(["y", "y"])),
            ("texture", json!([[1, 1], [1]])),
            ("falloff", json!([0, 2])),
            ("direction", json!([0, 0, 0])),
        ] {
            let mut invalid = drag.clone();
            invalid[key] = value;
            assert_eq!(
                call("sculpt_stroke", invalid, false)["error"]["code"],
                "invalid_edit"
            );
        }
        call("save", json!({"path":"stroke.json"}), true);
        assert_eq!(call("undo", json!({}), true)["parts"], painted["parts"]);
        assert_eq!(
            call("load", json!({"path":"stroke.json"}), true)["parts"],
            done["parts"]
        );
    }
    drop(stdin);
    assert!(child.wait().unwrap().success());
}
