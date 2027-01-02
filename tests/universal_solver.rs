//! Consumer tests: CLI and stdio MCP only. Verify the evaluated assembly on
//! disk, not merely the solver's proposed parameter vector.
#[path = "exact/compare.rs"]
mod compare;
mod exact;
use compare::Measure;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const CLI: &str = env!("CARGO_BIN_EXE_mandrel");
fn fixture(name: &str, params: Value, parts: Value) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "mandrel-solver-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let project =
        json!({"params":params,"materials":[{"id":"m","color":[116,138,193]}],"parts":parts});
    fs::write(dir.join("input.json"), project.to_string()).unwrap();
    dir
}
fn run(dir: &Path, commands: Value, ok: bool) -> Value {
    fs::write(dir.join("commands.json"), commands.to_string()).unwrap();
    let out = Command::new(CLI)
        .current_dir(dir)
        .args(["studio", "commands.json"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}\n{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    let mut result: Value =
        serde_json::from_slice(if ok { &out.stdout } else { &out.stderr }).unwrap();
    result[if ok { "results" } else { "error" }].take()
}
fn open() -> Value {
    json!({"op":"native_open","path":"input.json"})
}
fn save() -> Value {
    json!({"op":"native_save","path":"out.json"})
}
fn solved(dir: &Path, command: Value) -> Value {
    let r = run(dir, json!([open(), command, save()]), true);
    assert_eq!(r[1]["converged"], true);
    let mut reload = run(dir, json!([{"op":"native_open","path":"out.json"}]), true);
    assert_eq!(r[2]["scene"]["parts"], reload[0]["scene"]["parts"]);
    reload[0]["scene"].take()
}
fn origin<'a>(scene: &'a Value, id: &str, anchor: &str) -> &'a Value {
    &scene["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["part_id"] == id)
        .unwrap()["anchors"][anchor]["origin"]
}
fn near(v: &Value, n: i128, places: usize) {
    let error = v.scaled(1_000_000) - decimal(n, places).scaled(1_000_000);
    assert!(error > -1 && error < 1, "{v} != {}", decimal(n, places));
}
fn box_part(id: &str, size: Value, at: Value) -> Value {
    json!({"part_id":id,"material":"m","translate":at,"shape":{"type":"box","size":size}})
}
fn simple(name: &str) -> PathBuf {
    fixture(
        name,
        json!({}),
        json!([box_part("unit", json!([1, 2, 3]), json!([0, 0, 0]))]),
    )
}

#[test]
fn desk_width_moves_four_legs_and_named_graph_replays() {
    let mut parts = vec![box_part("top", json!(["=w", 1, 6]), json!([0, 0, 0]))];
    for (id, x, z) in [
        ("fl", "=0-x", 2),
        ("fr", "=x", 2),
        ("bl", "=0-x", -2),
        ("br", "=x", -2),
    ] {
        parts.push(box_part(id, json!([1, 5, 1]), json!([x, -3, z])));
    }
    let dir = fixture(
        "desk",
        json!({"w":{"default":10,"min":6,"max":20},"x":4}),
        json!(parts),
    );
    let solve = json!({"op":"solve_constraints","name":"layout","variables":{
        "w":{"pointer":"/params/w/default","locked":true},"x":{"pointer":"/params/x"}},
        "constraints":[{"id":"edge","kind":"linear","values":[2,1,"w",-2,"x"]}],"set":{"w":14},"local":true});
    let query = json!({"op":"native_query","pointer":"/params/x"});
    let r = run(
        &dir,
        json!([open(),{"op":"preview","command":solve},query,solve,{"op":"undo"},query,{"op":"redo"},query,{"op":"session_save","path":"history.json"}]),
        true,
    );
    assert_eq!(r[1]["preview"]["values"]["x"], 6);
    assert_eq!(r[2]["value"], 4);
    assert_eq!(r[5]["value"], 4);
    assert_eq!(r[7]["value"], 6);
    let replay = run(
        &dir,
        json!([{"op":"session_load","path":"history.json"},{"op":"solve_constraints","name":"layout","set":{"w":16}},save()]),
        true,
    );
    let scene = &replay[2]["scene"];
    assert_eq!(origin(scene, "top", "+x")[0], 8);
    for (id, x) in [("fl", -7), ("fr", 7), ("bl", -7), ("br", 7)] {
        assert_eq!(origin(scene, id, "center")[0], x);
        assert_eq!(
            origin(scene, id, "top")[1],
            origin(scene, "top", "bottom")[1]
        );
    }
}

#[test]
fn bracket_two_bores_keep_edge_margins() {
    let cut = |id: &str, x| json!({"id":id,"datum":"top","at":[x,0],"tool":{"type":"through_hole","radius":1},"segments":24,"min_wall":decimal(5,1)});
    let mut part = box_part("plate", json!([12, 4, 8]), json!([0, 0, 0]));
    part["cuts"] = json!([cut("west", -4), cut("east", 4)]);
    let dir = fixture("bracket", json!({}), json!([part]));
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{
        "w":{"pointer":"/parts/0/shape/size/0"},"l":{"pointer":"/parts/0/cuts/0/at/0"},"r":{"pointer":"/parts/0/cuts/1/at/0"}},
        "set":{"w":18},"constraints":[{"id":"a","kind":"linear","values":[4,1,"w",2,"l"]},{"id":"b","kind":"linear","values":[4,1,"w",-2,"r"]}]}),
    );
    assert_eq!(origin(&scene, "plate", "-x")[0], -9);
    assert_eq!(origin(&scene, "plate", "+x")[0], 9);
    assert_eq!(origin(&scene, "plate", "west.entry")[0], -7);
    assert_eq!(origin(&scene, "plate", "east.exit")[0], 7);
    assert_eq!(scene["total"]["euler_characteristic"], -2);
}

