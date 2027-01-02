mod alignment_support;
#[path = "exact/compare.rs"]
mod compare;
mod exact;
#[path = "exact/lattice.rs"]
mod lattice;
#[path = "exact/mgb.rs"]
mod mgb;
use lattice::{D, Measurement};
use mgb::{Asset, Point, integer};
fn example() -> Vec<Value> {
    let mut job = alignment_support::example();
    job[4]["encoding"] = json!("mgb");
    job[12]["path"] = json!("verified.mgb");
    job
}

use alignment_support::*;
use serde_json::{Value, json};
use std::fs;
fn close(a: D, b: D, t: D) {
    assert!((a - b).abs() <= t, "{a} != {b} tol {t}")
}
fn key() -> Value {
    json!({"node":0,"primitive":0})
}
fn query(ids: Vec<usize>) -> Value {
    json!({"op":"query","key":key(),"vertices":ids})
}
#[test]
fn original_metric_and_distorted_preview() {
    let dir = fixture("metric");
    let mut a = example();
    a[6]["motion"]["delta_mm"] = json!([lattice::d(4, 1), 0, 0]);
    a.truncate(8);
    let mappings = [
        json!({"scale":[lattice::d(5,1),lattice::d(5,1)],"dpi":96,"supersample":1,"crop_px":[0,0],"center_px":[160,120],"radial":0}),
        json!({"scale":[lattice::d(17,1),lattice::d(33,2)],"dpi":144,"supersample":4,"crop_px":[30,1],"center_px":[130,74],"radial":lattice::d(35,2)}),
        json!({"scale":[lattice::d(6,1),lattice::d(2,0)],"dpi":120,"supersample":8,"crop_px":[3,42],"center_px":[180,70],"radial":lattice::d(-18,2)}),
    ];
    let target = json!([
        [lattice::d(40, 0), lattice::d(120, 0)],
        [lattice::d(408, 1), lattice::d(120, 0)]
    ]);
    for m in &mappings {
        a.push(json!({"op":"image_coordinates","mapping":m,"points_px":target,"inverse":false}));
        a.push(json!({"op":"compare","reference":"front"}));
    }
    let r = run(&dir, &a, true);
    let mut b = a[..1].to_vec();
    for (j, m) in mappings.iter().enumerate() {
        let u = &r[8 + 2 * j]["display_px"];
        if j == 0 {
            close(
                u[1][0].measured() - u[0][0].measured(),
                lattice::d(4, 1),
                lattice::d(1, 12),
            )
        }
        b.push(json!({"op":"image_coordinates","mapping":m,"points_px":u,"inverse":true}));
        assert_eq!(r[9 + 2 * j]["status"], "fail");
        close(
            r[9 + 2 * j]["max_lower_px"].measured(),
            lattice::d(8, 1),
            lattice::d(1, 5),
        );
    }
    let r = run(&dir, &b, true);
    for i in 1..4 {
        let p = &r[i]["original_px"];
        close(
            p[1][0].measured() - p[0][0].measured(),
            lattice::d(8, 1),
            lattice::d(1, 9),
        );
    }
    b[1]["mapping"]["radial"] = json!(lattice::d(-5, 1));
    assert_eq!(run(&dir, &b, false)["code"], "invalid_reference")
}
fn draw_line(id: &str, p: Value) -> Value {
    json!({"op":"redline_draw","reference":"front","part":"body","role":"seam","required":false,"closed":false,"id":id,"points_px":p})
}
fn edit(id: &str, s: Value) -> Value {
    json!({"op":"redline_edit","id":id,"edit":s})
}
#[test]
fn annotation_matrix() {
    let dir = fixture("annotation");
    let mut a = example()[..3].to_vec();
    a.push(draw_line("x", json!([[10, 60], [160, 60]])));
    a.push(draw_line("y", json!([[90, 10], [90, 110]])));
    a.push(draw_line("v", json!([[50, 40], [70, 40], [70, 80]])));
    for (op, x, y) in [
        (
            json!({"kind":"intersection_snap","index":0,"first":"x","second":"y"}),
            lattice::d(90, 0),
            lattice::d(60, 0),
        ),
        (
            json!({"kind":"endpoint_snap","index":0,"to":"x","end":false}),
            lattice::d(10, 0),
            lattice::d(60, 0),
        ),
        (
            json!({"kind":"snap","index":0,"to":"x"}),
            lattice::d(50, 0),
            lattice::d(60, 0),
        ),
        (
            json!({"kind":"set","index":0,"point":[25,26]}),
            lattice::d(25, 0),
            lattice::d(26, 0),
        ),
        (
            json!({"kind":"replace","start":0,"end":1,"points_px":[[24,27]]}),
            lattice::d(24, 0),
            lattice::d(27, 0),
        ),
        (
            json!({"kind":"offset","distance_px":lattice::d(2,0)}),
            lattice::d(50, 0),
            lattice::d(42, 0),
        ),
        (
            json!({"kind":"translate","delta_px":[2,3]}),
            lattice::d(52, 0),
            lattice::d(43, 0),
        ),
        (
            json!({"kind":"scale","center":[0,0],"factor":[2,lattice::d(5,1)]}),
            lattice::d(100, 0),
            lattice::d(20, 0),
        ),
        (
            json!({"kind":"rotate","center":[50,50],"degrees":90}),
            lattice::d(60, 0),
            lattice::d(50, 0),
        ),
        (
            json!({"kind":"mirror","origin":[65,0],"axis":[0,1]}),
            lattice::d(80, 0),
            lattice::d(40, 0),
        ),
        (
            json!({"kind":"close","closed":true}),
            lattice::d(50, 0),
            lattice::d(40, 0),
        ),
        (
            json!({"kind":"layer","name":"edges"}),
            lattice::d(50, 0),
            lattice::d(40, 0),
        ),
    ] {
        let mut b = a.clone();
        b.extend([
            json!({"op":"preview","command":edit("v",op.clone())}),
            edit("v", op.clone()),
            json!({"op":"undo"}),
            json!({"op":"redline_query"}),
            json!({"op":"redo"}),
            json!({"op":"redline_query"}),
        ]);
        let r = run(&dir, &b, true);
        let l = &r[11]["lines"]["v"];
        assert_eq!(l, &r[6]["preview"]["line"]);
        assert_eq!(r[9]["lines"]["v"], r[5]["line"]);
        assert_eq!(r[11]["lines"]["body.outer"], r[2]["line"]);
        close(l["points_px"][0][0].measured(), x, lattice::d(1, 9));
        close(l["points_px"][0][1].measured(), y, lattice::d(1, 9));
        assert_eq!(l["closed"], op["kind"] == "close");
        assert_eq!(l["layer"] == "edges", op["kind"] == "layer");
        b.insert(6, json!({"op":"redline_lock","ids":["v"]}));
        assert_eq!(run(&dir, &b, false)["part_id"], "v");
    }
    let curve = |id: &str, curve: Value| json!({"op":"redline_draw","id":id,"part":"body","role":"seam","reference":"front","closed":false,"required":false,"curve":curve});
    a.extend([curve("left",json!({"kind":"cubic","controls":[[5,5],[20,10],[40,20],[60,40]]})),curve("right",json!({"kind":"cubic","controls":[[60,40],[80,45],[100,63],[140,110]]})),
 edit("right",json!({"kind":"tangent","previous":"left"})),edit("right",json!({"kind":"curvature_continuity","previous":"left"})),
 curve("arc",json!({"kind":"ellipse","center":[125,120],"radii":[90,70],"start_deg":0,"sweep_deg":180})),
 curve("spline",json!({"kind":"b_spline","controls":[[10,10],[22,40],[40,25],[80,80],[160,140]]})),
 edit("arc",json!({"kind":"convert_to_polyline"})),json!({"op":"session_save","path":"annotations.json"})]);
    let r = run(&dir, &a, true);
    assert_eq!(r[8]["line"]["curve"]["controls"][1], json!([80, 60]));
    assert_eq!(r[9]["line"]["curve"]["controls"][2], json!([100, 90]));
    assert_eq!(r[10]["line"]["points_px"][0], json!([215, 120]));
    close(
        r[11]["line"]["points_px"][0][0].measured(),
        lattice::d(23, 0),
        lattice::d(1, 10),
    );
    assert_eq!(r[10]["line"]["points_px"], r[12]["line"]["points_px"]);
    let restored = run(
        &dir,
        &[
            json!({"op":"session_load","path":"annotations.json"}),
            json!({"op":"redline_query"}),
        ],
        true,
    );
    assert_eq!(restored[1]["lines"]["right"], r[9]["line"]);
}
#[test]
fn selection_matrix() {
    let dir = fixture("select");
    let job = example();
    let mut a = job[..5].to_vec();
    a.extend([
        json!({"op":"pick","pixel":[106,100],"through":true}),
        json!({"op":"pick","pixel":[106,100]}),
    ]);
    let r = run(&dir, &a, true);
    let hits = r[5]["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0], r[6]["hits"][0]);
    for (hit, z) in hits.iter().zip([lattice::d(6, 0), lattice::d(-6, 0)]) {
        close(hit["depth_mm"].measured(), -z, lattice::d(1, 6));
        close(
            hit["world_mm"][0].measured(),
            lattice::d(-27, 0),
            lattice::d(1, 6),
        );
        close(
            hit["world_mm"][1].measured(),
            lattice::d(10, 0),
            lattice::d(1, 6),
        );
        let bary = hit["barycentric"].as_array().unwrap();
        close(
            bary.iter().map(|x| x.measured()).sum::<D>(),
            lattice::d(1, 0),
            lattice::d(1, 10),
        )
    }
    let select = |mut spec: Value| {
        spec["key"] = key();
        json!({"op":"modify_region","spec":spec})
    };
    let all: Vec<usize> = (0..8).collect();
    let f = run(
        &dir,
        &[
            job[0].clone(),
            job[1].clone(),
            job[2].clone(),
            job[3].clone(),
            job[4].clone(),
            json!({"op":"query","key":key(),"faces":[0]}),
        ],
        true,
    );
    let mut face: Vec<usize> = serde_json::from_value(f[5]["faces"]["0"].clone()).unwrap();
    face.sort();
    for (spec, want) in [
        (json!({"mode":"part"}), all.clone()),
        (json!({"mode":"vertex","vertices":[0]}), vec![0]),
        (json!({"mode":"edge","vertices":[0,1]}), vec![0, 1]),
        (
            json!({"mode":"loop","vertices":[0,1,2,3]}),
            vec![0, 1, 2, 3],
        ),
        (json!({"mode":"connected","vertices":[0]}), all.clone()),
        (json!({"mode":"face","faces":[0]}), face),
        (
            json!({"mode":"face_loop","faces":[4,5,10,11,8,9,6,7]}),
            all.clone(),
        ),
        (
            json!({"mode":"lasso","points_px":[[10,10],[110,10],[90,100],[10,110]]}),
            vec![0],
        ),
        (
            json!({"mode":"brush","points_px":[[48,47]],"radius_px":3,"through":true}),
            vec![0, 4],
        ),
        (
            json!({"mode":"box","points_px":[[35,35],[70,80]],"through":true}),
            vec![0, 4],
        ),
        (json!({"mode":"binding","name":"body.outer"}), all.clone()),
    ] {
        let mut b = a.clone();
        b.extend([
            select(spec),
            json!({"op":"undo"}),
            json!({"op":"redo"}),
            query(all.clone()),
        ]);
        let r = run(&dir, &b, true);
        assert_eq!(r[7]["selected"], json!(want));
        for (i, x) in r[10]["vertices"].as_array().unwrap().iter().enumerate() {
            assert_eq!(x["editable"], want.contains(&i))
        }
    }
    for (spec, expected) in [
        (
            json!({"mode":"vertex","vertices":[1,2],"operation":"add"}),
            vec![0, 1, 2],
        ),
        (
            json!({"mode":"vertex","vertices":[1,2],"operation":"subtract"}),
            vec![0],
        ),
        (
            json!({"mode":"vertex","vertices":[1,2],"operation":"intersect"}),
            vec![1],
        ),
        (json!({"mode":"invert"}), vec![2, 3, 4, 5, 6, 7]),
        (json!({"mode":"grow"}), vec![0, 1, 2, 3, 4, 5, 6]),
        (json!({"mode":"named","name":"top"}), vec![0, 1]),
    ] {
        let mut b = a.clone();
        b.extend([
            select(json!({"mode":"edge","vertices":[0,1],"name":"top"})),
            select(spec),
        ]);
        let r = run(&dir, &b, true);
        assert_eq!(r[8]["selected"], json!(expected))
    }
    a.push(select(json!({"mode":"edge","vertices":[0,6]})));
    assert_eq!(run(&dir, &a, false)["code"], "invalid_studio");
    assert!(!dir.join("draft.mgb").exists());
    assert!(fs::metadata(dir.join("fixture.png")).unwrap().len() > 0)
}

fn mesh(action: Value) -> Value {
    json!({"op":"mesh_edit","action":action})
}
fn prism() -> Vec<Value> {
    let mut a = example()[..5].to_vec();
    a[4]["bind"] = json!(false);
    a
}
#[test]
fn surface_matrix() {
    let dir = fixture("surface");
    for (n, (op, count, faces)) in [
        (
            json!({"kind":"insert_vertex","face":0,"barycentric":[lattice::d(2,1),lattice::d(3,1),lattice::d(5,1)]}),
            9,
            14,
        ),
        (json!({"kind":"split_edge","edge":[0,1],"t":lattice::d(4,1)}), 9, 14),
        (
            json!({"kind":"insert_loop","normal":[0,0,1],"offset_mm":1}),
            16,
            28,
        ),
        (json!({"kind":"cut","normal":[1,0,0],"offset_mm":1}), 16, 28),
        (
            json!({"kind":"extrude","faces":[0,2],"distance_mm":2}),
            12,
            20,
        ),
        (json!({"kind":"inset","faces":[0,2],"factor":lattice::d(12,2)}), 12, 20),
        (json!({"kind":"bevel","edge":[0,1],"width_mm":lattice::d(8,1)}), 12, 20),
        (json!({"kind":"subdivide","faces":[0]}), 11, 18),
        (json!({"kind":"crease","edge":[0,1],"depth_mm":lattice::d(2,1)}), 9, 14),
        (
            json!({"kind":"mirror","normal":[1,0,0],"offset_mm":1}),
            8,
            12,
        ),
        (
            json!({"kind":"edge_slide","rails":[[0,3],[1,2]],"factor":lattice::d(1,1)}),
            8,
            12,
        ),
        (json!({"kind":"dissolve_edge","edge":[1,3]}), 8, 12),
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = prism();
        let file = format!("case-{n}.mgb");
        let q = query((0..count).collect());
        a.extend([
            json!({"op":"preview","command":mesh(op.clone())}),
            mesh(op.clone()),
            q.clone(),
            json!({"op":"undo"}),
            query((0..8).collect()),
            json!({"op":"redo"}),
            q.clone(),
            json!({"op":"save","path":file}),
        ]);
        let r = run(&dir, &a, true);
        assert_eq!(r[5]["preview"], r[6]);
        assert_eq!(r[6]["audit"]["euler"], 2);
        assert_eq!(r[6]["audit"]["boundary"], json!([]));
        assert_eq!(r[7], r[11]);
        assert_eq!(r[9]["count"], 8);
        assert_eq!(r[9]["triangles"], 12);
        assert_eq!(r[7]["count"], count);
        assert_eq!(r[7]["triangles"], faces);
        let read = run(&dir, &[json!({"op":"open","path":file}), q], true);
        for i in 0..count {
            assert_eq!(
                read[1]["vertices"][i]["local_mm"],
                r[7]["vertices"][i]["local_mm"]
            )
        }
        let x = |j: usize, k: usize| r[7]["vertices"][j]["world_mm"][k].measured();
        match n {
            0 => close(x(8, 2), lattice::d(6,0), lattice::d(1,6)),
            1 => close(x(8, 0), lattice::d(-55875,3) * lattice::d(6,1) + lattice::d(49375,3) * lattice::d(4,1), lattice::d(1,5)),
            2 => {
                for j in 8..16 {
                    close(x(j, 2), lattice::d(1,0), lattice::d(1,6))
                }
            }
            3 => {
                for j in 8..16 {
                    close(x(j, 0), lattice::d(1,0), lattice::d(1,6))
                }
            }
            4 => {
                for j in 8..12 {
                    close(x(j, 2), lattice::d(8,0), lattice::d(1,6))
                }
            }
            5 => close(x(9, 0) - x(8, 0), (lattice::d(49375,3) + lattice::d(55875,3)) * lattice::d(88,2), lattice::d(1,5)),
            6 => {
                for j in 8..12 {
                    close((x(j, 1) - lattice::d(3675,2)).hypot(x(j, 2) - lattice::d(6,0)), lattice::d(8,1), lattice::d(1,5))
                }
            }
            7 => close(x(8, 2), lattice::d(6,0), lattice::d(1,6)),
            8 => assert!(x(8, 2) < lattice::d(6,0)),
            9 => close(x(0, 0), lattice::d(57875,3), lattice::d(1,5)),
            10 => close(x(0, 0), lattice::d(-55075,3), lattice::d(1,5)),
            11 => assert!(
                !r[5]["diff"]["bindings"][0]["changed_elements"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            ),
            _ => unreachable!(),
        }
        let mut fail = prism();
        fail.push(
            json!({"op":"region","key":key(),"vertices":[0],"fixed":[0],"lock_boundary":false}),
        );
        fail.push(mesh(op));
        fail.push(json!({"op":"save","path":"bad.mgb"}));
        let e = run(&dir, &fail, false);
        assert!(matches!(
            e["code"].as_str(),
            Some("invalid_studio" | "constraint_conflict")
        ));
        assert!(!dir.join("bad.mgb").exists());
    }
}
#[test]
fn brush_matrix() {
    let dir = fixture("brush");
    for brush in [
        "draw", "grab", "inflate", "groove", "clay", "crease", "smooth",
    ] {
        let mut a = prism();
        let strength = if brush == "smooth" {
            lattice::d(1, 2)
        } else {
            lattice::d(3, 1)
        };
        a.extend([query(vec![0,1,4]),mesh(json!({"kind":"stroke","brush":brush,"seed":0,"radius_mm":8,"strength_mm":strength,"delta_mm":[lattice::d(1,1),lattice::d(1,1),lattice::d(1,1)]})),query(vec![0,1,4]),json!({"op":"undo"}),query(vec![0,1,4]),json!({"op":"redo"}),query(vec![0,1,4])]);
        let r = run(&dir, &a, true);
        assert_eq!(r[5], r[9]);
        assert_eq!(r[7], r[11]);
        for i in [1, 2] {
            assert_eq!(r[5]["vertices"][i], r[7]["vertices"][i])
        }
        let dz = r[7]["vertices"][0]["world_mm"][2].measured()
            - r[5]["vertices"][0]["world_mm"][2].measured();
        assert_eq!(
            dz > lattice::d(0, 0),
            matches!(brush, "draw" | "grab" | "inflate" | "clay")
        );
        assert!(dz.abs() > lattice::d(1, 4))
    }
}
#[test]
fn native_log_and_parent() {
    let dir = fixture("native");
    let doc = json!({"materials":[{"id":"base","color":[89,105,135]}],"parts":[{"part_id":"body","material":"base","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]}},{"part_id":"lid","material":"base","parent":"body","attach":{"parent_anchor":"top","self_anchor":"bottom"},"shape":{"type":"box","size":[lattice::d(3,2),lattice::d(1,2),lattice::d(2,2)]}}]});
    fs::write(dir.join("native.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let q = json!({"op":"query","key":{"node":1,"primitive":0},"vertices":[0]});
    let change = json!({"op":"native_edit","changes":[{"pointer":"/parts/0/shape/size/1","value":lattice::d(4,2)}]});
    let a = [
        json!({"op":"native_open","path":"native.json"}),
        q.clone(),
        json!({"op":"preview","command":change}),
        q.clone(),
        change,
        q.clone(),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[lattice::d(1,1),0,0]}}),
        query(vec![0]),
        json!({"op":"native_save","path":"edited.json"}),
    ];
    let r = run(&dir, &a, true);
    assert_eq!(r[1], r[3]);
    let y = |i: usize| r[i]["vertices"][0]["world_mm"][1].measured();
    close(y(5) - y(1), lattice::d(10, 0), lattice::d(1, 5));
    let q = query(vec![0]);
    let reload = run(
        &dir,
        &[
            json!({"op":"native_open","path":"edited.json"}),
            q.clone(),
            json!({"op":"native_query"}),
            json!({"op":"native_edit","changes":[{"pointer":"/ops/0/disabled","value":true}]}),
            q,
        ],
        true,
    );
    assert_eq!(reload[2]["ops"][0]["type"], "indexed_patch");
    assert_eq!(reload[2]["parts"][1]["parent"], "body");
    let x = |v: &Value| v["vertices"][0]["world_mm"][0].measured();
    close(x(&reload[1]), x(&r[8]), lattice::d(1, 5));
    close(
        x(&reload[1]) - x(&reload[4]),
        lattice::d(1, 1),
        lattice::d(1, 5),
    );
}

#[test]
fn scene_graph_history() {
    let dir = fixture("graph");
    let mut a = prism();
    let node = |n, action: Value| json!({"op":"node_edit","node":n,"action":action});
    let point = |node| json!({"op":"query","key":{"node":node,"primitive":0},"vertices":[0]});
    a.extend([
        node(
            0,
            json!({"kind":"copy","name":"sibling","delta_mm":[5,6,7]}),
        ),
        point(1),
        node(1, json!({"kind":"reparent","parent":0})),
        point(1),
        node(1, json!({"kind":"rename","name":"second"})),
        node(1, json!({"kind":"isolate"})),
        json!({"op":"branch","name":"B"}),
        node(1, json!({"kind":"delete"})),
        json!({"op":"query"}),
        json!({"op":"checkout","name":"B"}),
        json!({"op":"session_save","path":"state.json"}),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[6]["vertices"], r[8]["vertices"]);
    close(
        r[8]["vertices"][0]["world_mm"][0].measured(),
        lattice::d(-50875, 3),
        lattice::d(1, 5),
    );
    assert_eq!(r[10]["info"]["nodes"][1]["name"], "second");
    assert_eq!(r[10]["info"]["nodes"][1]["mesh"], 1);
    assert_eq!(r[13]["nodes"].as_array().unwrap().len(), 1);
    let load = json!({"op":"session_load","path":"state.json"});
    let b = run(
        &dir,
        &[
            load.clone(),
            point(1),
            json!({"op":"query"}),
            json!({"op":"save","path":"instances.mgb"}),
        ],
        true,
    );
    assert_eq!(b[1], r[8]);
    assert_eq!(b[2]["nodes"][0]["children"], json!([1]));
    let c = run(
        &dir,
        &[json!({"op":"open","path":"instances.mgb"}), point(1)],
        true,
    );
    assert_eq!(b[1], c[1]);
    let err = run(
        &dir,
        &[load, node(0, json!({"kind":"reparent","parent":1}))],
        false,
    );
    assert_eq!(err["code"], "invalid_studio")
}
#[test]
fn version_branches() {
    let dir = fixture("branch");
    let mut a = prism();
    let m = |x: D| json!({"op":"move","motion":{"kind":"translate","delta_mm":[x,0,0]}});
    a.extend([
        json!({"op":"branch","name":"root"}),
        m(lattice::d(1, 0)),
        m(lattice::d(2, 0)),
        json!({"op":"branch","name":"C"}),
        json!({"op":"amend","index":6,"enabled":false}),
        query(vec![0]),
        json!({"op":"amend","index":6,"enabled":true,"replace":m(lattice::d(4,0))}),
        query(vec![0]),
        json!({"op":"version_diff","name":"root"}),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"vertex","vertices":[0]}}),
        json!({"op":"restore_region","name":"root"}),
        query(vec![0, 1]),
        json!({"op":"checkout","name":"C"}),
        query(vec![0]),
    ]);
    let r = run(&dir, &a, true);
    for (i, dx) in [
        (10, lattice::d(2, 0)),
        (12, lattice::d(6, 0)),
        (16, lattice::d(0, 0)),
        (18, lattice::d(3, 0)),
    ] {
        close(
            r[i]["vertices"][0]["world_mm"][0].measured(),
            lattice::d(-55875, 3) + dx,
            lattice::d(1, 5),
        )
    }
    assert_eq!(
        r[13]["geometry"][0]["vertices"],
        json!([0, 1, 2, 3, 4, 5, 6, 7])
    );
    close(
        r[16]["vertices"][1]["world_mm"][0].measured(),
        lattice::d(55375, 3),
        lattice::d(1, 5),
    );
}
#[test]
fn forms_and_occlusion() {
    let dir = fixture("forms");
    for (i, shape) in [
        json!({"method":"lathe","axis_px":120,"segments":32}),
        json!({"method":"sweep","radius_mm":3,"segments":20,"fillet_mm":8}),
        json!({"method":"loft","sections":[["end",lattice::d(180,1)]],"segments":6,"steps":3}),
        json!({"method":"control_cage","levels":2,"thickness_mm":lattice::d(22,0)}),
        json!({"method":"subdiv","levels":1,"thickness_mm":lattice::d(30,0)}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = example()[..3].to_vec();
        a[2]["points_px"] = json!([[120, 40], [180, 40], [184, 150], [120, 150]]);
        if i == 0 {
            a[2]["points_px"] = json!([[120, 40], [180, 40], [184, 150], [120, 150]])
        }
        if i == 1 {
            a[2]["closed"] = json!(false)
        }
        let mut end = a[2].clone();
        end["id"] = json!("end");
        end["points_px"] = json!([[130, 50], [170, 50], [174, 140], [135, 140]]);
        a.extend([
            end,
            json!({"op":"redline_lock","ids":["body.outer","end"]}),
            json!({"op":"form","encoding":"mgb","part":"body","line":"body.outer","shape":shape}),
            json!({"op":"inspect_defects","key":key()}),
            json!({"op":"save","path":format!("form{i}.mgb")}),
        ]);
        let r = run(&dir, &a, true);
        assert_eq!(r[6]["boundary"], json!([]));
        assert_eq!(r[6]["euler"], 2);
        assert!(r[5]["volume_mm3"].measured() > lattice::d(500, 0));
        let file = Asset::open(dir.join(format!("form{i}.mgb")));
        assert_eq!(
            file.indices().len(),
            r[5]["triangles"].as_u64().unwrap() as usize * 3
        );
    }
    let mut a = prism();
    a[2]["points_px"] = json!([[40, 50], [155, 50], [155, 140], [40, 140]]);
    let mut other = a[2].clone();
    other["id"] = json!("cover");
    other["part"] = json!("cover");
    other["points_px"] = json!([[100, 80], [180, 80], [180, 160], [100, 160]]);
    let extract = json!({"op":"silhouette_extract","reference":"front"});
    a.extend([other,json!({"op":"redline_lock","ids":["cover"]}),json!({"op":"blockout","method":"extrude","part":"cover","outer":"cover","center_mm":lattice::d(-30,0),"thickness_mm":lattice::d(10,0),"bind":false}),extract.clone(),json!({"op":"move","motion":{"kind":"translate","delta_mm":[0,0,lattice::d(-60,0)]}}),extract.clone(),json!({"op":"move","motion":{"kind":"translate","delta_mm":[60,0,0]}}),extract]);
    let r = run(&dir, &a, true);
    for (i, node) in [(8, 1), (10, 0)] {
        let cuts = r[i]["visibility"]["hidden"].as_array().unwrap();
        assert!(!cuts.is_empty());
        assert!(cuts.iter().all(|v| v["occluder"]["key"]["node"] == node));
        assert!(cuts.iter().any(|v| {
            v["points_px"].as_array().unwrap().iter().any(|p| {
                (p[0].measured() - lattice::d(155, 0)).abs() < lattice::d(1, 4)
                    && (p[1].measured() - lattice::d(80, 0)).abs() < lattice::d(1, 4)
            })
        }));
    }
    assert_eq!(r[12]["visibility"]["hidden"], json!([]));
}
#[test]
fn parameter_only_native_verification() {
    let dir = fixture("param");
    use compare::Measure;
    use num_bigint::BigInt;
    let one = BigInt::from(1) << 128usize;
    let cm = |v: i32| json!({"$q128":((&one*v+50i32)/100i32).to_string()});
    let doc = json!({"materials":[{"id":"m","color":[80,110,120]}],"parts":[{"part_id":"body","material":"m","shape":{"type":"box","size":[cm(4),cm(2),cm(3)]}}]});
    fs::write(dir.join("part.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut job = example();
    job[2]["points_px"] = json!([[110, 100], [210, 100], [210, 140], [110, 140]]);
    job[9]["spec"]["parameters"] = json!([{"pointer":"/parts/0/shape/size/0","probe":exact::decimal(1,3),"range":[exact::decimal(3,2),exact::decimal(6,2)]}]);
    job[12]["path"] = json!("adjusted.json");
    let mut a = vec![json!({"op":"native_open","path":"part.json"})];
    a.extend_from_slice(&job[..4]);
    a.push(json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[7,6,2,3],"back":[4,5,1,0],"thickness_mm":30}));
    a.push(json!({"op":"modify_region","spec":{"key":key(),"mode":"binding","name":"body.outer"}}));
    a.extend_from_slice(&job[7..]);
    let r = run(&dir, &a, true);
    assert!(r[8]["max_lower_px"].scaled(1) > 9);
    assert_eq!(r[9]["iterations"][0]["method"], "native_parameters");
    assert_eq!(r[12]["reload"]["format"], "native_json");
    assert_eq!(r[12]["verified"], true);
    let mut output: Value =
        serde_json::from_slice(&fs::read(dir.join("adjusted.json")).unwrap()).unwrap();
    let width = &output["parts"][0]["shape"]["size"][0];
    assert_eq!(width.as_object().unwrap().len(), 1);
    let numerator = width["$q128"].as_str().unwrap().parse::<BigInt>().unwrap();
    // |width - 1/20| < 1/1_000_000 on the exact stored lattice.
    assert!((numerator * 20i32 - &one).magnitude() * 50000u32 < *one.magnitude());
    output["parts"][0]["shape"]["size"][0] = cm(4);
    assert_eq!(output, doc);
}

#[test]
fn tiled_review() {
    let dir = fixture("tiles");
    let job = example();
    let mut a = job[..6].to_vec();
    a.extend([job[7].clone(),job[10].clone(),json!({"op":"review_overlay","reference":"front","adapter":"hardware","overlay":"tile.png","heatmap":"tile-heat.png","sheet":"tile-sheet.png","zoom":"zoom.png","tile_px":512,"supersample":4})]);
    let r = run(&dir, &a, true);
    assert_eq!(r[7]["max_upper_px"], r[8]["max_upper_px"]);
    let tiles = &r[8]["render"];
    assert!(tiles["overlap_samples"].as_u64().unwrap() > 0);
    assert_eq!(tiles["tiles"].as_array().unwrap().len(), 6);
    assert!(tiles["iou"].measured() > lattice::d(999, 3));
    assert_eq!(tiles["raster"]["samples"], 1228800);
    assert_eq!(tiles["raster"]["mismatches"], 0);
    assert_eq!(r[8]["zoom"]["id"], "body.outer");
    assert!(dir.join("zoom.png").is_file())
}

fn fixed_bytes(input: &[D]) -> Vec<u8> {
    input.iter().flat_map(|v| v.bytes()).collect()
}
fn seam_asset(dir: &std::path::Path) {
    let mut bin = vec![];
    let mut views = vec![];
    let mut attrs = vec![];
    let mut add = |row: Vec<u8>, kind: &str, component: u32, n: usize| {
        let id = views.len();
        views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":row.len()}));
        attrs.push(json!({"bufferView":id,"componentType":component,"type":kind,"count":n}));
        bin.extend(row);
        bin.resize(bin.len().next_multiple_of(4), 0);
    };
    add(
        fixed_bytes(&[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(4, 2),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(2, 2),
            lattice::d(0, 0),
            lattice::d(4, 2),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(4, 2),
            lattice::d(2, 2),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(2, 2),
            lattice::d(0, 0),
        ]),
        "VEC3",
        0x4d51,
        6,
    );
    add(
        fixed_bytes(&[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(4, 1),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(4, 1),
            lattice::d(1, 0),
            lattice::d(6, 1),
            lattice::d(1, 0),
            lattice::d(1, 0),
            lattice::d(6, 1),
            lattice::d(1, 0),
        ]),
        "VEC2",
        0x4d51,
        6,
    );
    add(
        fixed_bytes(&[lattice::d(0, 0), lattice::d(0, 0), lattice::d(1, 0)].repeat(6)),
        "VEC3",
        0x4d51,
        6,
    );
    add(
        fixed_bytes(
            &[
                lattice::d(1, 0),
                lattice::d(0, 0),
                lattice::d(0, 0),
                lattice::d(1, 0),
            ]
            .repeat(6),
        ),
        "VEC4",
        0x4d51,
        6,
    );
    add([0, 1, 0, 0].repeat(6), "VEC4", 5121, 6);
    add(
        fixed_bytes(&[
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
        ]),
        "VEC4",
        0x4d51,
        6,
    );
    add(
        fixed_bytes(&[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(2, 3),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(6, 3),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(2, 3),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(4, 3),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(6, 3),
        ]),
        "VEC3",
        0x4d51,
        6,
    );
    add(vec![0, 1, 2, 3, 4, 5], "SCALAR", 5121, 6);
    add(
        fixed_bytes(&[lattice::d(0, 0), lattice::d(1, 0)]),
        "SCALAR",
        0x4d51,
        2,
    );
    add(
        fixed_bytes(&[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(8, 3),
            lattice::d(0, 0),
        ]),
        "VEC3",
        0x4d51,
        2,
    );
    add([33, 65, 125, 255].repeat(6), "VEC4", 5121, 6);
    attrs[0]["min"] = json!([lattice::d(0, 0), lattice::d(0, 0), lattice::d(0, 0)]);
    attrs[0]["max"] = json!([lattice::d(4, 2), lattice::d(2, 2), lattice::d(0, 0)]);
    attrs[10]["normalized"] = json!(true);
    attrs[8]["min"] = json!([lattice::d(0, 0)]);
    attrs[8]["max"] = json!([lattice::d(1, 0)]);
    let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1,2,3]}],"nodes":[{"mesh":0,"skin":0},{"mesh":0,"skin":0},{},{}],
 "skins":[{"joints":[2,3]}],"animations":[{"channels":[{"sampler":0,"target":{"node":3,"path":"translation"}}],"samplers":[{"input":8,"output":9}]}],
 "meshes":[{"weights":[lattice::d(5,1)],"primitives":[{"attributes":{"POSITION":0,"NORMAL":2,"TANGENT":3,"TEXCOORD_0":1,"COLOR_0":10,"JOINTS_0":4,"WEIGHTS_0":5},"targets":[{"POSITION":6}],"indices":7,"material":0}]}],
 "materials":[{"name":"rim"}],"buffers":[{"byteLength":bin.len()}],"bufferViews":views,"accessors":attrs});
    doc["asset"]["format"] = json!("mandrel-binary-1");
    lattice::header(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut data = b"MGB\0".to_vec();
    for n in [
        1,
        28 + header.len() as u32 + bin.len() as u32,
        header.len() as u32,
        0x4e4f534a,
    ] {
        data.extend(n.to_le_bytes())
    }
    data.extend(header);
    data.extend((bin.len() as u32).to_le_bytes());
    data.extend(b"BIN\0");
    data.extend(bin);
    fs::write(dir.join("seam.mgb"), data).unwrap();
}
#[test]
fn split_seam_skin_animation() {
    let dir = fixture("animated");
    seam_asset(&dir);
    let mut a = vec![
        json!({"op":"open","path":"seam.mgb"}),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
        mesh(json!({"kind":"split_edge","edge":[1,2],"t":lattice::d(25,2),"seams":true})),
        json!({"op":"undo"}),
        query(vec![0]),
        json!({"op":"redo"}),
    ];
    let mut reread = vec![json!({"op":"open","path":"split.mgb"})];
    for t in [lattice::d(0, 0), lattice::d(25, 2), lattice::d(75, 2)] {
        let q =
            json!({"op":"query","key":key(),"vertices":[6,7],"pose":{"animation":0,"time_s":t}});
        a.push(q.clone());
        reread.push(q);
    }
    a.push(json!({"op":"save","path":"split.mgb"}));
    let r = run(&dir, &a, true);
    assert_eq!(r[2]["splits"].as_array().unwrap().len(), 2);
    assert_eq!(r[4]["count"], 6);
    let b = run(&dir, &reread, true);
    for (i, t) in [lattice::d(0, 0), lattice::d(25, 2), lattice::d(75, 2)]
        .into_iter()
        .enumerate()
    {
        for j in 0..2 {
            let p = &b[i + 1]["vertices"][j]["world_mm"];
            assert_eq!(p, &r[i + 6]["vertices"][j]["world_mm"]);
            for (k, target) in [
                lattice::d(30, 0),
                lattice::d(5, 0) + t * lattice::d(2, 0),
                lattice::d(15, 1),
            ]
            .into_iter()
            .enumerate()
            {
                close(p[k].measured(), target, lattice::d(1, 5))
            }
        }
    }
    let source = Asset::open(dir.join("seam.mgb"));
    let file = Asset::open(dir.join("split.mgb"));
    assert!(file.payload.starts_with(&source.payload));
    assert_ne!(file.mesh_id(0), file.mesh_id(1));
    assert_eq!(file.mesh_id(1), 0);
    assert_eq!(file.prim(0)["material"], 0);
    let uv = file.attribute::<2>("TEXCOORD_0");
    assert_eq!(uv.len(), 8);
    for (i, [x, y]) in [
        [lattice::d(3, 1), lattice::d(1, 1)],
        [lattice::d(9, 1), lattice::d(7, 1)],
    ]
    .into_iter()
    .enumerate()
    {
        close(uv[6 + i][0], x, lattice::d(1, 6));
        close(uv[6 + i][1], y, lattice::d(1, 6))
    }
    for normal in file.attribute::<3>("NORMAL").into_iter().skip(6) {
        assert_eq!(
            normal,
            [lattice::d(0, 0), lattice::d(0, 0), lattice::d(1, 0)]
        )
    }
    for tangent in file.attribute::<4>("TANGENT").into_iter().skip(6) {
        assert_eq!(
            tangent,
            [
                lattice::d(1, 0),
                lattice::d(0, 0),
                lattice::d(0, 0),
                lattice::d(1, 0)
            ]
        )
    }
    for weights in file.attribute::<4>("WEIGHTS_0").into_iter().skip(6) {
        assert_eq!(
            weights,
            [
                lattice::d(75, 2),
                lattice::d(25, 2),
                lattice::d(0, 0),
                lattice::d(0, 0)
            ]
        )
    }
    for color in file.colors().into_iter().skip(6) {
        assert_eq!(color, [33, 65, 125, 255])
    }
    assert_eq!(file.indices().len(), 12);
}
#[test]
fn delete_dissolve_and_repair() {
    let dir = fixture("repair");
    let mut a = prism();
    a.extend([
        json!({"op":"query","key":key(),"faces":[0]}),
        mesh(json!({"kind":"delete_faces","faces":[0]})),
        json!({"op":"inspect_defects","key":key()}),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[7]["boundary"].as_array().unwrap().len(), 3);
    let ring = &r[5]["faces"]["0"];
    a.extend([
        mesh(json!({"kind":"fill","ring":ring})),
        json!({"op":"inspect_defects","key":key()}),
        mesh(json!({"kind":"insert_vertex","face":1,"barycentric":[lattice::d(2,1),lattice::d(4,1),lattice::d(4,1)]})),
        mesh(json!({"kind":"dissolve_vertex","vertex":8})),
        json!({"op":"save","path":"restored.mgb"}),
    ]);
    let b = run(&dir, &a, true);
    assert_eq!(b[9]["boundary"], json!([]));
    assert_eq!(b[11]["audit"]["vertices"], 8);
    assert_eq!(b[11]["audit"]["faces"], 12);
    assert_eq!(b[11]["removed"], json!([8]));
    let packed = Asset::open(dir.join("restored.mgb"));
    assert_eq!(packed.indices().len(), 36);
}

#[test]
fn simultaneous_assembly() {
    let dir = fixture("joint");
    let mut a = example()[..5].to_vec();
    let job = example();
    a[2]["points_px"] = json!([[20, 40], [120, 40], [120, 160], [20, 160]]);
    let mut b = a[2].clone();
    b["part"] = json!("tab");
    b["id"] = json!("rim");
    b["points_px"] = json!([[180, 40], [290, 40], [290, 160], [180, 160]]);
    let second = json!({"node":1,"primitive":0});
    let select = |key: Value, name: &str| json!({"op":"modify_region","spec":{"mode":"part","name":name,"key":key}});
    a.extend([b,json!({"op":"redline_lock","ids":["rim"]}),json!({"op":"blockout","method":"extrude","outer":"rim","part":"tab","thickness_mm":lattice::d(12,0),"bind":true}),
 select(key(),"A"),job[6].clone(),select(second.clone(),"B"),json!({"op":"move","motion":{"kind":"translate","delta_mm":[-2,1,0]}}),
 json!({"op":"constrain","id":"gap","rule":{"key":key(),"vertices":[],"condition":{"kind":"gap","other":second,"min_mm":25},"tolerance":lattice::d(1,4)}}),
 json!({"op":"solve_regions","names":["A","B"]})]);
    a.extend_from_slice(&job[7..]);
    let r = run(&dir, &a, true);
    assert_eq!(
        r[16]["iterations"][0]["updates"].as_array().unwrap().len(),
        2
    );
    assert_eq!(r[19]["reload"]["status"], "pass");
    for item in r[19]["reload"]["curves"].as_array().unwrap() {
        assert!(item["upper_px"].measured() < lattice::d(1, 4))
    }
}
#[test]
fn registered_order_and_quantization() {
    let dir = fixture("ordered");
    let mut a = prism();
    let job = example();
    a.push(mesh(
        json!({"kind":"split_edge","edge":[0,1],"t":lattice::d(25,2)}),
    ));
    a.push(json!({"op":"bind_silhouette","key":key(),"id":"body.outer","ring":0}));
    a.push(json!({"op":"register_solid","budget":{"key":key(),"volume_mm3":[80000,82000],"depth_span_mm":[lattice::d(1199,2),lattice::d(1201,2)],"max_displacement_mm":lattice::d(5,1)}}));
    a.extend([
        job[7].clone(),
        json!({"op":"compare","reference":"front","budget":0}),
        json!({"op":"compare","reference":"front","budget":64}),
        job[12].clone(),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[9]["status"], "inconclusive");
    assert_eq!(r[10]["status"], "pass");
    assert_eq!(r[11]["verified"], true);
    let proof = &r[11]["reload"]["registered"]["solids"][0];
    assert!(proof["correspondence"][0]["ordered_max_px"].measured() < lattice::d(1, 4));
    assert_eq!(
        r[11]["reload"]["curves"][0]["model_vertices"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
}
#[test]
fn constraints_and_rejections() {
    let dir = fixture("constraints");
    let mut a = prism();
    a[2]["points_px"] = json!([[120, 100], [200, 100], [200, 140], [120, 140]]);
    let cases = [
        (
            "plane",
            json!([0, 1, 2, 3]),
            json!({"kind":"plane","normal":[0,0,1],"offset_mm":lattice::d(6,0)}),
        ),
        (
            "fixed",
            json!([0]),
            json!({"kind":"fixed","world_mm":[-20,10,6]}),
        ),
        (
            "symmetry",
            json!([0, 1]),
            json!({"kind":"symmetry","normal":[1,0,0],"offset_mm":0}),
        ),
        ("length", json!([0, 1]), json!({"kind":"length","mm":40})),
        (
            "radius",
            json!([0, 1]),
            json!({"kind":"radius","center_mm":[0,10,6],"mm":20}),
        ),
        ("parallel", json!([0, 1, 2, 3]), json!({"kind":"parallel"})),
        (
            "perpendicular",
            json!([0, 1, 1, 2]),
            json!({"kind":"perpendicular"}),
        ),
        (
            "equal",
            json!([0, 1, 3, 2]),
            json!({"kind":"equal_distance"}),
        ),
        (
            "concentric",
            json!([0, 2, 1, 3]),
            json!({"kind":"concentric"}),
        ),
        (
            "volume",
            json!([]),
            json!({"kind":"volume","mm3":lattice::d(9600,0)}),
        ),
    ];
    for (name, vertices, condition) in cases {
        let mut b = a.clone();
        let tolerance = if name == "volume" {
            lattice::d(1, 2)
        } else {
            lattice::d(1, 5)
        };
        b.extend([json!({"op":"constrain","id":name,"rule":{"key":key(),"vertices":vertices,"condition":condition,"tolerance":tolerance}}),json!({"op":"set_positions","world_mm":{"0":[-19,lattice::d(104,1),lattice::d(63,1)]}}),json!({"op":"save","path":"bad.mgb"})]);
        let e = run(&dir, &b, false);
        assert_eq!(e["code"], "constraint_conflict", "{name}: {e}");
        assert_eq!(e["part_id"], name);
        assert!(!dir.join("bad.mgb").exists());
        b.insert(6, json!({"op":"release_constraint","id":name}));
        b.pop();
        b.push(query(vec![0]));
        let r = run(&dir, &b, true);
        close(
            r[8]["vertices"][0]["world_mm"][0].measured(),
            lattice::d(-19, 0),
            lattice::d(1, 5),
        )
    }
}

#[test]
fn analytic_arc_refinement_and_reload() {
    let radius = (lattice::d(10000, 0) + lattice::d(75, 2) * lattice::d(75, 2)) / lattice::d(15, 1);
    let dir = draw("arc", |x, y| {
        // For the same 3/4 px sagitta, 24*R = 160009. Scale both
        // axes by 24 before testing the circular segment.
        (40 * 8..240 * 8).contains(&x)
            && y < 190 * 8
            && (3 * (x - 140 * 8)).pow(2) + (3 * (y - 314) - 160009).pow(2) <= 160009i64.pow(2)
    });
    let mut a = example()[..6].to_vec();
    a[2]["points_px"] = json!([[40, 40], [240, 40], [240, 190], [40, 190]]);
    a[5]["fixed"] = json!([0, 1, 2, 3, 4, 5, 6, 7]);
    let template = example();
    a.extend([json!({"op":"redline_unlock","ids":["body.outer"]}),edit("body.outer",json!({"kind":"arc","segment":0,"sagitta_px":lattice::d(-75,2)})),template[3].clone(),json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}),template[7].clone(),template[9].clone(),template[12].clone()]);
    a[11]["spec"]["adaptive_refine"] = json!(false);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "insufficient_topology");
    assert!(!dir.join("verified.mgb").exists());
    a[11]["spec"]["adaptive_refine"] = json!(true);
    let r = run(&dir, &a, true);
    let p = r[7]["line"]["points_px"].as_array().unwrap();
    let mut y = lattice::d(40, 0);
    for point in p.iter().take(p.len() - 2) {
        let x = point[0].measured();
        let v = point[1].measured();
        close(
            (x - lattice::d(140, 0)).hypot(v - lattice::d(3925, 2) - radius),
            radius,
            lattice::d(1, 9),
        );
        y = y.min(v)
    }
    close(y, lattice::d(3925, 2), lattice::d(1, 9));
    assert!(r[11]["before"]["max_lower_px"].measured() > lattice::d(73, 2));
    assert_eq!(r[11]["iterations"].as_array().unwrap().len(), 1);
    assert_eq!(r[12]["reload"]["prism"]["sections"][0]["wall_count"], 5);
    assert!(r[12]["reload"]["max_upper_px"].measured() <= lattice::d(5, 1));
    fs::write(
        dir.join("evidence.json"),
        serde_json::to_vec_pretty(&r).unwrap(),
    )
    .unwrap();
}

#[test]
fn original_image_is_a_distinct_verdict() {
    let dir = draw("truth", |x, y| {
        (100 * 8..220 * 8).contains(&x) && (50 * 8..180 * 8).contains(&y)
    });
    let mut job = example();
    let first = run(&dir, &job[..1], true);
    let truth = json!({"reference_fingerprint":first[0]["reference"]["fingerprint"],"edges":{"body.outer":{"part":"body","role":"outer","closed":true,"points_px":[[100,50],[220,50],[220,180],[100,180]]}}});
    fs::write(dir.join("truth.json"), serde_json::to_vec(&truth).unwrap()).unwrap();
    job[2]["points_px"] = json!([
        [lattice::d(100375, 3), 50],
        [lattice::d(220375, 3), 50],
        [lattice::d(220375, 3), 180],
        [lattice::d(100375, 3), 180]
    ]);
    job[6]["motion"]["delta_mm"] = json!([lattice::d(1875, 4), 0, 0]);
    job.insert(7, json!({"op":"image_evidence","path":"truth.json"}));
    let r = run(&dir, &job, true);
    let result = &r[13]["reload"];
    assert_eq!(result["status"], "pass");
    assert_eq!(result["model_to_image"], "fail");
    assert_eq!(result["redline_to_image"], "pass");
    assert_eq!(r[13]["model_to_image"], "fail");
    close(
        result["analytic"]["model_bounds_px"][1].measured(),
        lattice::d(75, 2),
        lattice::d(1, 5),
    );
    close(
        result["max_upper_px"].measured(),
        lattice::d(375, 3),
        lattice::d(1, 5),
    );
    assert_eq!(r[10]["iterations"], json!([]));
}
#[test]
fn weak_trace_and_repair() {
    let dir = fixture("weak");
    let mut data = vec![];
    for y in 0..240 {
        for x in 0..320 {
            let color = match x {
                0..100 => 20,
                100 => {
                    if (80..140).contains(&y) {
                        20
                    } else {
                        200
                    }
                }
                101..219 => {
                    if (80..140).contains(&y) && x < 125 {
                        20
                    } else {
                        240
                    }
                }
                _ => 223,
            };
            data.extend([color; 3])
        }
    }
    let mut enc = png::Encoder::new(fs::File::create(dir.join("weak.png")).unwrap(), 320, 240);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header().unwrap().write_image_data(&data).unwrap();
    let trace = |id: &str, x| json!({"op":"redline_trace","id":id,"reference":"front","role":"seam","part":"body","required":false,"closed":false,"points_px":[[x,20],[x,210]],"search_px":7});
    let r = run(
        &dir,
        &[
            json!({"op":"reference_open","id":"front","image":"weak.png"}),
            trace("clear", 98),
            trace("weak", 220),
            edit(
                "weak",
                json!({"kind":"replace","start":0,"end":2,"points_px":[[219,20],[219,210]]}),
            ),
            json!({"op":"redline_query"}),
        ],
        true,
    );
    assert!(r[1]["line"]["confidence"][0].measured() > lattice::d(3, 1));
    assert!(
        !r[1]["line"]["review_samples"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    close(
        r[1]["line"]["points_px"][0][0].measured(),
        lattice::d(100, 0) + lattice::d(40, 0) / lattice::d(220, 0),
        lattice::d(1, 5),
    );
    assert_eq!(r[2]["review_segments"], json!([0]));
    assert_eq!(r[2]["image_edge_status"], "unverified");
    assert_eq!(r[4]["lines"]["clear"], r[1]["line"]);
    assert_eq!(r[4]["lines"]["weak"]["revision"], 2);
}
fn rewrite_doc(
    dir: &std::path::Path,
    input: &str,
    output: &str,
    modify: impl FnOnce(&mut Value, &mut Vec<u8>),
) {
    let bytes = fs::read(dir.join(input)).unwrap();
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    let mut data = bytes[28 + n..].to_vec();
    modify(&mut doc, &mut data);
    doc["asset"]["format"] = json!("mandrel-binary-1");
    lattice::header(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for j in [
        1,
        28 + header.len() as u32 + data.len() as u32,
        header.len() as u32,
        0x4e4f534a,
    ] {
        out.extend(j.to_le_bytes())
    }
    out.extend(header);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(data);
    fs::write(dir.join(output), out).unwrap();
}
#[test]
fn hidden_front_bias_and_nonuniform_parent() {
    let dir = fixture("parent");
    let job = example();
    let mut source = job[..6].to_vec();
    // Bias two *front* stations in opposite directions. Rear and remaining
    // stations stay on the true boundary and are locked in the next process.
    source.extend([
        json!({"op":"set_positions","world_mm":{"0":[lattice::d(-58875,3),lattice::d(3675,2),6],"2":[lattice::d(63125,3),lattice::d(-17125,3),6]}}),
        json!({"op":"save","path":"bias.mgb"}),
    ]);
    run(&dir, &source, true);
    rewrite_doc(&dir, "bias.mgb", "parent.mgb", |doc, bin| {
        doc["nodes"].as_array_mut().unwrap().push(
            json!({"matrix":[lattice::d(0,0),lattice::d(2,0),lattice::d(0,0),lattice::d(0,0),lattice::d(-5,1),lattice::d(0,0),lattice::d(0,0),lattice::d(0,0),lattice::d(0,0),lattice::d(0,0),lattice::d(2,0),lattice::d(0,0),lattice::d(0,0),lattice::d(0,0),lattice::d(0,0),lattice::d(1,0)],"children":[0]}),
        );
        doc["scenes"][0]["nodes"] = json!([1]);
        let id = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
            .as_u64()
            .unwrap() as usize;
        let view = doc["accessors"][id]["bufferView"].as_u64().unwrap() as usize;
        let start = doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
        let mut points = Vec::new();
        for bytes in bin[start..start + 8 * 96].as_chunks_mut::<96>().0 {
            let [x, y, z]: [D; 3] = std::array::from_fn(|i| D::read(&bytes[i * 32..(i + 1) * 32]));
            let v = [
                lattice::d(5, 1) * y,
                lattice::d(-2, 0) * x,
                lattice::d(5, 1) * z,
            ];
            bytes.copy_from_slice(&fixed_bytes(&v));
            points.push(v);
        }
        let [min, max] = mgb::bounds(&points);
        doc["accessors"][id]["min"] = json!(min);
        doc["accessors"][id]["max"] = json!(max);
    });
    let mut a = vec![json!({"op":"open","path":"parent.mgb"})];
    a.extend_from_slice(&job[..4]);
    a.extend([json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}),json!({"op":"region","key":key(),"vertices":[0,2],"lock_boundary":false})]);
    a.extend_from_slice(&job[7..]);
    let r = run(&dir, &a, true);
    let changed = &r[9]["iterations"][0]["stored"];
    assert_eq!(changed.as_object().unwrap().len(), 2);
    assert!(r[8]["max_lower_px"].measured() > lattice::d(59, 1));
    for (i, dx) in [("0", lattice::d(3, 0)), ("2", lattice::d(-3, 0))] {
        close(
            changed[i]["to_mm"][0].measured() - changed[i]["from_mm"][0].measured(),
            dx,
            lattice::d(1, 5),
        )
    }
    let all = query((0..8).collect());
    let b = run(
        &dir,
        &[
            a[0].clone(),
            all.clone(),
            json!({"op":"open","path":"verified.mgb"}),
            all,
        ],
        true,
    );
    for i in [1, 3, 4, 5, 6, 7] {
        assert_eq!(
            b[1]["vertices"][i]["local_mm"],
            b[3]["vertices"][i]["local_mm"]
        )
    }
    assert_eq!(r[12]["verified"], true)
}

fn indexed(dir: &std::path::Path, path: &str, points: &[[D; 3]], faces: &[[u32; 3]]) {
    let mut data = fixed_bytes(
        &points
            .iter()
            .flatten()
            .map(|x| *x / lattice::d(1000, 0))
            .collect::<Vec<_>>(),
    );
    let end = data.len();
    let [min, max] = mgb::bounds(points).map(|p| p.map(|v| v / lattice::d(1000, 0)));
    data.extend(faces.iter().flatten().flat_map(|v| v.to_le_bytes()));
    let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"name":"panel"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"indices":1}]}],"accessors":[{"bufferView":0,"componentType":0x4d51,"count":points.len(),"type":"VEC3","min":min,"max":max},{"bufferView":1,"componentType":5125,"count":3*faces.len(),"type":"SCALAR"}],"bufferViews":[{"buffer":0,"byteLength":end},{"buffer":0,"byteOffset":end,"byteLength":data.len()-end}],"buffers":[{"byteLength":data.len()}]});
    doc["asset"]["format"] = json!("mandrel-binary-1");
    lattice::header(&mut doc);
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for n in [
        1,
        28 + header.len() as u32 + data.len() as u32,
        header.len() as u32,
        0x4e4f534a,
    ] {
        out.extend(n.to_le_bytes())
    }
    out.extend(header);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(data);
    fs::write(dir.join(path), out).unwrap()
}
fn opened(file: &str) -> Vec<Value> {
    vec![
        json!({"op":"open","path":file}),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
    ]
}
#[test]
fn repair_matrix() {
    let dir = fixture("defects");
    seam_asset(&dir);
    let p = [
        [lattice::d(0, 0), lattice::d(0, 0), lattice::d(0, 0)],
        [lattice::d(40, 0), lattice::d(0, 0), lattice::d(0, 0)],
        [lattice::d(40, 0), lattice::d(24, 0), lattice::d(0, 0)],
        [lattice::d(0, 0), lattice::d(24, 0), lattice::d(0, 0)],
    ];
    indexed(&dir, "flip.mgb", &p, &[[0, 1, 2], [0, 3, 2]]);
    indexed(
        &dir,
        "fan.mgb",
        &[
            p[0],
            p[1],
            p[2],
            [lattice::d(-15, 0), lattice::d(0, 0), lattice::d(0, 0)],
            [lattice::d(0, 0), lattice::d(-15, 0), lattice::d(0, 0)],
        ],
        &[[0, 1, 2], [0, 3, 4]],
    );
    indexed(
        &dir,
        "flat.mgb",
        &[
            p[0],
            p[1],
            [lattice::d(10, 0), lattice::d(0, 0), lattice::d(0, 0)],
            p[3],
        ],
        &[[0, 1, 2], [0, 2, 3]],
    );
    indexed(
        &dir,
        "dup.mgb",
        &[p[0], p[1], p[2], p[3], p[0]],
        &[[0, 1, 2], [4, 2, 3]],
    );
    indexed(
        &dir,
        "nonmanifold.mgb",
        &[
            p[0],
            p[1],
            p[2],
            p[3],
            [lattice::d(12, 0), lattice::d(12, 0), lattice::d(10, 0)],
        ],
        &[[0, 1, 2], [0, 2, 3], [0, 2, 4]],
    );
    indexed(
        &dir,
        "cross.mgb",
        &[
            p[0],
            p[1],
            p[2],
            [lattice::d(10, 0), lattice::d(2, 0), lattice::d(-5, 0)],
            [lattice::d(10, 0), lattice::d(2, 0), lattice::d(5, 0)],
            [lattice::d(25, 0), lattice::d(4, 0), lattice::d(5, 0)],
        ],
        &[[0, 1, 2], [3, 4, 5]],
    );
    // The order of the two coplanar cap triangles is not part of
    // the encoding. Exercise both the original oriented ring and face 0.
    let mut whole = prism();
    whole.push(json!({"op":"save","path":"whole.mgb"}));
    run(&dir, &whole, true);
    let ids = Asset::open(dir.join("whole.mgb")).indices();
    let cap = ids
        .as_chunks::<3>()
        .0
        .iter()
        .position(|face| matches!(face, [3, 2, 1] | [2, 1, 3] | [1, 3, 2]))
        .unwrap();
    for (path, id) in [("hole.mgb", cap), ("first.mgb", 0)] {
        let mut a = prism();
        a.push(mesh(json!({"kind":"delete_faces","faces":[id]})));
        a.push(json!({"op":"save","path":path}));
        run(&dir, &a, true);
    }
    for (name, index, bytes) in [
        (
            "weights",
            5,
            fixed_bytes(&[
                lattice::d(75, 2),
                lattice::d(0, 0),
                lattice::d(0, 0),
                lattice::d(0, 0),
            ]),
        ),
        ("uv", 1, fixed_bytes(&[lattice::d(4, 1), lattice::d(0, 0)])),
    ] {
        rewrite_doc(&dir, "seam.mgb", &format!("{name}.mgb"), |doc, data| {
            let start = doc["bufferViews"][index]["byteOffset"].as_u64().unwrap() as usize;
            data[start..start + bytes.len()].copy_from_slice(&bytes);
            doc["nodes"][1] = json!({});
        })
    }
    let inspect = json!({"op":"inspect_defects","key":key()});
    for (file, defect, action) in [
        ("flip", "flipped", json!({"kind":"flip_faces","faces":[1]})),
        (
            "dup",
            "coincident_pairs",
            json!({"kind":"weld","keep":0,"remove":4,"tolerance_mm":lattice::d(0,0)}),
        ),
        (
            "flat",
            "degenerate",
            json!({"kind":"repair_positions","world_mm":[[2,[40,24,0]]]}),
        ),
        (
            "nonmanifold",
            "nonmanifold",
            json!({"kind":"separate_edge","edge":[0,2],"faces":[2]}),
        ),
        (
            "cross",
            "self_hit",
            json!({"kind":"repair_positions","world_mm":[[3,[10,42,-5]],[4,[10,42,5]],[5,[25,44,5]]]}),
        ),
        (
            "fan",
            "nonmanifold",
            json!({"kind":"separate_fan","vertex":0,"faces":[1]}),
        ),
        ("hole", "boundary", json!({"kind":"fill","ring":[3,2,1]})),
        ("first", "boundary", json!({"kind":"fill","ring":&ids[..3]})),
        (
            "weights",
            "invalid_weights",
            json!({"kind":"repair_weights","vertices":[0]}),
        ),
        (
            "uv",
            "degenerate_uv",
            json!({"kind":"repair_uv","set":0,"values":[[0,[0,0]]]}),
        ),
    ] {
        let mut a = opened(&format!("{file}.mgb"));
        let path = format!("fixed-{file}.mgb");
        a.extend([
            inspect.clone(),
            json!({"op":"repair","defect":defect,"action":action}),
            json!({"op":"undo"}),
            inspect.clone(),
            json!({"op":"redo"}),
            inspect.clone(),
            json!({"op":"save","path":path}),
        ]);
        let r = run(&dir, &a, true);
        assert_eq!(r[3]["remaining"], 0, "{file}");
        assert_eq!(r[2], r[5]);
        assert_ne!(r[2][defect], r[7][defect]);
        let re = run(
            &dir,
            &[json!({"op":"open","path":path}), inspect.clone()],
            true,
        );
        assert_eq!(re[1][defect], r[7][defect]);
        a.truncate(4);
        a.insert(
            2,
            json!({"op":"region","key":key(),"vertices":[1],"fixed":[1],"lock_boundary":false}),
        );
        let e = run(&dir, &a, false);
        assert!(
            matches!(
                e["code"].as_str(),
                Some("constraint_conflict" | "invalid_studio")
            ),
            "{e}"
        );
    }
}
#[test]
fn merge_reduce_bridge() {
    let dir = fixture("boundary");
    let p = [
        [lattice::d(0, 0), lattice::d(0, 0), lattice::d(0, 0)],
        [lattice::d(50, 0), lattice::d(0, 0), lattice::d(0, 0)],
        [lattice::d(35, 0), lattice::d(30, 0), lattice::d(0, 0)],
        [lattice::d(0, 0), lattice::d(18, 0), lattice::d(0, 0)],
    ];
    indexed(
        &dir,
        "double.mgb",
        &[p[0], p[1], p[2], p[2], p[3], p[0]],
        &[[0, 1, 2], [5, 3, 4]],
    );
    indexed(
        &dir,
        "caps.mgb",
        &[
            p[0],
            p[1],
            p[2],
            [lattice::d(0, 0), lattice::d(0, 0), lattice::d(6, 0)],
            [lattice::d(50, 0), lattice::d(0, 0), lattice::d(6, 0)],
            [lattice::d(35, 0), lattice::d(30, 0), lattice::d(6, 0)],
        ],
        &[[0, 2, 1], [3, 4, 5]],
    );
    indexed(
        &dir,
        "disk.mgb",
        &[
            p[0],
            p[1],
            p[2],
            p[3],
            [lattice::d(21, 0), lattice::d(10, 0), lattice::d(0, 0)],
        ],
        &[[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
    );
    for (i, (name, action, n, f, chi)) in [
        (
            "double",
            json!({"kind":"merge_edges","first":[2,0],"second":[5,3],"tolerance_mm":lattice::d(0,0)}),
            4,
            2,
            1,
        ),
        (
            "caps",
            json!({"kind":"bridge","first":[0,1,2],"second":[3,4,5]}),
            6,
            8,
            2,
        ),
        (
            "disk",
            json!({"kind":"merge_faces","faces":[0,1,2,3]}),
            4,
            2,
            1,
        ),
        (
            "disk",
            json!({"kind":"dissolve_faces","faces":[0,1,2,3]}),
            4,
            2,
            1,
        ),
        (
            "disk",
            json!({"kind":"merge_vertices","keep":0,"remove":4}),
            4,
            2,
            1,
        ),
        (
            "disk",
            json!({"kind":"reduce","edge":[0,4],"max_error_mm":lattice::d(24,0)}),
            4,
            2,
            1,
        ),
        (
            "disk",
            json!({"kind":"delete_vertices","vertices":[0]}),
            4,
            2,
            1,
        ),
        ("disk", json!({"kind":"delete_edge","edge":[0,4]}), 4, 2, 1),
    ]
    .into_iter()
    .enumerate()
    {
        let mut a = opened(&format!("{name}.mgb"));
        let out = format!("case-{i}.mgb");
        a.extend([
            mesh(action),
            json!({"op":"undo"}),
            json!({"op":"redo"}),
            json!({"op":"save","path":out}),
        ]);
        let r = run(&dir, &a, true);
        let d = &r[2]["audit"];
        assert_eq!(d["vertices"], n);
        assert_eq!(d["faces"], f);
        assert_eq!(d["euler"], chi);
        assert_eq!(d["components"], 1);
        assert_eq!(d["boundary_loops"], if chi == 2 { 0 } else { 1 });
        let r2 = run(
            &dir,
            &[
                json!({"op":"open","path":out}),
                json!({"op":"inspect_defects","key":key()}),
            ],
            true,
        );
        assert_eq!(r2[1]["euler"], chi);
        assert_eq!(r2[1]["vertices"], n);
        assert_eq!(r2[1]["faces"], f)
    }
}

#[test]
fn explicit_shared_and_penetration() {
    let dir = fixture("shared");
    let mut a = prism();
    let q = json!({"op":"query","key":{"node":1,"primitive":0},"vertices":[0]});
    let inspect = json!({"op":"inspect_defects","key":key()});
    let apply = json!({"op":"node_edit","node":0,"action":{"kind":"apply_shared"}});
    a.extend([json!({"op":"node_edit","node":0,"action":{"kind":"copy","name":"twin","delta_mm":[7,4,2]}}),q.clone(),json!({"op":"modify_region","spec":{"mode":"part","key":key()}}),query((0..8).collect()),inspect.clone()]);
    let before = run(&dir, &a, true);
    assert_eq!(before[9]["penetration"].as_array().unwrap().len(), 1);
    let positions = before[8]["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut dest = p["world_mm"].clone();
            dest[0] = json!(dest[0].measured() - lattice::d(150, 0));
            json!([i, dest])
        })
        .collect::<Vec<_>>();
    let fix = json!({"op":"repair","defect":"penetration","action":{"kind":"repair_positions","world_mm":positions}});
    let mut blocked = a.clone();
    blocked.extend([json!({"op":"region","key":key(),"vertices":[0,1,2,3,4,5,6,7],"fixed":[0],"lock_boundary":false}),fix.clone()]);
    assert_eq!(run(&dir, &blocked, false)["code"], "constraint_conflict");
    a.extend([
        fix,
        q.clone(),
        inspect.clone(),
        json!({"op":"save","path":"isolated.mgb"}),
    ]);
    let isolated = run(&dir, &a, true);
    assert_eq!(isolated[6], isolated[11]);
    assert_eq!(isolated[12]["penetration"], json!([]));
    a.truncate(10);
    a.extend([
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[3,0,0]}}),
        q.clone(),
        apply,
        q.clone(),
        json!({"op":"undo"}),
        q.clone(),
        json!({"op":"redo"}),
        json!({"op":"save","path":"shared.mgb"}),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[11], r[6]);
    assert_eq!(r[15], r[6]);
    assert_eq!(r[12]["affected"], json!([0, 1]));
    let x = |v: &Value| v["vertices"][0]["world_mm"][0].measured();
    close(x(&r[13]) - x(&r[6]), lattice::d(3, 0), lattice::d(1, 5));
    let re = run(&dir, &[json!({"op":"open","path":"shared.mgb"}), q], true);
    assert_eq!(re[1]["vertices"], r[13]["vertices"]);
    for file in ["shared.mgb", "isolated.mgb"] {
        let asset = Asset::open(dir.join(file));
        let ids = [0, 1].map(|node| asset.mesh_id(node));
        assert_eq!(ids[0] == ids[1], file == "shared.mgb");
    }
}

