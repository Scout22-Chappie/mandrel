//! Public Studio operations only. A two-sided view of two distinct OBJ nodes,
//! one sharing the projected footprint of a triangle of the other.
mod alignment_support;
use alignment_support::{example, fixture, run};
use serde_json::{Value, json};
use std::{fs, path::PathBuf};

fn asset(label: &str) -> PathBuf {
    let dir = fixture(label);
    fs::write(
        dir.join("tints.mtl"),
        "newmtl red\nKd 1 0 0\nnewmtl blue\nKd 0 0 1\n",
    )
    .unwrap();
    fs::write(dir.join("sheets.obj"),"mtllib tints.mtl\no upper\nusemtl red\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3\nf 1 3 4\no lower\nusemtl blue\nv 0 0 -1\nv 1 0 -1\nv 1 1 -1\nf 5 6 7\n").unwrap();
    dir
}
fn open() -> Value {
    json!({"op":"open","path":"sheets.obj"})
}
fn key(i: usize) -> Value {
    json!({"node":i,"primitive":0})
}
fn query(domain: &str, expr: Value) -> Value {
    json!({"op":"selector_query","key":key(0),"domain":domain,"expr":expr})
}
fn translate() -> Value {
    json!({"op":"move","motion":{"kind":"translate","delta_mm":[0,0,125]}})
}

#[test]
fn domain_sets_keep_shared_edges_and_filter_world_geometry() {
    let dir = asset("selector-sets");
    let seed = json!({"kind":"vertices","ids":[1]});
    let grow = json!({"kind":"expand","input":seed,"steps":1});
    let job = [
        open(),
        json!({"op":"selector_query","expr":{"kind":"object","material_name":"blue","base_color":[0,0,1,1],"ancestor":1}}),
        query(
            "edge",
            json!({"kind":"difference","base":{"kind":"all"},"subtract":{"kind":"boundary"}}),
        ),
        query(
            "face",
            json!({"kind":"difference","base":{"kind":"normal","direction":[0,0,1],"min_dot":1},"subtract":{"kind":"faces","ids":[0]}}),
        ),
        query("vertex", json!({"kind":"shrink","input":grow,"steps":1})),
        query("vertex", json!({"kind":"adjacent","input":seed})),
        query(
            "vertex",
            json!({"kind":"connected","input":seed,"within":{"kind":"invert","input":{"kind":"vertices","ids":[3]}}}),
        ),
        query(
            "edge",
            json!({"kind":"intersect","items":[{"kind":"length","range_mm":[1400,1500]},{"kind":"curvature","range":[0,0]}]}),
        ),
        query(
            "face",
            json!({"kind":"filter","input":{"kind":"area","range_mm2":[500000,500000]},"by":{"kind":"bounds","min_mm":[0,0,0],"max_mm":[500,1000,0]}}),
        ),
        query(
            "vertex",
            json!({"kind":"near_object","key":key(1),"range_mm":[999,1001]}),
        ),
        query("edge", json!({"kind":"loop","vertices":[0,1,2,3]})),
    ];
    let r = run(&dir, &job, true);
    assert_eq!(
        r[1]["matches"],
        json!([{"key":key(1),"name":"lower","count":3}])
    );
    assert_eq!(r[2]["elements"], json!([[0, 2]]));
    assert_eq!(r[3]["elements"], json!([1]));
    assert_eq!(r[4]["elements"], json!([1]));
    assert_eq!(r[5]["elements"], json!([0, 2]));
    assert_eq!(r[6]["elements"], json!([0, 1, 2]));
    assert_eq!(r[7]["elements"], json!([[0, 2]]));
    assert_eq!(r[8]["elements"], json!([1]));
    assert_eq!(r[9]["elements"], json!([0, 1, 2]));
    assert_eq!(r[10]["elements"], json!([[0, 1], [0, 3], [1, 2], [2, 3]]));
}

#[test]
fn applying_a_saved_expression_changes_only_unlocked_vertices_and_replays() {
    let dir = asset("selector-replay");
    let job = [
        open(),
        json!({"op":"selector_query","expr":{"kind":"object","name":"upper"}}),
        json!({"op":"selector_apply","key":{"$step":1,"pointer":"/matches/0/key"},"save_as":"left","fixed":[0],"limit":1,
            "expr":{"kind":"bounds","min_mm":[0,0,0],"max_mm":[0,1000,10]}}),
        translate(),
        json!({"op":"selector_query","selection_ref":"left"}),
        json!({"op":"query","key":key(0),"vertices":[0,1,2,3]}),
        json!({"op":"undo"}),
        json!({"op":"selector_query","selection_ref":"left"}),
        json!({"op":"redo"}),
        json!({"op":"session_save","path":"state.json"}),
    ];
    let r = run(&dir, &job, true);
    assert_eq!(r[2]["editable"], json!([3]));
    assert_eq!(r[2]["next_offset"], 1);
    assert_eq!(r[4]["elements"], json!([0]));
    for i in 0..4 {
        assert_eq!(
            r[5]["vertices"][i]["world_mm"][2],
            if i == 3 { 125 } else { 0 }
        );
    }
    assert_eq!(r[7]["elements"], json!([0, 3]));
    let r = run(
        &dir,
        &[
            json!({"op":"session_load","path":"state.json"}),
            json!({"op":"selector_apply","selection_ref":"left"}),
            query(
                "vertex",
                json!({"kind":"union","items":[{"kind":"saved","selection_ref":"left"},{"kind":"vertices","ids":[2]}]}),
            ),
        ],
        true,
    );
    assert_eq!(r[1]["selected"], json!([0]));
    assert_eq!(r[1]["editable"], json!([]));
    assert_eq!(r[2]["elements"], json!([0, 2]));
}