#[test]
fn moving_pipe_port_recomputes_stock_length_and_bend() {
    let dir = fixture(
        "route",
        json!({}),
        json!([
            box_part("supply",json!([1,1,1]),json!([0,0,0])),
            box_part("return",json!([1,1,1]),json!([2,7,0])),
            {"part_id":"span","material":"m","shape":{"type":"sweep","section":{"type":"circle","radius":decimal(4,2),"segments":12},
            "route":{"type":"hermite","from":"@supply:top","to":"@return:bottom","segments":24,"length":decimal(65,1),"min_radius":decimal(2,1)}}}
        ]),
    );
    let solve = json!({"op":"solve_constraints","variables":{"x":{"pointer":"/parts/1/translate/0"}},"set":{"x":decimal(22,1)},"constraints":[
        {"id":"stock","kind":"path_length","parts":["span"],"values":[decimal(65,1)]},
        {"id":"bend","kind":"minimum_bend_radius","parts":["span"],"values":[decimal(2,1)]},
        {"id":"connection","kind":"port","points":["@span:end","@return:bottom"]}]});
    let r = run(&dir, json!([open(), solve, save()]), true);
    let before = &r[0]["scene"]["parts"][2]["route"];
    let scene = &r[2]["scene"];
    let route = &scene["parts"][2]["route"];
    assert_ne!(before["tangent_lengths"], route["tangent_lengths"]);
    near(&route["length"], 65, 1);
    assert!(route["minimum_bend_radius"].scaled(10) >= 2);
    assert_eq!(
        origin(scene, "span", "end"),
        origin(scene, "return", "bottom")
    );
    near(&origin(scene, "span", "end")[0], 22, 1);
}