#[test]
fn mirrored_pose_before_save() {
    let dir = fixture("mirrored");
    seam_asset(&dir);
    let mut a = opened("seam.mgb");
    a.push(mesh(
        json!({"kind":"mirror","normal":[0,0,1],"offset_mm":lattice::d(5,1)}),
    ));
    let mut reopen = opened("mirror.mgb");
    for t in [lattice::d(0, 0), lattice::d(25, 2), lattice::d(75, 2)] {
        let q = json!({"op":"query","key":key(),"vertices":[0,1,2,3,4,5],"pose":{"animation":0,"time_s":t}});
        a.push(q.clone());
        reopen.push(q)
    }
    a.push(json!({"op":"save","path":"mirror.mgb"}));
    let r = run(&dir, &a, true);
    let b = run(&dir, &reopen, true);
    for i in 1..4 {
        assert_eq!(r[i + 2]["vertices"], b[i + 1]["vertices"]);
        close(
            b[i + 1]["vertices"][2]["world_mm"][2].measured(),
            lattice::d(-2, 0),
            lattice::d(1, 6),
        );
    }
    let file = Asset::open(dir.join("mirror.mgb"));
    assert!(
        file.attribute::<3>("NORMAL")
            .into_iter()
            .all(|n| n == [lattice::d(0, 0), lattice::d(0, 0), lattice::d(-1, 0)])
    );
    assert!(
        file.attribute::<4>("TANGENT")
            .into_iter()
            .all(|t| t[3] == lattice::d(-1, 0))
    );
    assert_eq!(&file.indices()[..3], &[0, 2, 1]);
}

