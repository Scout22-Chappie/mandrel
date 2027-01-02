mod alignment_support;
use alignment_support::{example, fixture, run};
use serde_json::{Value, json};
use std::fs;

fn scene(copies: usize) -> Vec<Value> {
    let mut job = example();
    job.truncate(5);
    job[4]["encoding"] = json!("mgb");
    for i in 1..=copies {
        job.push(json!({"op":"node_edit","node":0,"action":{"kind":"copy","name":format!("instance{i}"),"delta_mm":[i*300,0,0]}}));
    }
    job
}
fn input(node: usize) -> Value {
    json!({"op":"modify_region","spec":{"mode":"part","key":{"node":node,"primitive":0}}})
}
fn point(node: usize) -> Value {
    json!({"op":"query","key":{"node":node,"primitive":0},"vertices":[0]})
}
fn position(result: &Value) -> &Value {
    &result["vertices"][0]["world_mm"]
}
fn translate(x: i32) -> Value {
    json!({"op":"move","motion":{"kind":"translate","delta_mm":[x,0,0]}})
}
fn add(id: &str, node: usize, x: i32) -> Value {
    json!({"op":"stack_add","id":id,"input":input(node),"command":translate(x)})
}
fn edit(id: &str, x: i32) -> Value {
    json!({"op":"stack_edit","id":id,"command":translate(x)})
}
fn load() -> Value {
    json!({"op":"session_load","path":"graph.json"})
}
fn save() -> Value {
    json!({"op":"session_save","path":"graph.json"})
}

#[test]
fn linked_instances_invalidate_only_descendants_and_replay() {
    let dir = fixture("stack-links");
    let mut job = scene(2);
    let mut linked = add("linked", 2, 0);
    linked["links"] = json!([{"from":"driver","pointer":"/command/motion/delta_mm/0","target":"/motion/delta_mm/0"}]);
    let inspect = json!({"op":"stack_query","id":"linked"});
    job.extend([
        point(2),
        add("driver", 0, 2),
        add("independent", 1, 3),
        linked,
        point(2),
        edit("driver", 7),
        point(2),
        inspect.clone(),
        json!({"op":"stack_edit","id":"driver","enabled":false}),
        point(2),
        inspect.clone(),
        json!({"op":"undo"}),
        point(2),
        save(),
    ]);
    let r = run(&dir, &job, true);
    assert_eq!(r[12]["evaluated"], json!(["driver", "linked"]));
    assert_eq!(r[12]["reused"], json!(["independent"]));
    assert_ne!(position(&r[11]), position(&r[13]));
    assert_eq!(r[14]["nodes"][0]["command"], translate(7));
    assert_eq!(r[15]["blocked"], json!(["linked"]));
    assert_eq!(position(&r[7]), position(&r[16]));
    assert_eq!(r[17]["nodes"][0]["error"]["ids"], json!(["driver"]));
    assert_eq!(r[13], r[19]);
    let replay = run(
        &dir,
        &[
            load(),
            inspect,
            point(2),
            json!({"op":"redo"}),
            point(2),
            json!({"op":"stack_edit","id":"driver","enabled":true}),
            point(2),
        ],
        true,
    );
    assert_eq!(replay[1], r[14]);
    assert_eq!(replay[2], r[13]);
    assert_eq!(replay[4], r[16]);
    assert_eq!(replay[6], r[13]);
    let cycle = run(
        &dir,
        &[
            load(),
            json!({"op":"stack_edit","id":"driver","depends_on":["linked"]}),
        ],
        false,
    );
    assert_eq!(cycle["code"], "dependency_cycle");
    let deleted = run(
        &dir,
        &[load(), json!({"op":"stack_delete","id":"driver"})],
        false,
    );
    assert_eq!(deleted["code"], "unresolved");
    let path = dir.join("graph.json");
    let mut stored: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    stored["stack"]["nodes"][0]["generation"] = json!(0);
    fs::write(path, serde_json::to_vec(&stored).unwrap()).unwrap();
    assert_eq!(run(&dir, &[load()], false)["code"], "invalid_studio");
}