#[test]
fn room_width_and_depth_relayout_walls_door_and_windows() {
    let dir = fixture(
        "room",
        json!({"w":16,"d":10,"hx":8,"hz":5,"bay":4}),
        json!([
            box_part("north", json!(["=w", 6, 1]), json!([0, 3, "=hz"])),
            box_part("south", json!(["=w", 6, 1]), json!([0, 3, "=0-hz"])),
            box_part("east", json!([1, 6, "=d"]), json!(["=hx", 3, 0])),
            box_part("west", json!([1, 6, "=d"]), json!(["=0-hx", 3, 0])),
            box_part("door", json!([2, 4, 1]), json!(["=bay", 2, "=0-hz"])),
            box_part("light", json!([3, 2, 1]), json!(["=0-bay", 4, "=hz"])),
            box_part("view", json!([3, 2, 1]), json!(["=bay", 4, "=hz"]))
        ]),
    );
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{"w":{"pointer":"/params/w"},"d":{"pointer":"/params/d"},
        "hx":{"pointer":"/params/hx"},"hz":{"pointer":"/params/hz"},"bay":{"pointer":"/params/bay"}},
        "set":{"w":24,"d":14},"constraints":[{"id":"width","kind":"ratio","values":["w","hx",2]},
        {"id":"depth","kind":"ratio","values":["d","hz",2]},{"id":"spacing","kind":"ratio","values":["w","bay",4]}]}),
    );
    for (id, p) in [
        ("east", [12, 3, 0]),
        ("west", [-12, 3, 0]),
        ("north", [0, 3, 7]),
        ("south", [0, 3, -7]),
        ("door", [6, 2, -7]),
        ("light", [-6, 4, 7]),
        ("view", [6, 4, 7]),
    ] {
        assert_eq!(origin(&scene, id, "center"), &json!(p));
    }
    assert_eq!(origin(&scene, "east", "+z")[2], 7);
    assert_eq!(origin(&scene, "north", "-x")[0], -12);
}

#[test]
fn hinge_solves_twist_at_an_offset_pivot_and_keeps_ports_mated() {
    let dir = fixture(
        "hinge",
        json!({"dial":0}),
        json!([
            {"part_id":"pin","material":"m","shape":{"type":"cylinder","height":2,"radius":1,"segments":16}},
            {"part_id":"leaf","parent":"pin","material":"m","shape":{"type":"box","size":[4,1,1]},
            "anchors":{"pivot":{"origin":[-2,decimal(-5,1),0],"normal":[0,-1,0],"tangent":[1,0,0]}},
            "attach":{"parent_anchor":"top","self_anchor":"pivot","twist_deg":0}}
        ]),
    );
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{"dial":{"pointer":"/params/dial"},"twist":{"pointer":"/parts/1/attach/twist_deg","range":[-120,120]}},
        "set":{"dial":90},"constraints":[{"id":"joint","kind":"hinge","points":["@pin:top","@leaf:pivot"],"values":["dial"]},
        {"id":"stop","kind":"range","values":["twist",-100,100]}]}),
    );
    let pin = origin(&scene, "pin", "top");
    let leaf = origin(&scene, "leaf", "pivot");
    for i in 0..3 {
        near(&leaf[i], pin[i].as_i64().unwrap().into(), 0);
    }
    near(&scene["parts"][1]["attach"]["twist_deg"], 90, 0);
    near(&origin(&scene, "leaf", "center")[0], 0, 0);
    near(&origin(&scene, "leaf", "center")[2], -2, 0);
}