#[test]
fn solve_modes_and_resource_limits() {
    for (i, spec) in [
        json!({"rigid":[[0,1,2,3,4,5,6,7]]}),
        json!({"soft_weight":lattice::d(1,0)}),
        json!({"plane":[0,0,1,6],"depth_mode":"fixed_plane"}),
        json!({"max_vertices":7}),
        json!({"time_budget_ms":0}),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = fixture(&format!("mode{i}"));
        let mut a = example();
        a[9]["spec"]
            .as_object_mut()
            .unwrap()
            .extend(spec.as_object().unwrap().clone());
        let r = run(&dir, &a, i < 3);
        if i < 3 {
            assert_eq!(r[12]["verified"], true);
            let steps = r[9]["iterations"].as_array().unwrap();
            assert_eq!(steps.len(), if i == 1 { 4 } else { 1 });
            for s in steps {
                assert!(s["before_px"].measured() > s["after_px"].measured())
            }
        } else {
            assert_eq!(r["code"], "alignment_budget_exhausted");
            assert!(!dir.join("expected.json").exists());
            assert!(!dir.join("verification.json").exists())
        }
    }
}

#[test]
fn native_indexed_patch_reload() {
    let dir = fixture("indexed");
    let doc = json!({"materials":[{"id":"base","color":[89,105,135]}],"parts":[{"part_id":"body","material":"base","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]}}]});
    fs::write(dir.join("native.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let inspect = json!({"op":"inspect_defects","key":key()});
    let a = [
        json!({"op":"native_open","path":"native.json"}),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
        mesh(json!({"kind":"split_edge","edge":[2,3],"t":lattice::d(25,2)})),
        query(vec![8]),
        json!({"op":"native_save","path":"split.json"}),
    ];
    let r = run(&dir, &a, true);
    let re = run(
        &dir,
        &[
            json!({"op":"native_open","path":"split.json"}),
            inspect,
            a[1].clone(),
            query(vec![8]),
            json!({"op":"native_query"}),
        ],
        true,
    );
    assert_eq!(re[1]["euler"], 2);
    assert_eq!(re[1]["faces"], 14);
    assert_eq!(re[1]["vertices"], 9);
    assert_eq!(re[3]["vertices"], r[3]["vertices"]);
    assert_eq!(re[4]["ops"][0]["type"], "indexed_patch");
    assert_eq!(re[4]["parts"], doc["parts"]);
}

#[test]
fn spline_ellipse_and_anchor_history() {
    let dir = fixture("splines");
    let mut a = example()[..2].to_vec();
    let draw = |id, closed, curve: Value| json!({"op":"redline_draw","reference":"front","id":id,"role":"section","part":"body","required":false,"closed":closed,"curve":curve});
    let mut line = draw_line("open", json!([[20, 20], [30, 15], [55, 20], [60, 40]]));
    line["anchors"] = json!([0, 1, 3]);
    a.extend([draw("ellipse",true,json!({"kind":"ellipse","center":[140,100],"radii":[40,22],"start_deg":0,"sweep_deg":360})),
 draw("spline",false,json!({"kind":"b_spline","controls":[[15,33],[30,63],[45,33],[60,63],[75,33]]})),line,
 edit("open",json!({"kind":"split","index":1,"new_id":"tail"})),json!({"op":"redline_query"}),
 edit("open",json!({"kind":"merge","other":"tail"})),edit("open",json!({"kind":"reverse"})),edit("open",json!({"kind":"close","closed":true})),json!({"op":"redline_lock","ids":["open","spline","ellipse"]}),json!({"op":"redline_query","path":"original.json","svg":"original.svg"})]);
    let r = run(&dir, &a, true);
    assert_eq!(r[6]["lines"]["open"]["anchors"], json!([0, 1]));
    assert_eq!(r[6]["lines"]["tail"]["anchors"], json!([0, 2]));
    assert_eq!(r[9]["line"]["anchors"], json!([0, 2, 3]));
    for p in r[2]["line"]["points_px"].as_array().unwrap() {
        close(
            ((p[0].measured() - lattice::d(140, 0)) / lattice::d(40, 0))
                .hypot((p[1].measured() - lattice::d(100, 0)) / lattice::d(22, 0)),
            lattice::d(1, 0),
            lattice::d(1, 13),
        );
    }
    let spline = r[3]["line"]["points_px"].as_array().unwrap();
    assert_eq!(spline[0], json!([30, 53]));
    assert_eq!(spline.last().unwrap(), &json!([60, 53]));
    let b = run(
        &dir,
        &[
            a[0].clone(),
            json!({"op":"redline_load","path":"original.json"}),
            json!({"op":"redline_query"}),
        ],
        true,
    );
    assert_eq!(r[11], b[2]);
}

#[test]
fn weighted_screen_and_cage() {
    let dir = fixture("weighted");
    let mut a = prism();
    let q = query((0..8).collect());
    let cam = a[1]["camera"].clone();
    let variants = [
        (
            json!({"kind":"screen","delta_px":[lattice::d(1,0),lattice::d(-5,1)]}),
            [lattice::d(5, 1), lattice::d(25, 2), lattice::d(0, 0)],
        ),
        (
            json!({"kind":"ray","distance_mm":lattice::d(5,1),"camera":cam}),
            [lattice::d(0, 0), lattice::d(0, 0), lattice::d(-5, 1)],
        ),
        (
            json!({"kind":"sections","axis":[0,0,1],"stations":[[-8,[0,0,0]],[8,[lattice::d(8,1),0,0]]]}),
            [lattice::d(7, 1), lattice::d(0, 0), lattice::d(0, 0)],
        ),
        (
            json!({"kind":"cage","min_mm":[-100,-100,-10],"max_mm":[100,100,10],"offsets_mm":[[0,0,0],[0,0,0],[0,0,0],[0,0,0],[1,0,0],[1,0,0],[1,0,0],[1,0,0]]}),
            [lattice::d(8, 1), lattice::d(0, 0), lattice::d(0, 0)],
        ),
    ];
    a.extend([json!({"op":"modify_region","spec":{"key":key(),"mode":"part","fixed":[3,4,5,6,7],"name":"cap"}}),q.clone()]);
    for (motion, expected) in variants {
        let mut commands = a.clone();
        commands.extend([
            json!({"op":"move","motion":motion,"weights":{"0":lattice::d(10,1),"1":lattice::d(5,1),"2":lattice::d(0,1)}}),
            q.clone(),
            json!({"op":"undo"}),
            q.clone(),
            json!({"op":"redo"}),
            q.clone(),
        ]);
        let r = run(&dir, &commands, true);
        assert_eq!(r[6], r[10]);
        assert_eq!(r[8], r[12]);
        for (i, w) in [
            lattice::d(1, 0),
            lattice::d(5, 1),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
        ]
        .into_iter()
        .enumerate()
        {
            for (k, amount) in expected.iter().enumerate() {
                let x = |n: usize| r[n]["vertices"][i]["world_mm"][k].measured();
                close(x(8) - x(6), w * *amount, lattice::d(1, 5))
            }
        }
    }
    a.extend([
        json!({"op":"region","key":key(),"vertices":[0],"lock_boundary":false}),
        json!({"op":"move","motion":{"kind":"pixel","point_px":[lattice::d(4925,2),lattice::d(475,1)]}}),
        q,
        json!({"op":"modify_region","spec":{"mode":"named","name":"cap","key":key()}}),
    ]);
    let r = run(&dir, &a, true);
    close(
        r[9]["vertices"][0]["world_mm"][0].measured(),
        lattice::d(-55375, 3),
        lattice::d(1, 5),
    );
    close(
        r[9]["vertices"][0]["world_mm"][1].measured(),
        lattice::d(3625, 2),
        lattice::d(1, 5),
    );
    assert_eq!(r[10]["editable"], json!([0, 1, 2]));
}

#[test]
fn native_template_material_and_hole() {
    let dir = fixture("templates");
    let doc = json!({"materials":[{"id":"steel","self_ao_only":true,"color":[90,86,75],"atlas":"sheet","graph":{"nodes":{"tint":{"op":"color","srgb":[30,70,120]}},"outputs":{"base_color":"tint"}}},{"id":"blue","color":[34,50,100],"atlas":"sheet"}],
 "bake":{"resolution":256,"seed":12,"ao_samples":1,"ao_radius":lattice::d(2,2),"edge_width":lattice::d(1,3)},
 "templates":{"boss":[{"part_id":"boss","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(25,3)]},"material":"steel"}]},
 "instances":[{"id":"left","template":"boss","share_mesh":true,"translate":[0,0,0]},{"id":"right","template":"boss","share_mesh":true,"translate":[lattice::d(1,1),0,0]}],
 "parts":[{"part_id":"seat","material":"steel","translate":[0,lattice::d(6,2),0],"shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]},
 "cuts":[{"id":"socket","datum":"top","at":[0,0],"segments":24,"tool":{"type":"bore","radius":lattice::d(2,3),"depth":lattice::d(1,2)},"min_wall":lattice::d(1,3)}]}]});
    fs::write(
        dir.join("structure.json"),
        serde_json::to_vec(&doc).unwrap(),
    )
    .unwrap();
    let mut a = vec![json!({"op":"native_open","path":"structure.json"})];
    let nodes = run(&dir, &a, true);
    let nodes = nodes[0]["catalog"]["nodes"].as_array().unwrap();
    let find = |s: &str| {
        nodes
            .iter()
            .position(|v| v["name"].as_str().unwrap().contains(s))
            .unwrap()
    };
    let left = find("left");
    let right = find("right");
    let seat = find("seat");
    let pt = |i: usize| json!({"op":"query","key":{"node":i,"primitive":0},"vertices":[0]});
    let edit = |p: &str, v: Value| json!({"op":"native_edit","changes":[{"pointer":p,"value":v}]});
    a.extend([
        pt(left),
        pt(right),
        edit("/templates/boss/0/shape/size/0", json!(lattice::d(6, 2))),
        pt(left),
        pt(right),
        edit("/instances/1/translate/0", json!(lattice::d(12, 2))),
        pt(left),
        pt(right),
        edit("/parts/0/cuts/0/tool/radius", json!(lattice::d(3, 3))),
        edit(
            "/parts/0/cuts/0/at",
            json!([lattice::d(2, 3), lattice::d(0, 0)]),
        ),
        edit("/materials/0/graph/nodes/tint/srgb", json!([20, 40, 90])),
        edit("/parts/0/material", json!("blue")),
        pt(seat),
        json!({"op":"native_save","path":"design.json"}),
    ]);
    let r = run(&dir, &a, true);
    let x = |i: usize| r[i]["vertices"][0]["world_mm"][0].measured();
    close(x(4) - x(1), lattice::d(-10, 0), lattice::d(1, 5));
    close(x(5) - x(2), lattice::d(-10, 0), lattice::d(1, 5));
    close(x(7), x(4), lattice::d(1, 6));
    close(x(8) - x(5), lattice::d(20, 0), lattice::d(1, 5));
    let q = json!({"op":"query","key":{"node":seat,"primitive":0},"vertices":(0..r[13]["count"].as_u64().unwrap()).collect::<Vec<_>>()});
    let re = run(
        &dir,
        &[
            json!({"op":"native_open","path":"design.json"}),
            q,
            json!({"op":"native_query"}),
            edit("/parts/0/cuts/0/tool/radius", json!(lattice::d(25, 4))),
        ],
        true,
    );
    let bore = re[1]["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| {
            let v = &p["local_mm"];
            ((v[0].measured() - lattice::d(2, 0)).hypot(v[2].measured()) - lattice::d(3, 0)).abs()
                < lattice::d(1, 5)
        })
        .count();
    assert!(bore >= 48, "{bore}");
    assert_eq!(
        re[2]["materials"][0]["graph"]["nodes"]["tint"]["srgb"],
        json!([20, 40, 90])
    );
    assert_eq!(re[2]["parts"][0]["material"], "blue");
    assert_eq!(re[3]["changes"][0]["before"], lattice::d(3, 3));
}

#[test]
fn real_frame_exchange_and_foreground_shell() {
    let dir = fixture("exchange");
    let base = example();
    let mut a = base[..8].to_vec();
    a[6]["motion"]["delta_mm"] = json!([lattice::d(2, 1), lattice::d(0, 0), lattice::d(0, 0)]);
    a.push(base[12].clone());
    let good = run(&dir, &a, true);
    let mut b = a.clone();
    b[6]["motion"]["delta_mm"] = json!([lattice::d(-2, 1), lattice::d(0, 0), lattice::d(0, 0)]);
    b[7]["path"] = json!("second.json");
    b[8] = json!({"op":"save_verified","contract":"second.json","path":"second.mgb","report":"second-report.json"});
    let other = run(&dir, &b, true);
    let mut bad = good[8].clone();
    let frame = &other[8]["reload"]["render"];
    assert_ne!(
        bad["reload"]["render"]["readback_fingerprint"],
        frame["readback_fingerprint"]
    );
    bad["reload"]["render"] = frame.clone();
    bad["before_save"]["render"] = frame.clone();
    fs::write(
        dir.join("exchange.json"),
        serde_json::to_vec_pretty(&bad).unwrap(),
    )
    .unwrap();
    let verify = json!({"op":"verify_artifact","contract":"expected.json","path":"verified.mgb","report":"exchange.json"});
    let e = run(&dir, &[verify], false);
    assert_eq!(e["code"], "post_save_mismatch");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("recomputed candidate")
    );
    rewrite_doc(&dir, "verified.mgb", "shell.mgb", |doc, _| {
        doc["nodes"].as_array_mut().unwrap().push(
            json!({"mesh":0,"name":"shell","scale":[lattice::d(1,0),lattice::d(1,0),lattice::d(1,3)],"translation":[lattice::d(0,0),lattice::d(0,0),lattice::d(602,5)]}),
        );
        doc["scenes"][0]["nodes"] = json!([0, 1]);
    });
    let inspect = run(
        &dir,
        &[
            json!({"op":"open","path":"shell.mgb"}),
            json!({"op":"review","spec":{"camera":base[1]["camera"],"size":[320,240],"adapter":"hardware","keys":[key(),{"node":1,"primitive":0}],"sheet":"shell.png"}}),
        ],
        true,
    );
    assert_eq!(inspect[0]["nodes"].as_array().unwrap().len(), 2);
    let e = run(
        &dir,
        &[json!({"op":"verify_artifact","contract":"expected.json","path":"shell.mgb"})],
        false,
    );
    assert_eq!(e["code"], "post_save_mismatch");
    assert!(e["message"].as_str().unwrap().contains("scene"));
    assert_eq!(
        fs::read(dir.join("verification.json")).unwrap(),
        serde_json::to_vec_pretty(&good[8]).unwrap()
    );
}

#[test]
fn permutation_and_orientation() {
    let dir = fixture("permutation");
    let job = example();
    let mut a = prism();
    a.push(json!({"op":"save","path":"source.mgb"}));
    run(&dir, &a, true);
    let file = Asset::open(dir.join("source.mgb"));
    let pts = file.attribute::<3>("POSITION");
    let ids = file.indices();
    let map = [5, 3, 1, 7, 0, 4, 6, 2];
    let mut xyz = [[lattice::d(0, 0); 3]; 8];
    for (i, p) in pts.iter().enumerate() {
        xyz[map[i]] = p.map(|x| lattice::d(1000, 0) * x)
    }
    let faces = ids
        .as_chunks::<3>()
        .0
        .iter()
        .rev()
        .map(|f| [1, 2, 0].map(|i| map[f[i] as usize] as u32))
        .collect::<Vec<_>>();
    indexed(&dir, "reordered.mgb", &xyz, &faces);
    let mut task = vec![json!({"op":"open","path":"reordered.mgb"})];
    task.extend_from_slice(&job[..4]);
    task[3]["part"] = json!("panel");
    task.insert(4, edit("body.outer", json!({"kind":"reverse"})));
    task.extend([json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[7,1,3,5],"back":[2,6,4,0],"thickness_mm":12}),job[7].clone(),job[12].clone()]);
    let mut bad = task.clone();
    bad[6]["vertices"] = json!([7, 3, 1, 5]);
    let e = run(&dir, &bad, false);
    assert!(
        matches!(
            e["code"].as_str(),
            Some("binding_invalid" | "invalid_studio")
        ),
        "{e}"
    );
    assert!(!dir.join("expected.json").exists());
    let r = run(&dir, &task, true);
    assert_eq!(r[8]["verified"], true);
    assert!(r[8]["reload"]["max_upper_px"].measured() < lattice::d(1, 4));
}

#[test]
fn strict_mcp_and_recheck() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    let dir = fixture("channels");
    let a = example();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("mcp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |cmd: &[Value]| {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"studio","arguments":{"commands":cmd}}})).unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()["result"]["structuredContent"].clone()
    };
    let mut batches = vec![];
    for (k, v) in [
        ("bidirectional", json!(false)),
        ("visible_silhouette", json!(false)),
        ("verified", json!(true)),
        ("max_error_px", json!(lattice::d(6, 1))),
        ("keys", json!([])),
        ("revision", json!(0)),
    ] {
        let mut b = a[..8].to_vec();
        let mut op = a[9].clone();
        op["spec"][k] = v;
        b.push(op);
        batches.push(b);
    }
    let mut missing = a[..8].to_vec();
    missing[2]["required"] = json!(false);
    batches.push(missing);
    for batch in batches {
        let e = call(&batch);
        assert_eq!(e["error"]["code"], "invalid_studio", "{e}");
        assert!(
            e["error"]["message"]
                .as_str()
                .unwrap()
                .contains("operation")
        );
        let m = run(&dir, &batch, false);
        assert_eq!(e["error"], m);
        assert!(!dir.join("expected.json").exists());
    }
    let valid = call(&a);
    assert_eq!(valid["results"][12]["verified"], true);
    let report = fs::read(dir.join("verification.json")).unwrap();
    for field in [
        "verified",
        "keys",
        "limit_px",
        "revision",
        "bidirectional",
        "visible_silhouette",
    ] {
        let mut verify = json!({"op":"verify_artifact","contract":"expected.json","path":"verified.mgb","report":"verification.json"});
        verify[field] = json!(true);
        let e = call(&[verify.clone()]);
        assert_eq!(e["error"]["code"], "invalid_studio");
        assert_eq!(e["error"], run(&dir, &[verify], false));
        assert_eq!(fs::read(dir.join("verification.json")).unwrap(), report)
    }
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn interrupted_candidate_and_restart() {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let dir = fixture("interruption");
    let job = example();
    let mut commands = job[..6].to_vec();
    commands.extend([job[7].clone(), job[12].clone()]);
    let reference = fs::read(dir.join("fixture.png")).unwrap();
    fs::write(
        dir.join("transaction.json"),
        serde_json::to_vec(&commands).unwrap(),
    )
    .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .args(["studio", "transaction.json"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let start = Instant::now();
    loop {
        let staging = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .any(|p| p.is_dir() && p.join("candidate.mgb").exists());
        if staging {
            child.kill().unwrap();
            break;
        }
        assert!(
            child.try_wait().unwrap().is_none(),
            "publisher exited before interruption"
        );
        if start.elapsed() > Duration::from_secs(30) {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("no isolated candidate was created")
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!child.wait().unwrap().success());
    for file in ["verified.mgb", "verification.json", "expected.json"] {
        assert!(!dir.join(file).exists())
    }
    assert_eq!(fs::read(dir.join("fixture.png")).unwrap(), reference);
    let r = run(&dir, &commands, true);
    assert_eq!(r[7]["verified"], true);
    let mut second = commands;
    second[6]["path"] = json!("new-contract.json");
    second[7]["contract"] = json!("new-contract.json");
    second[7]["path"] = json!("new.mgb");
    second[7]["report"] = json!("occupied.json");
    fs::create_dir(dir.join("occupied.json")).unwrap();
    let old = fs::read(dir.join("verification.json")).unwrap();
    assert_eq!(run(&dir, &second, false)["code"], "io");
    assert_eq!(fs::read(dir.join("verification.json")).unwrap(), old);
    assert!(!dir.join("new.mgb").exists() && !dir.join("new-contract.json").exists());
}

#[test]
fn redline_to_edit_replay_on_both_carriers() {
    for native in [false, true] {
        let dir = fixture(if native { "native-bind" } else { "glb-bind" });
        let mut job = example();
        job[2]["points_px"] = json!([[120, 100], [200, 100], [200, 140], [120, 140]]);
        let mut a = if native {
            let doc = json!({"materials":[{"id":"base","color":[83,105,121]}],"parts":[{"part_id":"body","material":"base","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]}}]});
            fs::write(dir.join("part.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
            let mut a = vec![json!({"op":"native_open","path":"part.json"})];
            a.extend_from_slice(&job[..4]);
            a.push(json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[7,6,2,3],"back":[4,5,1,0],"thickness_mm":30}));
            a
        } else {
            let mut source = job[..5].to_vec();
            source.push(json!({"op":"save","path":"base.mgb"}));
            run(&dir, &source, true);
            let mut a = vec![json!({"op":"open","path":"base.mgb"})];
            a.extend_from_slice(&job[..4]);
            a.push(json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}));
            a
        };
        let q = query((0..8).collect());
        let m = json!({"op":"move","motion":{"kind":"screen","delta_px":[lattice::d(1,0),lattice::d(0,0)]}});
        a.extend([
            json!({"op":"modify_region","spec":{"mode":"binding","key":key(),"name":"body.outer"}}),
            q.clone(),
            json!({"op":"preview","command":m}),
            q.clone(),
            m.clone(),
            q.clone(),
            json!({"op":"undo"}),
            q.clone(),
            json!({"op":"redo"}),
            q.clone(),
            json!({"op":"session_save","path":"session.json"}),
        ]);
        let r = run(&dir, &a, true);
        assert_eq!(r[8]["committed"], false);
        assert_eq!(r[7], r[9]);
        assert_eq!(r[7], r[13]);
        assert_eq!(r[11], r[15]);
        assert_ne!(r[11], r[7]);
        let b = run(
            &dir,
            &[
                json!({"op":"session_load","path":"session.json"}),
                q.clone(),
                m,
                q,
                json!({"op":"redline_query"}),
            ],
            true,
        );
        assert_eq!(b[1], r[11]);
        assert_eq!(b[4]["lines"]["body.outer"]["locked"], true);
        for i in 0..8 {
            close(
                b[3]["vertices"][i]["world_mm"][0].measured()
                    - r[7]["vertices"][i]["world_mm"][0].measured(),
                lattice::d(1, 0),
                lattice::d(1, 5),
            );
        }
        let mut altered: Value =
            serde_json::from_slice(&fs::read(dir.join("session.json")).unwrap()).unwrap();
        altered["region"]["free"] = json!([]);
        fs::write(
            dir.join("altered.json"),
            serde_json::to_vec(&altered).unwrap(),
        )
        .unwrap();
        assert_eq!(
            run(
                &dir,
                &[json!({"op":"session_load","path":"altered.json"})],
                false
            )["code"],
            "invalid_studio"
        )
    }
}

#[test]
fn locked_pair_and_split_limit() {
    let dir = fixture("limited");
    let mut a = example()[..6].to_vec();
    a[2]["points_px"] = json!([[40, 40], [240, 40], [240, 190], [40, 190]]);
    a[5]["fixed"] = json!([0, 1, 2, 3, 4, 5, 6, 7]);
    let mut template = example();
    template[9]["spec"]["max_splits"] = json!(0);
    a.extend([json!({"op":"redline_unlock","ids":["body.outer"]}),edit("body.outer",json!({"kind":"arc","segment":0,"sagitta_px":lattice::d(-75,2)})),template[3].clone(),json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}),template[7].clone(),template[9].clone(),template[12].clone()]);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "alignment_budget_exhausted");
    assert!(!dir.join("verified.mgb").exists());
    a[11]["spec"]["max_splits"] = json!(1);
    let r = run(&dir, &a, true);
    assert_eq!(r[12]["verified"], true);
    let mut bad: Value =
        serde_json::from_slice(&fs::read(dir.join("expected.json")).unwrap()).unwrap();
    bad["view"]["lines"]["body.outer"]["required"] = json!(false);
    fs::write(
        dir.join("weakened.json"),
        serde_json::to_vec_pretty(&bad).unwrap(),
    )
    .unwrap();
    let err = run(
        &dir,
        &[
            json!({"op":"verify_artifact","contract":"weakened.json","path":"verified.mgb","report":"verification.json"}),
        ],
        false,
    );
    assert_eq!(err["code"], "post_save_mismatch");
}

#[test]
fn native_profiles_slots_and_cage() {
    let dir = fixture("profiles");
    let shapes = [
        json!({"type":"sweep","section":{"type":"circle","radius":lattice::d(4,3),"wall":lattice::d(1,3),"segments":24},"up":[1,0,0],"bend_segments":6,"path":[{"at":[0,lattice::d(-25,3),0]},{"at":[0,0,0],"fillet":lattice::d(9,3)},{"at":[0,0,lattice::d(23,3)],"fillet":lattice::d(9,3)},{"at":[lattice::d(16,3),0,lattice::d(23,3)]}]}),
        json!({"type":"box","size":[lattice::d(4,2),lattice::d(8,3),lattice::d(3,2)]}),
        json!({"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)],"bevel":{"radius":lattice::d(2,3),"segments":4}}),
        json!({"type":"control_cage","positions":[[-1,-1,1],[1,-1,1],[1,1,1],[-1,1,1],[-1,-1,-1],[1,-1,-1],[1,1,-1],[-1,1,-1]],"faces":[[0,[0,1,2,3]],[1,[7,6,5,4]],[2,[1,5,6,2]],[3,[4,5,1,0]],[4,[3,2,6,7]],[5,[0,3,7,4]]],"levels":2}),
    ];
    for (i, shape) in shapes.into_iter().enumerate() {
        let mut doc = json!({"materials":[{"id":"plain","color":[85,95,105]}],"parts":[{"part_id":"blank","material":"plain","shape":shape}]});
        if i == 1 {
            doc["parts"][0]["cuts"] = json!([{"id":"slot","datum":"top","at":[0,0],"twist_deg":90,"segments":16,"tool":{"type":"slot","length":lattice::d(21,3),"width":lattice::d(4,3),"depth":lattice::d(5,3)},"min_wall":lattice::d(1,3)}])
        }
        fs::write(dir.join("base.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
        let open = json!({"op":"native_open","path":"base.json"});
        let n = run(&dir, &[open.clone(), query(vec![0])], true)[1]["count"]
            .as_u64()
            .unwrap() as usize;
        let q = query((0..n).collect());
        let changes = match i {
            0 => {
                json!([{"pointer":"/parts/0/shape/section/wall","value":lattice::d(15,4)},{"pointer":"/parts/0/shape/path/0/at/1","value":lattice::d(-3,2)}])
            }
            1 => json!([{"pointer":"/parts/0/cuts/0/tool/depth","value":lattice::d(4,3)}]),
            2 => json!([{"pointer":"/parts/0/shape/bevel/radius","value":lattice::d(3,3)}]),
            _ => json!([{"pointer":"/parts/0/shape/positions/0/0","value":lattice::d(-12,1)}]),
        };
        let op = json!({"op":"native_edit","changes":changes});
        let file = format!("edit{i}.json");
        let r = run(
            &dir,
            &[
                open,
                q.clone(),
                op,
                q.clone(),
                json!({"op":"undo"}),
                q.clone(),
                json!({"op":"redo"}),
                q.clone(),
                json!({"op":"native_save","path":file}),
            ],
            true,
        );
        assert_eq!(r[1], r[5]);
        assert_eq!(r[3], r[7]);
        assert_ne!(r[1], r[3]);
        let b = run(&dir, &[json!({"op":"native_open","path":file}), q], true);
        assert_eq!(r[3], b[1]);
        let points = |k: usize| {
            r[k]["vertices"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    Point::from(serde_json::from_value::<[D; 3]>(p["local_mm"].clone()).unwrap())
                })
                .collect::<Vec<_>>()
        };
        let v = points(3);
        match i {
            0 => {
                for radius in [lattice::d(25, 1), lattice::d(4, 0)] {
                    assert_eq!(
                        v.iter()
                            .filter(|p| (p.y + lattice::d(30, 0)).abs() < lattice::d(1, 5)
                                && (p.x.hypot(p.z) - radius).abs() < lattice::d(1, 5))
                            .count(),
                        24
                    )
                }
            }
            1 => assert!(v.iter().filter(|p| p.y.abs() < lattice::d(1, 5)).count() >= 16),
            2 => {
                let center = Point::new(lattice::d(17, 0), lattice::d(7, 0), lattice::d(12, 0));
                for p in v {
                    close(
                        (p.abs() - center).max(Point::ZERO).length(),
                        lattice::d(3, 0),
                        lattice::d(1, 5),
                    )
                }
            }
            _ => {
                assert_eq!(n, 98);
                let old = points(1);
                assert!(
                    v.iter()
                        .zip(&old)
                        .any(|(p, q)| p.x < q.x - lattice::d(1, 0))
                );
                assert!(
                    v.iter()
                        .zip(&old)
                        .all(|(p, q)| p.x <= q.x && p.y == q.y && p.z == q.z)
                )
            }
        }
    }
}

#[test]
fn frame_slide_and_local_normals() {
    let dir = fixture("slide");
    let mut a = prism();
    let q = query((0..8).collect());
    a.push(json!({"op":"modify_region","spec":{"mode":"vertex","key":key(),"vertices":[0]}}));
    a.push(q.clone());
    for motion in [
        json!({"kind":"offset","space":"camera","delta_mm":[lattice::d(25,2),lattice::d(5,1),lattice::d(7,1)]}),
        json!({"kind":"slide","towards":1,"factor":lattice::d(1,2)}),
        json!({"kind":"normal","distance_mm":lattice::d(375,3)}),
    ] {
        let mut b = a.clone();
        b.extend([
            json!({"op":"move","motion":motion}),
            q.clone(),
            json!({"op":"undo"}),
            q.clone(),
            json!({"op":"redo"}),
            q.clone(),
        ]);
        let r = run(&dir, &b, true);
        assert_eq!(r[6], r[10]);
        assert_eq!(r[8], r[12]);
        for i in 1..8 {
            assert_eq!(r[6]["vertices"][i], r[8]["vertices"][i])
        }
        let pt = |k: usize, i: usize| {
            Point::from(
                serde_json::from_value::<[D; 3]>(r[k]["vertices"][i]["world_mm"].clone()).unwrap(),
            )
        };
        let d = pt(8, 0) - pt(6, 0);
        match motion["kind"].as_str().unwrap() {
            "offset" => close(
                d.distance(Point::new(
                    lattice::d(25, 2),
                    lattice::d(-5, 1),
                    lattice::d(-7, 1),
                )),
                lattice::d(0, 0),
                lattice::d(1, 5),
            ),
            "slide" => close(
                d.distance(lattice::d(1, 2) * (pt(6, 1) - pt(6, 0))),
                lattice::d(0, 0),
                lattice::d(1, 5),
            ),
            _ => {
                close(d.length(), lattice::d(375, 3), lattice::d(1, 5));
                assert!(d.z > lattice::d(0, 0))
            }
        }
    }
}

#[test]
fn curvature_join_and_release() {
    let dir = fixture("continuity");
    indexed(
        &dir,
        "join.mgb",
        &[
            [lattice::d(0, 0), lattice::d(2, 0), lattice::d(0, 0)],
            [lattice::d(2, 0), lattice::d(0, 0), lattice::d(0, 0)],
            [lattice::d(4, 0), lattice::d(0, 0), lattice::d(0, 0)],
            [lattice::d(6, 0), lattice::d(0, 0), lattice::d(0, 0)],
            [lattice::d(8, 0), lattice::d(2, 0), lattice::d(0, 0)],
            [lattice::d(4, 0), lattice::d(6, 0), lattice::d(0, 0)],
        ],
        &[[0, 1, 5], [1, 2, 5], [2, 3, 5], [3, 4, 5]],
    );
    let mut a = opened("join.mgb");
    for (id, ids) in [
        ("tangent", json!([1, 2, 3])),
        ("curvature_continuity", json!([0, 1, 2, 3, 4])),
    ] {
        a.push(json!({"op":"constrain","id":id,"rule":{"key":key(),"vertices":ids,"tolerance":lattice::d(1,6),"condition":{"kind":id}}}));
    }
    let change = json!({"op":"set_positions","world_mm":{"4":[8,lattice::d(25,1),0]}});
    let mut fail = a.clone();
    fail.push(change.clone());
    let e = run(&dir, &fail, false);
    assert_eq!(e["code"], "constraint_conflict");
    assert_eq!(e["part_id"], "curvature_continuity");
    a.extend([
        json!({"op":"release_constraint","id":"curvature_continuity"}),
        change,
        query(vec![4]),
    ]);
    let r = run(&dir, &a, true);
    close(
        r[6]["vertices"][0]["world_mm"][1].measured(),
        lattice::d(25, 1),
        lattice::d(1, 5),
    )
}

#[test]
fn adjacent_feature_identities() {
    let dir = draw("seams", |x, y| {
        (40 * 8..200 * 8).contains(&y)
            && ((30 * 80..1599 * 8).contains(&(x * 10)) || (1601 * 8..290 * 80).contains(&(x * 10)))
    });
    let job = example();
    let mut a = job[..5].to_vec();
    a[2]["points_px"] = json!([
        [30, 40],
        [lattice::d(1599, 1), 40],
        [lattice::d(1599, 1), 200],
        [30, 200]
    ]);
    let other = json!({"node":1,"primitive":0});
    a.extend([json!({"op":"redline_draw","reference":"front","part":"right","role":"outer","id":"right.edge","closed":true,"required":true,"points_px":[[lattice::d(1601,1),40],[290,40],[290,200],[lattice::d(1601,1),200]]}),json!({"op":"redline_lock","ids":["right.edge"]}),json!({"op":"blockout","method":"extrude","outer":"right.edge","part":"right","thickness_mm":12,"bind":true})]);
    for (id, part, x, k, ids) in [
        ("gap.a", "body", lattice::d(1599, 1), key(), json!([1, 2])),
        (
            "gap.b",
            "right",
            lattice::d(1601, 1),
            other.clone(),
            json!([0, 3]),
        ),
    ] {
        a.extend([json!({"op":"redline_draw","reference":"front","part":part,"role":"seam","id":id,"required":true,"closed":false,"points_px":[[x,40],[x,200]]}),json!({"op":"redline_lock","ids":[id]}),json!({"op":"bind_curve","id":id,"key":k,"vertices":ids})])
    }
    a.extend([job[7].clone(), job[12].clone()]);
    let mut bad = a.clone();
    bad.swap(10, 13);
    bad[10]["id"] = json!("gap.a");
    bad[13]["id"] = json!("gap.b");
    // Both assignments must follow declaration and locking.
    bad[10]["key"] = other;
    bad[10]["vertices"] = json!([0, 3]);
    let e = run(&dir, &bad, false);
    assert_eq!(e["code"], "binding_invalid");
    assert_eq!(e["part_id"], "gap.a");
    assert!(!dir.join("expected.json").exists());
    let mut twice = a.clone();
    twice[11]["part"] = json!("body");
    twice[13]["key"] = key();
    twice[13]["vertices"] = json!([2, 1]);
    let e = run(&dir, &twice, false);
    assert_eq!(e["code"], "binding_invalid");
    assert_eq!(e["part_id"], "gap.b");
    let r = run(&dir, &a, true);
    let curves = r[15]["reload"]["curves"].as_array().unwrap();
    assert_eq!(curves.len(), 4);
    assert!(
        curves
            .iter()
            .all(|c| c["upper_px"].measured() < lattice::d(1, 4))
    );
}

#[test]
fn replay_best_after_budget() {
    let dir = fixture("best");
    let mut job = example();
    job[9]["spec"]["max_step_px"] = json!(lattice::d(1, 0));
    job[9]["spec"]["max_iterations"] = json!(2);
    let mut a = job[..8].to_vec();
    a.push(job[9].clone());
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "alignment_budget_exhausted");
    assert!(!dir.join("expected.json").exists());
    let rec = &e["details"]["recovery"];
    assert_eq!(rec["status"], "draft");
    assert_eq!(rec["verified"], false);
    let mut b = job[..8].to_vec();
    b.extend_from_slice(rec["commands"].as_array().unwrap());
    b.extend([
        json!({"op":"compare","reference":"front"}),
        json!({"op":"session_save","path":"continue.json"}),
    ]);
    let r = run(&dir, &b, true);
    assert_eq!(rec["commands"].as_array().unwrap().len(), 2);
    for i in 0..2 {
        assert_eq!(r[8 + i]["iterations"][0]["revision"], rec["revisions"][i]);
    }
    assert_eq!(r[10]["max_upper_px"], e["details"]["after"]["max_upper_px"]);
    assert_eq!(r[10]["status"], "fail");
    job[9]["spec"]["max_iterations"] = json!(8);
    let result = run(
        &dir,
        &[
            json!({"op":"session_load","path":"continue.json"}),
            job[9].clone(),
            job[12].clone(),
        ],
        true,
    );
    assert_eq!(result[2]["verified"], true);
    assert_eq!(result[1]["before"]["max_upper_px"], r[10]["max_upper_px"]);
}

#[test]
fn native_select_and_topology() {
    let dir = fixture("native-select");
    let mut doc = json!({"materials":[{"id":"m","color":[92,86,85]}],"parts":[{"part_id":"block","material":"m","shape":{"type":"box","size":[2,2,2]}}],"ops":[]});
    fs::write(dir.join("original.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    for (i, selector) in [
        json!({"faces":[8,9]}),
        json!({"cone":[[0,0,1],1]}),
        json!({"sphere":[[0,0,1],lattice::d(6,1)]}),
        json!({"bounds":[[-1,-1,lattice::d(99,2)],[1,1,lattice::d(101,2)]]}),
        json!({"tag":4}),
    ]
    .into_iter()
    .enumerate()
    {
        for kind in ["extrude_faces", "inset_faces"] {
            let mut op =
                json!({"type":"topo_edit","operator":kind,"part_id":"block","select":selector});
            if kind == "extrude_faces" {
                op["distance"] = json!(lattice::d(125, 3))
            } else {
                op["factor"] = json!(lattice::d(25, 2))
            }
            let name = format!("{kind}-{i}.json");
            let q = query((0..12).collect());
            let a = [
                json!({"op":"native_open","path":"original.json"}),
                json!({"op":"native_edit","changes":[{"pointer":"/ops","value":[op]}]}),
                q.clone(),
                json!({"op":"undo"}),
                query(vec![0]),
                json!({"op":"redo"}),
                q.clone(),
                json!({"op":"native_save","path":name}),
            ];
            let r = run(&dir, &a, true);
            assert_eq!(r[2]["triangles"], 20);
            assert_eq!(r[4]["triangles"], 12);
            assert_eq!(r[2], r[6]);
            let b = run(&dir, &[json!({"op":"native_open","path":name}), q], true);
            assert_eq!(r[2], b[1]);
            for j in 8..12 {
                let p = &b[1]["vertices"][j]["world_mm"];
                let side = if kind == "extrude_faces" {
                    lattice::d(1000, 0)
                } else {
                    lattice::d(750, 0)
                };
                let h = if kind == "extrude_faces" {
                    lattice::d(1125, 0)
                } else {
                    lattice::d(1000, 0)
                };
                close(p[2].measured(), h, lattice::d(1, 4));
                close(p[0].measured().abs(), side, lattice::d(1, 4))
            }
        }
    }
    doc["ops"] = json!([{"part_id":"block","type":"topo_edit","operator":"bevel_edges","edges":[[0,1]],"width":lattice::d(1,1)}]);
    fs::write(dir.join("bevel.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let r = run(
        &dir,
        &[
            json!({"op":"native_open","path":"bevel.json"}),
            query(vec![0]),
            json!({"op":"native_edit","changes":[{"pointer":"/ops/0/width","value":lattice::d(8,2)}]}),
            query(vec![0]),
        ],
        true,
    );
    assert!(r[1]["triangles"].as_u64().unwrap() > 12);
    assert_eq!(r[1]["triangles"], r[3]["triangles"]);
}

#[test]
fn clearance_backtracking_global_recheck() {
    let dir = draw("backtrack", |x, y| {
        (40 * 8..200 * 8).contains(&y)
            && ((20 * 8..100 * 8).contains(&x) || (145 * 8..260 * 8).contains(&x))
    });
    let job = example();
    let mut a = job[..5].to_vec();
    a[2]["points_px"] = json!([[20, 40], [100, 40], [100, 200], [20, 200]]);
    let other = json!({"node":1,"primitive":0});
    a.extend([json!({"op":"redline_draw","reference":"front","part":"tab","role":"outer","id":"tab.edge","closed":true,"required":true,"points_px":[[145,40],[260,40],[260,200],[145,200]]}),json!({"op":"redline_lock","ids":["tab.edge"]}),json!({"op":"blockout","method":"extrude","outer":"tab.edge","part":"tab","thickness_mm":12,"bind":true}),json!({"op":"modify_region","spec":{"mode":"part","key":other}}),json!({"op":"move","motion":{"kind":"translate","delta_mm":[lattice::d(2,0),0,0]}}),json!({"op":"constrain","id":"clearance","rule":{"key":key(),"vertices":[],"tolerance":lattice::d(1,5),"condition":{"kind":"gap","other":other,"min_mm":lattice::d(226,1)}}}),job[7].clone(),job[9].clone(),job[12].clone()]);
    let mut bad = a[..12].to_vec();
    bad.extend([
        job[5].clone(),
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[lattice::d(5,1),0,0]}}),
        job[11].clone(),
    ]);
    let e = run(&dir, &bad, false);
    assert_eq!(e["code"], "constraint_conflict");
    assert!(!dir.join("expected.json").exists());
    let r = run(&dir, &a, true);
    let solve = &r[12];
    assert_eq!(solve["before"]["curves"][0], r[13]["reload"]["curves"][0]);
    let steps = solve["iterations"].as_array().unwrap();
    assert!(steps.len() >= 3);
    for step in steps {
        assert!(step["attempt"].as_u64().unwrap() > 1);
        assert_eq!(step["rejected"][0]["code"], "constraint_conflict");
        assert_eq!(step["rejected"][0]["part_id"], "clearance");
        assert!(step["constraints"]["clearance"].measured() <= lattice::d(1, 5));
        let left = step["stored"]["0"]["to_mm"][0].measured();
        assert!(left + lattice::d(30, 0) >= lattice::d(226, 1) - lattice::d(1, 5));
    }
    assert_eq!(r[13]["verified"], true);
}
#[test]
fn exact_anchor_step_cap() {
    let dir = fixture("anchor-step");
    let mut a = example();
    a[2]["anchors"] = json!([0]);
    a[6]["motion"]["delta_mm"] = json!([lattice::d(1625, 3), lattice::d(0, 0), lattice::d(0, 0)]);
    a[9]["spec"]["max_step_px"] = json!(lattice::d(1, 0));
    let r = run(&dir, &a, true);
    let solve = &r[9];
    let err = &solve["before"]["curves"][0]["anchors"][0]["bounds_px"];
    close(err[0].measured(), lattice::d(325, 2), lattice::d(1, 5));
    let steps = solve["iterations"].as_array().unwrap();
    assert!(steps.len() >= 3);
    for s in steps {
        let row = &s["stored"]["0"];
        let p = |k: &str| Point::from(serde_json::from_value::<[D; 3]>(row[k].clone()).unwrap());
        let d = lattice::d(2, 0) * (p("to_mm") - p("from_mm")).truncate().length();
        assert!(d > lattice::d(0, 0) && d <= lattice::d(1, 0));
        assert!(s["step_upper_px"].measured() <= lattice::d(1, 0));
    }
    assert_eq!(r[12]["verified"], true);
}
#[test]
fn subpixel_hole_and_clipping() {
    let dir = draw("needle", |x, y| {
        (35 * 8..285 * 8).contains(&x)
            && (21 * 8..219 * 8).contains(&y)
            && !((817..818).contains(&x) && (90 * 8..150 * 8).contains(&y))
    });
    let job = example();
    let mut a = job[..3].to_vec();
    a[2]["points_px"] = json!([[35, 21], [285, 21], [285, 219], [35, 219]]);
    a.extend([json!({"op":"redline_draw","id":"slit","part":"body","role":"hole","closed":true,"required":true,"reference":"front","points_px":[[lattice::d(102125,3),90],[lattice::d(10225,2),90],[lattice::d(10225,2),150],[lattice::d(102125,3),150]]}),json!({"op":"redline_lock","ids":["body.outer","slit"]}),job[4].clone(),json!({"op":"modify_region","spec":{"mode":"part","key":key()}}),job[7].clone(),job[12].clone()]);
    let e = run(&dir, &a, false);
    assert_eq!(e["code"], "binding_invalid");
    assert!(e["message"].as_str().unwrap().contains("slit"));
    a[5]["holes"] = json!(["slit"]);
    let mut clipped = a[..8].to_vec();
    clipped.extend([
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[lattice::d(25,0),lattice::d(0,0),lattice::d(0,0)]}}),
        job[11].clone(),
    ]);
    let e = run(&dir, &clipped, false);
    assert_eq!(e["code"], "precision_unverified");
    assert!(
        e["details"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.get("clipped").is_some())
    );
    assert!(!dir.join("expected.json").exists());
    let r = run(&dir, &a, true);
    assert_eq!(r[8]["reload"]["curves"][1]["id"], "slit");
    assert_eq!(r[8]["verified"], true);
    let report = fs::read(dir.join("verification.json")).unwrap();
    let contract = fs::read(dir.join("expected.json")).unwrap();
    for field in [
        "remove",
        "required",
        "interval",
        "threshold",
        "camera",
        "revision",
    ] {
        let mut forged: Value = serde_json::from_slice(&contract).unwrap();
        let v = &mut forged["view"];
        match field {
            "remove" => {
                v["lines"].as_object_mut().unwrap().remove("slit");
            }
            "required" => v["lines"]["slit"]["required"] = json!(false),
            "interval" => v["lines"]["slit"]["interval"] = json!([]),
            "threshold" => forged["limit_px"] = json!(lattice::d(6, 1)),
            "camera" => v["camera"]["yaw_deg"] = json!(lattice::d(3, 0)),
            _ => v["lines"]["slit"]["revision"] = json!(100),
        }
        fs::write(
            dir.join("changed.json"),
            serde_json::to_vec_pretty(&forged).unwrap(),
        )
        .unwrap();
        let e = run(
            &dir,
            &[
                json!({"op":"verify_artifact","contract":"changed.json","path":"verified.mgb","report":"verification.json"}),
            ],
            false,
        );
        assert_eq!(e["code"], "post_save_mismatch");
        assert_eq!(fs::read(dir.join("verification.json")).unwrap(), report);
        assert_eq!(fs::read(dir.join("expected.json")).unwrap(), contract);
    }
}

#[test]
fn varied_single_view_inputs() {
    // Only the PNG and deliberately coarse coordinates are visible during tracing.
    for (i, seed) in [12071u32, 41011, 65521].into_iter().enumerate() {
        let name = format!("varied-{seed}");
        let dir = fixture(&name);
        let width = 337 + 2 * (seed % 17);
        let height = 227 + 2 * (seed % 9);
        let x = 30 + seed % 11;
        let y = 39 + seed % 7;
        let mut rgb = Vec::new();
        for v in 0..height {
            for u in 0..width {
                let on = (x..width - 36).contains(&u) && (y..height - 37).contains(&v);
                rgb.extend([if on { 225u8 } else { 11 }; 3]);
            }
        }
        let path = dir.join("fixture.png");
        let mut enc = png::Encoder::new(fs::File::create(&path).unwrap(), width, height);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        let mut job = example();
        job[1]["camera"]["principal_px"] = json!([
            integer(width) / lattice::d(2, 0),
            integer(height) / lattice::d(2, 0)
        ]);
        job[2]["op"] = json!("redline_trace");
        job[2]["search_px"] = json!(12);
        job[2]["points_px"] = json!([
            [35, 42],
            [width - 35, 42],
            [width - 35, height - 38],
            [35, height - 38]
        ]);
        let a = run(&dir, &job[..3], true);
        let truth = [
            [x, y],
            [width - 36, y],
            [width - 36, height - 37],
            [x, height - 37],
        ];
        for (j, p) in truth.iter().enumerate() {
            for (k, &v) in p.iter().enumerate() {
                close(
                    a[2]["line"]["points_px"][j][k].measured(),
                    integer(v),
                    lattice::d(1, 5),
                )
            }
        }
        let mut annotation = job[..3].to_vec();
        annotation.extend([edit("body.outer",json!({"kind":"set","index":0,"point":[integer(x)+lattice::d(125,3),integer(y)+lattice::d(25,2)]})),job[3].clone(),json!({"op":"image_coordinates","mapping":{"crop_px":[5,7],"scale":[lattice::d(5,1),lattice::d(8,1)],"dpi":144,"supersample":2,"center_px":[120,80],"radial":lattice::d(3,2)},"points_px":[[lattice::d(34125,3),lattice::d(4125,2)]],"inverse":false}),json!({"op":"redline_query","path":"annotation.json"})]);
        let annotated = run(&dir, &annotation, true);
        let reload = run(
            &dir,
            &[
                job[0].clone(),
                json!({"op":"redline_load","path":"annotation.json"}),
                json!({"op":"redline_query"}),
            ],
            true,
        );
        assert_eq!(annotated[6], reload[2]);
        assert_eq!(reload[2]["lines"]["body.outer"]["locked"], true);
        job[6]["motion"]["delta_mm"] = json!([
            lattice::d(15, 1) + integer(i) * lattice::d(25, 2),
            lattice::d(-1, 0),
            lattice::d(0, 0)
        ]);
        let mut fail = job[..8].to_vec();
        fail[5]["fixed"] = fail[5]["vertices"].clone();
        let locked = run(&dir, &fail, false);
        assert_eq!(locked["code"], "invalid_studio");
        assert!(
            locked["message"]
                .as_str()
                .unwrap()
                .contains("no unlocked interior vertices")
        );
        let region = fail[5].clone();
        fail[5] = job[5].clone();
        fail.insert(7, region);
        fail.push(job[9].clone());
        let e = run(&dir, &fail, false);
        assert_eq!(e["code"], "constraint_conflict");
        assert!(!dir.join("expected.json").exists());
        let r = run(&dir, &job, true);
        assert_eq!(r[12]["verified"], true);
        assert!(r[12]["reload"]["max_upper_px"].measured() < lattice::d(1, 4));
        assert_eq!(r[9]["iterations"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn restore_triangle_and_rebind_selection() {
    let dir = fixture("triangle");
    let mut a = prism();
    let first = run(
        &dir,
        &[
            a.clone(),
            vec![json!({"op":"query","key":key(),"faces":[0]})],
        ]
        .concat(),
        true,
    );
    let f = &first[5]["faces"]["0"];
    a.extend([mesh(json!({"kind":"delete_faces","faces":[0]})),mesh(json!({"kind":"add_face","vertices":f})),json!({"op":"undo"}),json!({"op":"redo"}),json!({"op":"modify_region","spec":{"key":key(),"mode":"edge","vertices":[0,1],"name":"rail"}}),json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),mesh(json!({"kind":"split_edge","edge":[0,1],"t":lattice::d(5,1)})),json!({"op":"modify_region","spec":{"key":key(),"mode":"named","name":"rail"}}),json!({"op":"save","path":"triangle.mgb"})]);
    let r = run(&dir, &a, true);
    assert_eq!(r[5]["audit"]["boundary_loops"], 1);
    assert_eq!(r[6]["audit"]["boundary_loops"], 0);
    assert_eq!(r[12]["selected"], json!([0, 1, 8]));
    assert_eq!(r[13]["verified"], false);
    let bad = run(
        &dir,
        &[
            json!({"op":"open","path":"triangle.mgb"}),
            json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
            mesh(json!({"kind":"add_face","vertices":f})),
            json!({"op":"save","path":"bad.mgb"}),
        ],
        false,
    );
    assert_eq!(bad["code"], "invalid_studio");
    assert!(!dir.join("bad.mgb").exists())
}

fn cli_result(dir: &std::path::Path, args: &[&str], expected: bool) -> Value {
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert_eq!(
        result.status.success(),
        expected,
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(if expected {
        &result.stdout
    } else {
        &result.stderr
    })
    .unwrap()
}
#[test]
fn optional_quality_and_unrestricted_export() {
    let dir = fixture("optional-quality");
    let mut model = json!({"grade":"character","materials":[{"id":"steel","color":[100,120,140]}],"parts":[{"part_id":"plate","material":"steel","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]}}],"bake":{"resolution":256,"seed":22,"ao_samples":1,"ao_radius":lattice::d(1,2),"edge_width":lattice::d(1,3)}});
    for grade in ["character", "production"] {
        model["grade"] = json!(grade);
        let path = format!("{grade}.json");
        fs::write(dir.join(&path), serde_json::to_vec(&model).unwrap()).unwrap();
        let inspect = cli_result(&dir, &["inspect", &path], true);
        assert_eq!(inspect["quality_status"], "not_checked");
        assert!(inspect.get("quality_gate").is_none());
        let e = cli_result(&dir, &["check", &path], false);
        assert_eq!(e["error"]["code"], "perfunctory_geometry");
        assert_eq!(e["error"]["part_id"], "plate");
        for ext in ["mgb", "mobj"] {
            let file = format!("{grade}.{ext}");
            let result = cli_result(&dir, &["export", &path, "-o", &file], true);
            assert_eq!(result["verified"], false);
            assert_eq!(result["quality_status"], "not_checked");
            assert_eq!(result["textures"], "not_baked");
            if ext == "mgb" {
                let g = Asset::open(dir.join(file));
                assert_eq!(g.doc["meshes"].as_array().unwrap().len(), 1);
                assert_eq!(g.images(), 0)
            } else {
                assert_eq!(
                    fs::read_to_string(dir.join(file))
                        .unwrap()
                        .lines()
                        .filter(|l| l.starts_with("f "))
                        .count(),
                    12
                )
            }
        }
        let scene = run(
            &dir,
            &[
                json!({"op":"native_open","path":path}),
                json!({"op":"native_save","path":format!("copy-{grade}.json")}),
            ],
            true,
        );
        assert_eq!(scene[1]["verified"], false);
    }
    for _ in 0..2 {
        let bake = cli_result(
            &dir,
            &["bake", "production.json", "--adapter", "hardware"],
            true,
        );
        assert_eq!(bake["quality_status"], "not_checked");
        assert!(bake.get("quality_gate").is_none());
    }
    let e = cli_result(
        &dir,
        &["check", "production.json", "--adapter", "hardware"],
        false,
    );
    assert_eq!(e["error"]["code"], "perfunctory_geometry");
    let output = cli_result(
        &dir,
        &["export", "production.json", "-o", "baked.mgb"],
        true,
    );
    assert_eq!(output["textures"], "baked");
    assert!(Asset::open(dir.join("baked.mgb")).images() >= 3);
    fs::write(dir.join("production.maps/normal.png"), b"corrupt").unwrap();
    let damaged = cli_result(
        &dir,
        &["export", "production.json", "-o", "invalid.mgb"],
        false,
    );
    assert_eq!(damaged["error"]["code"], "invalid_map");
    assert!(!dir.join("invalid.mgb").exists());
    let excluded = cli_result(
        &dir,
        &[
            "export",
            "production.json",
            "-o",
            "plain.mgb",
            "--without-maps",
        ],
        true,
    );
    assert_eq!(excluded["textures"], "excluded");
    assert_eq!(Asset::open(dir.join("plain.mgb")).images(), 0);
}

#[test]
fn independent_alignment_and_skills() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = fixture("skills");
    let skill = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .arg("skills")
        .output()
        .unwrap();
    assert!(skill.status.success());
    assert_eq!(
        skill.stdout,
        include_bytes!("../.agents/skills/mandrel/SKILL.md")
    );
    let job = example();
    let mut loose = job[..7].to_vec();
    loose.push(json!({"op":"save","path":"unchecked.mgb"}));
    let saved = run(&dir, &loose, true);
    assert_eq!(saved[7]["verified"], false);
    assert!(!dir.join("expected.json").exists());
    let mut checked = job[..8].to_vec();
    checked.push(job[9].clone());
    checked.push(json!({"op":"save","path":"pass.mgb"}));
    assert_eq!(run(&dir, &checked, true)[9]["verified"], false);
    let data = fs::read(dir.join("unchecked.mgb")).unwrap();
    let fail = cli_result(
        &dir,
        &["check-alignment", "expected.json", "unchecked.mgb"],
        false,
    );
    assert_eq!(fail["error"]["code"], "precision_unverified");
    assert_eq!(fail["error"]["details"]["status"], "fail");
    assert_eq!(fs::read(dir.join("unchecked.mgb")).unwrap(), data);
    let pass = cli_result(
        &dir,
        &["check-alignment", "expected.json", "pass.mgb"],
        true,
    );
    assert_eq!(pass["status"], "pass");
    assert_eq!(pass["verified"], false);
    assert!(!dir.join("verification.json").exists());
    let project = json!({"grade":"character","materials":[{"id":"base","color":[80,95,92]}],"parts":[{"part_id":"body","material":"base","shape":{"type":"box","size":[lattice::d(4,2),lattice::d(2,2),lattice::d(3,2)]}}]});
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("mcp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(
        input,
        "{}",
        json!({"jsonrpc":"2.0","id":0,"method":"tools/list"})
    )
    .unwrap();
    for (i, (tool, args)) in [
        ("skills", json!({})),
        (
            "check_alignment",
            json!({"contract":"expected.json","path":"pass.mgb"}),
        ),
        ("new", json!({"path":"edit.json","project":project})),
        ("check", json!({"args":["--geometry-only"]})),
        ("export", json!({"args":["-o","regular.mgb"]})),
    ]
    .into_iter()
    .enumerate()
    {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","id":i+1,"method":"tools/call","params":{"name":tool,"arguments":args}})).unwrap()
    }
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let response = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["result"].clone())
        .collect::<Vec<_>>();
    assert_eq!(response.len(), 6);
    assert_eq!(
        response[1]["content"][0]["text"],
        response[1]["structuredContent"]["markdown"]
    );
    for name in ["skills", "check", "check_alignment", "export"] {
        assert!(
            response[0]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == name)
        )
    }
    assert_eq!(
        response[1]["structuredContent"]["markdown"],
        String::from_utf8(skill.stdout).unwrap()
    );
    assert_eq!(response[2]["structuredContent"], pass);
    assert_eq!(
        response[4]["structuredContent"]["error"]["code"], "perfunctory_geometry",
        "{response:?}"
    );
    assert_eq!(
        response[5]["structuredContent"]["quality_status"],
        "not_checked"
    );
    Asset::open(dir.join("regular.mgb"));
}