#[test]
fn split_recomputes_semantics_but_invalidates_literal_source_ids() {
    let dir = asset("selector-topology");
    let mut job = vec![
        open(),
        json!({"op":"selector_apply","key":key(0),"expr":{"kind":"faces","ids":[0]},"save_as":"literal"}),
        json!({"op":"selector_apply","key":key(0),"expr":{"kind":"boundary"},"save_as":"rim"}),
        query("edge", json!({"kind":"edges","pairs":[[1,0]]})),
        json!({"op":"mesh_edit","action":{"kind":"split_edge","edge":{"$step":3,"pointer":"/elements/0"},"t":serde_json::from_str::<Value>("0.5").unwrap()}}),
        json!({"op":"selector_query","selection_ref":"rim"}),
    ];
    let r = run(&dir, &job, true);
    assert_eq!(r[5]["elements"], json!([0, 1, 2, 3, 4]));
    job.push(json!({"op":"selector_apply","selection_ref":"literal"}));
    job.push(json!({"op":"save","path":"failed.mgb"}));
    let e = run(&dir, &job, false);
    assert_eq!(e["code"], "unresolved");
    assert!(!dir.join("failed.mgb").exists());
}

fn frame() -> Value {
    json!({"op":"selector_frame","size":[1024,1024],"camera":{"calibrated":true,"target_mm":[0,0,0],"principal_px":[10,1010],"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"lens":{"kind":"ortho","px_per_mm":1}}})
}
fn screen(node: usize, domain: &str, shape: Value, visibility: &str) -> Value {
    json!({"op":"selector_query","key":key(node),"domain":domain,"expr":{"kind":"screen","frame":{"$step":1,"pointer":"/frame"},"visibility":visibility,"shape":shape}})
}
#[test]
fn screen_pixels_hit_face_interiors_and_respect_other_nodes() {
    let dir = asset("selector-screen");
    let pixel = json!({"kind":"pixel","px":[760,760]});
    let job = [
        open(),
        frame(),
        screen(0, "face", pixel.clone(), "visible"),
        screen(1, "face", pixel.clone(), "visible"),
        screen(1, "face", pixel, "occluded"),
        screen(
            0,
            "face",
            json!({"kind":"mask","pixels":[[760,760],[250,250]]}),
            "visible",
        ),
        screen(
            0,
            "vertex",
            json!({"kind":"rectangle","corners_px":[[0,0],[20,1024]]}),
            "through",
        ),
        screen(
            0,
            "vertex",
            json!({"kind":"polygon","points_px":[[0,0],[50,0],[0,50]]}),
            "visible",
        ),
        screen(
            0,
            "edge",
            json!({"kind":"stroke","points_px":[[8,200],[8,800]],"radius_px":3}),
            "visible",
        ),
    ];
    let r = run(&dir, &job, true);
    assert_eq!(r[2]["elements"], json!([0]));
    assert_eq!(r[3]["elements"], json!([]));
    assert_eq!(r[4]["elements"], json!([0]));
    assert_eq!(r[5]["elements"], json!([0, 1]));
    assert_eq!(r[6]["elements"], json!([0, 3]));
    assert_eq!(r[7]["elements"], json!([3]));
    assert_eq!(r[8]["elements"], json!([[0, 3]]));
}

#[test]
fn frames_reject_edits_dimension_changes_and_camera_relocks() {
    let dir = asset("selector-stale");
    let shape = json!({"kind":"viewport"});
    let q = screen(0, "face", shape, "through");
    let mut apply = q.clone();
    apply["op"] = json!("selector_apply");
    apply["save_as"] = json!("view");
    let err = run(
        &dir,
        &[
            open(),
            frame(),
            apply,
            translate(),
            json!({"op":"selector_query","selection_ref":"view"}),
        ],
        false,
    );
    assert_eq!(err["code"], "stale_selector_frame");
    let mut q = q;
    let mut token = run(&dir, &[open(), frame()], true)[1]["frame"].take();
    token["size"][0] = json!(1023);
    q["expr"]["frame"] = token;
    assert_eq!(
        run(&dir, &[open(), q.clone()], false)["code"],
        "stale_selector_frame"
    );
    let mut view = example();
    view.truncate(5);
    view.push(json!({"op":"selector_frame"}));
    let mut relock = view[1].clone();
    relock["camera"]["yaw_deg"] = json!(15);
    view.push(relock);
    q["expr"]["frame"] = json!({"$step":5,"pointer":"/frame"});
    view.push(q);
    assert_eq!(run(&dir, &view, false)["code"], "stale_selector_frame");
}