#[test]
fn soft_weight_priority_and_independent_local_degrees_of_freedom() {
    let dir = simple("soft");
    let x = json!({"pointer":"/parts/0/translate/0"});
    let y = json!({"pointer":"/parts/0/translate/1"});
    let r = run(
        &dir,
        json!([open(),{"op":"solve_constraints","variables":{"x":x,"y":y},"constraints":[
        {"id":"small","kind":"fixed_size","values":["x",2],"hard":false,"priority":5},
        {"id":"large","kind":"fixed_size","values":["x",6],"weight":3,"hard":false,"priority":5},
        {"id":"lower","kind":"fixed_size","values":["x",11],"weight":100,"hard":false,"priority":2},
        {"id":"lock","kind":"fixed_size","values":["y",3]}]},
        {"op":"solve_constraints","variables":{"x":x,"y":y},"constraints":[
        {"id":"left","kind":"fixed_size","values":["x",7]},{"id":"right","kind":"fixed_size","values":["x",7]}]},
        {"op":"solve_constraints","variables":{"x":x,"y":y,"z":{"pointer":"/parts/0/translate/2"}},"local":true,"set":{"y":6},
        "constraints":[{"id":"move","kind":"linkage","values":["z","y",2,1]},{"id":"ignored","kind":"fixed_size","values":["x",1],"hard":false}]},save()]),
        true,
    );
    assert_eq!(r[1]["status"], "underconstrained");
    assert_eq!(r[1]["dof"], 1);
    assert_eq!(r[1]["soft_met"], false);
    near(&r[1]["values"]["x"], 5, 0);
    assert_eq!(r[2]["overconstrained"], true);
    assert_eq!(r[3]["free"], json!(["z"]));
    let p = origin(&r[4]["scene"], "unit", "center");
    near(&p[0], 7, 0);
    near(&p[1], 6, 0);
    near(&p[2], 13, 0);
}

#[test]
fn nonlinear_distance_is_measured_on_the_solved_assembly() {
    let dir = simple("distance");
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{"x":{"pointer":"/parts/0/translate/0","range":[0,12],"probe":decimal(1,4)}},
        "constraints":[{"id":"length","kind":"fixed_distance","points":["@unit:center",[-2,3,0]],"values":[5]}]}),
    );
    near(&origin(&scene, "unit", "center")[0], 2, 0);
}

#[test]
fn unsatisfied_constraints_never_save_and_report_the_stopping_reason() {
    let dir = simple("failures");
    for (status, rules, budget) in [
        (
            "conflict",
            json!([{"id":"a","kind":"fixed_size","values":["x",5]},{"id":"b","kind":"fixed_size","values":["x",4]}]),
            json!({}),
        ),
        (
            "unverified",
            json!([{"id":"zero","kind":"parallel","points":[["x",0,0],[0,0,0],[0,0,0],[1,0,0]]}]),
            json!({}),
        ),
        (
            "budget_exceeded",
            json!([{"id":"a","kind":"fixed_size","values":["x",3]}]),
            json!({"evaluations":1}),
        ),
        (
            "not_converged",
            json!([{"id":"impossible","kind":"fixed_distance","points":[["x",1,0],[0,0,0]],"values":[0]}]),
            json!({}),
        ),
    ] {
        let error = run(
            &dir,
            json!([open(),{"op":"solve_constraints","variables":{"x":{"pointer":"/parts/0/translate/0"}},"constraints":rules,"budget":budget},save()]),
            false,
        );
        assert_eq!(error["details"]["status"], status, "{error}");
        assert_eq!(error["details"]["converged"], false);
        assert!(!dir.join("out.json").exists());
    }
}

#[test]
fn named_field_binding_rejects_reordered_parts() {
    let a = box_part("a", json!([1, 1, 1]), json!([0, 0, 0]));
    let b = box_part("b", json!([2, 2, 2]), json!([4, 0, 0]));
    let dir = fixture("rebind", json!({}), json!([a, b]));
    let error = run(
        &dir,
        json!([open(),{"op":"solve_constraints","name":"width","variables":{"x":{"pointer":"/parts/0/shape/size/0"}},"constraints":[{"id":"a","kind":"fixed_size","values":["x",3]}]},
        {"op":"native_edit","changes":[{"pointer":"/parts","value":[b,a]}]},{"op":"solve_constraints","name":"width"}]),
        false,
    );
    assert_eq!(error["code"], "binding_invalid", "{error}");
}