#[test]
fn branch_merge_preserves_both_instances_and_detects_conflicts() {
    let dir = fixture("stack-merge");
    let mut job = scene(1);
    job.extend([
        add("left", 0, 1),
        add("right", 1, 2),
        json!({"op":"branch","name":"base"}),
        edit("left", 5),
        point(0),
        json!({"op":"branch","name":"alternative"}),
        json!({"op":"stack_restore","name":"base"}),
        edit("right", 8),
        point(1),
        json!({"op":"stack_merge","base":"base","name":"alternative"}),
        point(0),
        point(1),
        json!({"op":"stack_compare","name":"base"}),
        save(),
    ]);
    let r = run(&dir, &job, true);
    assert_eq!(position(&r[10]), position(&r[16]));
    assert_eq!(position(&r[14]), position(&r[17]));
    assert_eq!(r[18]["changed"], json!(["left", "right"]));
    assert_eq!(r[18]["geometry"].as_array().unwrap().len(), 2);
    let restore = json!({"op":"checkout","name":"base"});
    let b = run(
        &dir,
        &[
            load(),
            point(0),
            point(1),
            restore.clone(),
            point(0),
            point(1),
        ],
        true,
    );
    assert_eq!(r[16], b[1]);
    assert_eq!(r[17], b[2]);
    assert_ne!(position(&b[1]), position(&b[4]));
    assert_ne!(position(&b[2]), position(&b[5]));
    let error = run(
        &dir,
        &[
            load(),
            restore,
            edit("left", 9),
            json!({"op":"stack_merge","base":"base","name":"alternative"}),
        ],
        false,
    );
    assert_eq!(error["code"], "merge_conflict");
    assert_eq!(error["details"]["ids"], json!(["left"]));
}

#[test]
fn reorder_freeze_and_apply_change_geometry_not_just_history() {
    let dir = fixture("stack-freeze");
    let mut job = scene(0);
    let scale =
        json!({"op":"move","motion":{"kind":"scale","center_mm":[0,0,0],"factors":[2,1,1]}});
    job.extend([
        add("shift", 0, 2),
        json!({"op":"stack_duplicate","id":"shift","new_id":"extra"}),
        point(0),
        json!({"op":"stack_edit","id":"extra","command":scale}),
        point(0),
        json!({"op":"stack_reorder","order":["extra","shift"]}),
        point(0),
        json!({"op":"stack_freeze","id":"shift","frozen":true}),
        edit("extra", 1),
        point(0),
        json!({"op":"stack_freeze","id":"shift","frozen":false}),
        point(0),
        json!({"op":"stack_delete","id":"extra"}),
        point(0),
        json!({"op":"stack_apply"}),
        json!({"op":"stack_query"}),
        point(0),
        json!({"op":"undo"}),
        json!({"op":"stack_query"}),
        translate(2),
        point(0),
        json!({"op":"stack_query"}),
        save(),
    ]);
    let r = run(&dir, &job, true);
    assert_ne!(position(&r[9]), position(&r[11]));
    assert_eq!(r[11], r[14]);
    assert_ne!(position(&r[14]), position(&r[16]));
    assert_ne!(position(&r[16]), position(&r[18]));
    assert_eq!(r[20]["total"], 0);
    assert_eq!(r[18], r[21]);
    assert_eq!(r[23]["nodes"][0]["id"], "shift");
    assert_eq!(r[7], r[25]);
    assert_eq!(r[26]["detached"], true);
    let e = run(&dir, &[load(), edit("shift", 5)], false);
    assert_eq!(e["code"], "stack_detached");
}

#[test]
fn split_replacement_requires_rebinding_even_when_vertex_count_matches() {
    let dir = fixture("stack-provenance");
    let mut job = scene(0);
    let split = |a: usize, b: usize| json!({"op":"mesh_edit","action":{"kind":"split_edge","edge":[a,b],"t":example()[7]["limit_px"]}});
    // An unpaired split of the bound front rim must still be rejected.
    let mut unpaired = job.clone();
    unpaired.push(json!({"op":"stack_add","id":"edge","input":input(0),"command":split(0,1)}));
    assert!(
        run(&dir, &unpaired, false)["message"]
            .as_str()
            .unwrap()
            .contains("back correspondence mismatch")
    );
    // Split different side edges so both front/back correspondence chains remain intact.
    let mut pin = add("tip", 0, 1);
    pin["input"] =
        json!({"op":"region","key":{"node":0,"primitive":0},"vertices":[8],"lock_boundary":false});
    job.extend([
        json!({"op":"stack_add","id":"edge","input":input(0),"command":split(0,4)}),
        pin,
        save(),
    ]);
    run(&dir, &job, true);
    let replacement = json!({"op":"stack_edit","id":"edge","command":split(1,5)});
    let e = run(&dir, &[load(), replacement.clone()], false);
    assert_eq!(e["code"], "unresolved");
    assert_eq!(e["details"]["id"], "tip");
    assert_eq!(e["details"]["candidates"][0], input(0)["spec"]["key"]);
    let q = json!({"op":"query","key":{"node":0,"primitive":0},"vertices":[8]});
    let r = run(
        &dir,
        &[
            load(),
            q.clone(),
            json!({"op":"stack_edit","id":"tip","enabled":false}),
            replacement,
            q.clone(),
            json!({"op":"stack_edit","id":"tip","enabled":true,"rebind":true}),
            q,
        ],
        true,
    );
    assert_ne!(position(&r[1]), position(&r[6]));
    assert_ne!(position(&r[4]), position(&r[6]));
}