#[test]
fn slider_and_ball_joint_move_two_independent_native_parts() {
    let dir = fixture(
        "joints",
        json!({"travel":4}),
        json!([
            box_part("base", json!([2, 2, 2]), json!([0, 0, 0])),
            box_part("carriage", json!([2, 2, 2]), json!([0, 6, 0])),
            box_part("arm", json!([2, 2, 2]), json!([2, 6, 0]))
        ]),
    );
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{
        "stroke":{"pointer":"/params/travel"},"slide":{"pointer":"/parts/1/translate/1"},"pivot":{"pointer":"/parts/2/translate/1"}},
        "set":{"stroke":2},"constraints":[
            {"id":"travel","kind":"slider","points":["@base:top","@carriage:bottom"],"values":["stroke"]},
            {"id":"mate","kind":"ball_joint","points":["@carriage:+x","@arm:-x"]},
            {"id":"gap","kind":"minimum_gap","parts":["base","carriage"],"values":[1]}
        ]}),
    );
    near(&origin(&scene, "carriage", "center")[1], 4, 0);
    near(&origin(&scene, "arm", "center")[1], 4, 0);
    near(&origin(&scene, "arm", "-x")[0], 1, 0);
}

#[test]
fn point_projection_moves_a_part_into_real_surface_contact() {
    let dir = fixture(
        "surface",
        json!({}),
        json!([
            box_part("fixed", json!([2, 2, 2]), json!([0, 0, 0])),
            box_part("moving", json!([1, 1, 1]), json!([5, 0, 0]))
        ]),
    );
    let scene = solved(
        &dir,
        json!({"op":"solve_constraints","variables":{"x":{"pointer":"/parts/1/translate/0"}},
        "constraints":[
            {"id":"seat","kind":"point_on_surface","points":["@moving:-x"],"parts":["fixed"]},
            {"id":"touch","kind":"contact","parts":["moving","fixed"]},
            {"id":"inside","kind":"containment","points":[[0,0,0]],"parts":["fixed"]}
        ]}),
    );
    near(&origin(&scene, "moving", "-x")[0], 1, 0);
    near(&origin(&scene, "moving", "center")[0], 15, 1);
}

#[test]
fn compatible_redundancy_is_distinct_from_a_tolerated_dimension() {
    let dir = simple("rank");
    let variables = json!({"s":{"pointer":"/parts/0/shape/size/0"}});
    let r = run(
        &dir,
        json!([open(),
        {"op":"solve_constraints","variables":variables,"constraints":[
            {"id":"almost","kind":"fixed_size","values":["s",decimal(10001,4)],"tolerance":decimal(1,3)}]},
        {"op":"solve_constraints","variables":variables,"constraints":[
            {"id":"a","kind":"fixed_size","values":["s",4]},
            {"id":"b","kind":"linear","values":[8,2,"s"]}]},save()]),
        true,
    );
    assert_eq!(r[1]["status"], "within_tolerance");
    assert_eq!(r[1]["changes"], json!([]));
    assert_eq!(r[2]["status"], "overconstrained");
    assert_eq!(r[2]["dof"], 0);
    near(&origin(&r[3]["scene"], "unit", "+x")[0], 2, 0);
}
#[test]
fn invalid_native_candidate_rolls_back_the_whole_live_mcp_batch() {
    let dir = simple("rollback");
    let resize = |value| json!({"op":"solve_constraints","variables":{"size":{"pointer":"/parts/0/shape/size/0"}},"constraints":[{"id":"dimension","kind":"fixed_size","values":["size",value]}]});
    let mut child = Command::new(CLI)
        .current_dir(&dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    for (id, batch) in [
        json!([open(), resize(4)]),
        json!([resize(7), resize(-3)]),
        json!([save()]),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(input,"{}",json!({"id":id,"jsonrpc":"2.0","method":"tools/call","params":{"name":"studio","arguments":{"commands":batch}}})).unwrap();
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let replies = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 3);
    for (i, r) in replies.iter().enumerate() {
        assert_eq!(r["result"]["isError"], i == 1, "{r}");
    }
    let saved: Value = serde_json::from_slice(&fs::read(dir.join("out.json")).unwrap()).unwrap();
    assert_eq!(saved["parts"][0]["shape"]["size"][0], 4);
}