#[test]
fn native_parameters_flow_to_another_object_and_survive_reload() {
    let dir = fixture("stack-native");
    let part =
        |id: &str| json!({"part_id":id,"material":"base","shape":{"type":"box","size":[1,2,3]}});
    let project = json!({"materials":[{"id":"base","color":[89,105,135]}],"parts":[part("first"),part("second")]});
    fs::write(
        dir.join("native.json"),
        serde_json::to_vec(&project).unwrap(),
    )
    .unwrap();
    let set = |i: usize, v: usize| json!({"op":"native_edit","changes":[{"pointer":format!("/parts/{i}/shape/size/0"),"value":v}]});
    let width = json!({"op":"native_query","pointer":"/parts/1/shape/size/0"});
    let r = run(
        &dir,
        &[
            json!({"op":"native_open","path":"native.json"}),
            json!({"op":"stack_add","id":"a","command":set(0,4)}),
            json!({"op":"stack_add","id":"b","command":set(1,2),"links":[{"from":"a","pointer":"/result/changes/0/after","target":"/changes/0/value"}]}),
            width.clone(),
            json!({"op":"stack_edit","id":"a","command":set(0,5)}),
            width.clone(),
            save(),
        ],
        true,
    );
    assert_eq!(r[3]["value"], 4);
    assert_eq!(r[5]["value"], 5);
    let b = run(
        &dir,
        &[load(), width.clone(), json!({"op":"undo"}), width],
        true,
    );
    assert_eq!(b[1], r[5]);
    assert_eq!(b[3], r[3]);
}

#[test]
fn semantic_input_and_compact_revision_delta_follow_the_active_branch() {
    let dir = fixture("stack-selector");
    let mut job = scene(1);
    let mut operation = add("offset", 0, 3);
    operation["input"] = json!({"op":"selector_apply","key":{"node":0,"primitive":0},"domain":"vertex","expr":{"kind":"all"}});
    let compare = json!({"op":"compare_revision","name":"initial"});
    job.extend([
        json!({"op":"checkpoint","name":"initial"}),
        operation,
        compare.clone(),
        json!({"op":"stack_edit","id":"offset","input":input(1)}),
        compare.clone(),
        json!({"op":"undo"}),
        compare.clone(),
        json!({"op":"undo"}),
        compare,
    ]);
    let r = run(&dir, &job, true);
    assert_eq!(r[8]["delta"][0]["key"], input(0)["spec"]["key"]);
    assert_eq!(r[8]["delta"][0]["vertices"], 8);
    assert_eq!(r[8]["delta"][0]["faces"], 0);
    assert_eq!(r[8]["delta"][0]["attributes_changed"], false);
    assert_eq!(r[10]["delta"].as_array().unwrap().len(), 1);
    assert_eq!(r[10]["delta"][0]["key"], input(1)["spec"]["key"]);
    assert_eq!(r[12]["delta"], r[8]["delta"]);
    assert_eq!(r[14]["delta"], json!([]));
}

#[test]
fn compact_revision_delta_detects_native_material_changes_without_position_changes() {
    let dir = fixture("stack-material");
    let project = json!({"materials":[{"id":"paint","color":[89,105,135]}],"parts":[{"part_id":"part","material":"paint","shape":{"type":"box","size":[1,2,3]}}]});
    fs::write(
        dir.join("native.json"),
        serde_json::to_vec(&project).unwrap(),
    )
    .unwrap();
    let r = run(
        &dir,
        &[
            json!({"op":"native_open","path":"native.json"}),
            json!({"op":"checkpoint","name":"original"}),
            json!({"op":"native_edit","changes":[{"pointer":"/materials/0/color/1","value":77}]}),
            json!({"op":"compare_revision","name":"original"}),
        ],
        true,
    );
    assert_eq!(r[3]["delta"][0]["material_changed"], true);
    assert_eq!(r[3]["delta"][0]["vertices"], 0);
    assert_eq!(r[3]["delta"][0]["faces"], 0);
}
