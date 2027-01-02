use crate::legacy_numeric::Measure;
use crate::{error::Error, scene::Scene};
use serde_json::{Value, json};

fn parse(v: &Value) -> crate::error::Result<Scene> {
    Scene::parse(&serde_json::to_vec(v).unwrap())
}
fn failed(v: &Value, code: &str) -> Error {
    let e = parse(v).err().expect("expected rejection");
    assert_eq!(e.code, code, "{e:?}");
    assert!(e.part_id.is_some());
    e
}
fn stock(cuts: Value) -> Value {
    json!({"materials":[{"id":"alu","color":[81,98,162]}],
        "parts":[{"part_id":"stock","shape":{"type":"box","size":[10,4,8]},"material":"alu","cuts":cuts}]})
}
fn drill() -> Value {
    json!({"id":"hole","datum":"top","at":[1,0],"tool":{"type":"through_hole","radius":1},"segments":40,"min_wall":crate::exact::decimal(2,1)})
}

#[test]
fn cut_removes_actual_volume_and_opens_a_handle() {
    let mut v = stock(json!([drill()]));
    let a = parse(&v).unwrap().report();
    assert_eq!(a, parse(&v).unwrap().report());
    assert_eq!(a["total"]["euler_characteristic"], 0);
    use crate::fixed::*;
    let section = q(20) * (TAU / q(40)).sin();
    let volume =
        |m: &Value| serde_json::from_value::<Q>(m["total"]["signed_volume"].clone()).unwrap();
    assert!((volume(&a) - (q(320) - q(4) * section)).abs() < (q(1) / q(100000u128)));
    assert!(
        (serde_json::from_value::<Q>(a["machining"]["minimum_wall"].clone()).unwrap() - q(3)).abs()
            < (q(1) / q(1000000u128))
    );
    v["parts"][0]["cuts"][0]["entry_chamfer"] = json!((q(2) / q(10)));
    let b = parse(&v).unwrap().report();
    let extra = TWO
        * (q(2) / q(10))
        * section
        * (((q(12) / q(10)) * (q(12) / q(10)) + (q(12) / q(10)) + ONE) / q(3) - ONE);
    assert!((volume(&a) - volume(&b) - extra).abs() < (q(1) / q(100000u128)));
    assert_eq!(
        b["parts"][0]["anchors"]["hole.exit"]["origin"],
        json!([1, -2, 0])
    );
    assert_eq!(b["uv"]["overlap_ratio"], json!(0));
}

#[test]
fn attached_shoulder_follows_drilling_datum_and_depth() {
    let mut d = drill();
    d["tool"] = json!({"type":"counterbore","radius":1,"head_radius":crate::exact::decimal(15,1),"seat_depth":1});
    d["entry_chamfer"] = json!(crate::exact::decimal(15, 2));
    let mut v = stock(json!([d]));
    v["parts"].as_array_mut().unwrap().extend([
        json!({"part_id":"head","parent":"stock","material":"alu","shape":{"type":"cylinder","radius":crate::exact::decimal(14,1),"height":crate::exact::decimal(65,2),"segments":40},
        "attach":{"parent_anchor":"hole.seat","self_anchor":"bottom","gap":0}}),
        json!({"part_id":"pin","parent":"head","material":"alu","shape":{"type":"cylinder","radius":crate::exact::decimal(95,2),"height":4,"segments":40},
        "attach":{"parent_anchor":"bottom","self_anchor":"top","gap":0}})
    ]);
    v["assembly_tolerance"] = json!(crate::exact::decimal(1, 5));
    v["fits"] = json!([
        {"part":"stock","feature":"hole","shaft":"pin","min_clearance":crate::exact::decimal(49,3),"max_clearance":crate::exact::decimal(51,3),"min_engagement":crate::exact::decimal(15,1)},
        {"part":"stock","feature":"hole.head","shaft":"head","min_clearance":crate::exact::decimal(9,2),"min_engagement":crate::exact::decimal(55,2)}
    ]);
    use crate::fixed::*;
    for (x, depth) in [(ONE, ONE), (-TWO, (q(17) / q(10)))] {
        v["parts"][0]["cuts"][0]["at"] = json!([x, 0]);
        v["parts"][0]["cuts"][0]["tool"]["seat_depth"] = json!(depth);
        let s = parse(&v).unwrap();
        let head = &s.parts[1];
        assert!(
            head.world
                .transform_point3(head.anchors["bottom"].origin)
                .abs_diff_eq(V3::new(x, TWO - depth, ZERO), ONE / q(1_000_000))
        );
        assert_eq!(s.fits.len(), 2);
    }
    v["parts"][2]["attach"]["offset"] = json!([crate::exact::decimal(8, 2), 0, 0]);
    let e = failed(&v, "insertion_clearance");
    assert!(
        e.details.unwrap()["radial_clearance"]
            .fixed_value()
            .unwrap()
            < crate::fixed::ZERO
    );
    v["parts"][2]["attach"]["offset"] = json!([0, -6, 0]);
    failed(&v, "short_engagement");
}

#[test]
fn walls_include_opposed_blind_floors_side_breakout_and_cross_drilling() {
    let mut a = drill();
    let mut b = drill();
    b["id"] = json!("opposed");
    a["tool"] = json!({"type":"bore","radius":1,"depth":2});
    b["tool"] = json!({"type":"bore","radius":1,"depth":crate::exact::decimal(18,1)});
    b["datum"] = json!("bottom");
    a["min_wall"] = json!(crate::exact::decimal(21, 2));
    let err = failed(&stock(json!([a, b])), "thin_wall");
    assert_eq!(err.details.unwrap()["against"], "opposed");
    b["tool"]["depth"] = json!(crate::exact::decimal(24, 1));
    failed(&stock(json!([a, b])), "wall_breakthrough");
    a["at"] = json!([crate::exact::decimal(425, 2), 0]);
    failed(&stock(json!([a])), "wall_breakthrough");
    a["at"] = json!([crate::exact::decimal(39, 1), 0]);
    failed(&stock(json!([a])), "thin_wall");
    a["at"] = json!([0, 0]);
    a["tool"]["depth"] = json!(crate::exact::decimal(41, 1));
    failed(&stock(json!([a])), "wall_breakthrough");
    let mut side = drill();
    side["id"] = json!("side");
    side["datum"] = json!("+x");
    side["at"] = json!([0, 0]);
    failed(&stock(json!([drill(), side])), "wall_breakthrough");
    side["at"] = json!([0, crate::exact::decimal(25, 1)]);
    assert_eq!(
        parse(&stock(json!([drill(), side]))).unwrap().report()["total"]["euler_characteristic"],
        -2
    );
}

#[test]
fn sinks_slots_and_rounded_window_mill_the_same_bevelled_stock() {
    let mut v = stock(json!([
        {"id":"vent","datum":"top","at":[0,0],"tool":{"type":"pocket","size":[crate::exact::decimal(36,1),4],"corner_radius":crate::exact::decimal(4,1)},"segments":24,"entry_chamfer":crate::exact::decimal(1,1),"min_wall":crate::exact::decimal(1,1)},
        {"id":"relief","datum":"top","at":[crate::exact::decimal(-335,2),0],"tool":{"type":"slot","width":crate::exact::decimal(6,1),"length":4,"depth":crate::exact::decimal(15,1)},"twist_deg":74,"segments":24,"entry_chamfer":crate::exact::decimal(1,1),"min_wall":crate::exact::decimal(2,1)},
        {"id":"fix","datum":"top","at":[3,-2],"array":{"type":"linear","count":3,"step":[0,2]},
            "tool":{"type":"countersink","radius":crate::exact::decimal(4,1),"mouth_radius":crate::exact::decimal(8,1),"angle_deg":90},"segments":24,"exit_chamfer":crate::exact::decimal(6,2),"min_wall":crate::exact::decimal(2,1)}
    ]));
    v["parts"][0]["shape"]["bevel"] = json!({"radius":crate::exact::decimal(25,2),"segments":4});
    let s = parse(&v).unwrap().report();
    assert_eq!(s["total"]["euler_characteristic"], -6);
    assert_eq!(s["machining"]["feature_count"], 5);
    assert!(
        (s["parts"][0]["anchors"]["fix.02.seat"]["origin"][1]
            .fixed_value()
            .unwrap()
            - (crate::fixed::q(16) / crate::fixed::q(10)))
        .abs()
            < (crate::fixed::q(1) / crate::fixed::q(1000000u128))
    );
}

#[test]
fn circular_holes_dont_fill_a_rotary_bore_or_depend_on_stock_triangulation() {
    let mut d = drill();
    d["array"] = json!({"type":"circular","count":12,"start_deg":5});
    d["at"] = json!([4, 0]);
    d["tool"]["radius"] = json!(crate::exact::decimal(35, 2));
    d["entry_chamfer"] = json!(crate::exact::decimal(1, 1));
    let mut v = stock(json!([d]));
    v["parts"][0]["shape"] = json!({"type":"cylinder","radius":5,"height":crate::exact::decimal(12,1),"wall":2,"segments":96,"bevel":{"radius":crate::exact::decimal(8,2),"segments":3}});
    let s = parse(&v).unwrap();
    assert_eq!(s.report()["total"]["euler_characteristic"], -24);
    assert!(s.parts[0].anchors.contains_key("hole.11.exit"));
    v["parts"][0]["cuts"][0]["at"] = json!([1, 0]);
    failed(&v, "wall_breakthrough");
}
fn tube() -> Value {
    let mut v = stock(json!([]));
    v["parts"][0]["shape"] = json!({"type":"sweep","up":[1,0,0],"bend_segments":10,
        "path":[{"at":[0,0,0]},{"at":[0,3,0],"fillet":1},{"at":[0,3,4],"fillet":1},{"at":[4,3,4]}],
        "section":{"type":"circle","radius":crate::exact::decimal(25,2),"wall":crate::exact::decimal(8,2),"segments":32}});
    v
}
#[test]
fn transported_tube_ports_keep_tangents_without_world_up_flips() {
    let mut v = tube();
    let s = parse(&v).unwrap();
    let a = &s.parts[0].anchors;
    use crate::fixed::*;
    assert_eq!(a["start"].normal, -V3::Y);
    assert_eq!(a["end"].normal, V3::X);
    assert_eq!(a["end"].origin, V3::new(q(4), q(3), q(4)));
    assert!(a["end"].tangent.abs_diff_eq(-V3::Z, ONE / q(1_000_000)));
    let r = s.report();
    assert_eq!(r["total"]["euler_characteristic"], 0);
    let expected = (q(7) + PI)
        * PI
        * ((q(25) / q(100)) * (q(25) / q(100)) - (q(17) / q(100)) * (q(17) / q(100)));
    assert!(
        (s.parts[0].volume / expected - crate::fixed::ONE).abs()
            < crate::fixed::q(12) / crate::fixed::q(1000)
    );
    v["parts"][0]["shape"]["section"] =
        json!({"type":"rounded","size":[(q(4)/q(10)),MID],"radius":(q(6)/q(100)),"segments":4});
    assert_eq!(
        parse(&v).unwrap().report()["total"]["euler_characteristic"],
        2
    );
}
#[test]
fn sweep_rejects_pinches_overruns_invalid_frames_and_nonlocal_crossings() {
    let mut v = tube();
    v["parts"][0]["shape"]["up"] = json!([0, 1, 0]);
    failed(&v, "invalid_frame");
    for r in [
        crate::exact::decimal(24, 2),
        crate::exact::decimal(3, 0),
        crate::exact::decimal(0, 0),
    ] {
        let mut v = tube();
        v["parts"][0]["shape"]["path"][1]["fillet"] = json!(r);
        failed(&v, "invalid_bend");
    }
    let mut v = tube();
    v["parts"][0]["shape"]["path"] = json!([
        {"at":[0,0,0]},{"at":[0,5,0],"fillet":1},{"at":[5,5,0],"fillet":1},{"at":[5,2,0],"fillet":1},{"at":[-3,2,0]}]);
    failed(&v, "sweep_self_intersection");
}

#[test]
fn stock_and_angled_cutter_keep_loop_provenance_and_uv_seams() {
    let mut model = json!({"materials":[{"id":"m","color":[50,70,80]}],"parts":[{"part_id":"test","material":"m","shape":{"type":"cylinder","radius":crate::exact::decimal(1,2),"wall":crate::exact::decimal(4,3),"height":crate::exact::decimal(25,3),"segments":48,"bevel":{"radius":crate::exact::decimal(5,4),"segments":3}},"subtract":[{"id":"radial","datum":"center","offset":[crate::exact::decimal(8,3),crate::exact::decimal(1,3),crate::exact::decimal(4,4)],"rotate_deg":[0,0,-90],"tool":{"type":"cylinder","radius":crate::exact::decimal(16,4),"height":crate::exact::decimal(1,2),"segments":32},"opens":["stock","stock"],"min_wall":crate::exact::decimal(2,4)}]}]});
    let a = parse(&model).unwrap().report();
    assert_eq!(a, parse(&model).unwrap().report());
    assert_eq!(a["total"]["euler_characteristic"], -2);
    assert_eq!(a["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    let cut = &a["parts"][0]["machining"];
    assert!(a["total"]["max_edge_altitude_ratio"].fixed_value().unwrap() <= crate::fixed::q(40));
    assert!(
        cut["minimum_wall"].fixed_value().unwrap() > (crate::fixed::q(9) / crate::fixed::q(1000))
    );
    model["parts"][0]["subtract"][0]["opens"] = json!(["stock"]);
    failed(&model, "wall_breakthrough");
    model["parts"][0]["subtract"][0]["opens"] = json!(["stock", "stock"]);
    model["parts"][0]["subtract"][0]["min_wall"] = json!(crate::exact::decimal(1, 2));
    failed(&model, "thin_wall");
}

#[test]
fn stock_is_unambiguous_in_opening_and_wall_reports() {
    let mut v = stock(json!([drill()]));
    v["parts"][0]["cuts"][0]["id"] = json!("stock");
    let e = failed(&v, "reserved_feature");
    assert_eq!(e.details.unwrap()["feature"], "stock");
    v["parts"][0]["cuts"] = json!([]);
    v["parts"][0]["subtract"] = json!([{
        "id":"stock","datum":"center","offset":[0,0,0],
        "tool":{"type":"cylinder","radius":1,"height":5,"segments":32},
        "opens":["stock","stock"],"min_wall":crate::exact::decimal(25,2)
    }]);
    failed(&v, "reserved_feature");
}

#[test]
fn flush_cross_drill_keeps_both_mouths_and_rejects_a_single_wrapped_breakout() {
    let mut v = stock(json!([]));
    let p = &mut v["parts"][0];
    p["shape"] = json!({"type":"box","size":[crate::exact::decimal(60,3),crate::exact::decimal(18,3),crate::exact::decimal(44,3)]});
    p["subtract"] = json!([{"id":"cross","datum":"origin","offset":[0,crate::exact::decimal(1,3),0],
        "rotate_deg":[0,0,90],"tool":{"type":"cylinder","radius":crate::exact::decimal(4,3),"height":crate::exact::decimal(60,3),"segments":48},
        "opens":["stock","stock"],"min_wall":crate::exact::decimal(2,3)}]);
    let cut = parse(&v).unwrap().report();
    assert_eq!(cut["total"]["euler_characteristic"], 0);
    assert!(
        (cut["machining"]["minimum_wall"].fixed_value().unwrap()
            - (crate::fixed::q(4) / crate::fixed::q(1000)))
        .abs()
            < (crate::fixed::q(1) / crate::fixed::q(100000000u128))
    );
    // At the top corner this has just one loop, but opens two different
    // lands on the blank. Counting loops by operand alone would accept it.
    let cut = &mut v["parts"][0]["subtract"][0];
    cut["opens"] = json!(["stock"]);
    cut["tool"]["height"] = json!(crate::exact::decimal(14, 3));
    cut["rotate_deg"] = json!([0, 0, 0]);
    cut["offset"] = json!([crate::exact::decimal(28, 3), crate::exact::decimal(9, 3), 0]);
    let err = failed(&v, "wall_breakthrough");
    assert_eq!(err.details.unwrap()["surface"], "stock");
}

#[test]
fn manifold_difference_connects_only_declared_chambers() {
    let mut model = json!({"materials":[{"id":"m","color":[50,70,80]}],"parts":[{"part_id":"test","material":"m","shape":{"type":"box","size":[crate::exact::decimal(36,3),crate::exact::decimal(2,2),crate::exact::decimal(2,2)],"bevel":{"radius":crate::exact::decimal(1,3),"segments":3}},"subtract":[{"id":"link","datum":"center","offset":[crate::exact::decimal(5,4),crate::exact::decimal(16,4),0],"rotate_deg":[0,0,-90],"tool":{"type":"cylinder","radius":crate::exact::decimal(115,5),"height":crate::exact::decimal(17,3),"segments":24},"opens":["port","cavity"],"min_wall":crate::exact::decimal(45,5)}],"cuts":[{"id":"cavity","datum":"top","at":[crate::exact::decimal(-8,3),0],"tool":{"type":"bore","radius":crate::exact::decimal(4,3),"depth":crate::exact::decimal(13,3)},"entry_chamfer":crate::exact::decimal(6,4),"min_wall":crate::exact::decimal(7,4),"segments":48},{"id":"port","datum":"+x","at":[crate::exact::decimal(-16,4),0],"tool":{"type":"bore","radius":crate::exact::decimal(23,4),"depth":crate::exact::decimal(11,3)},"entry_chamfer":crate::exact::decimal(2,4),"segments":40,"min_wall":crate::exact::decimal(6,4)}]}]});
    let a = parse(&model).unwrap().report();
    assert_eq!(a["total"]["euler_characteristic"], 0);
    assert_eq!(a["machining"]["feature_count"], 3);
    let record = &a["parts"][0]["machining"]["features"][2];
    assert_eq!(record["opens"], json!(["cavity", "port"]));
    assert!(
        record["remaining_wall"].fixed_value().unwrap()
            > (crate::fixed::q(1) / crate::fixed::q(1000))
    );
    model["parts"][0]["subtract"][0]["opens"] = json!(["port", "stock"]);
    let e = failed(&model, "wall_breakthrough");
    assert_eq!(e.details.unwrap()["opened"], record["opens"]);
    model["parts"][0]["subtract"][0]["opens"] = json!(["typo", "cavity"]);
    failed(&model, "missing_feature");
}

#[test]
fn quality_limit_rejects_a_fixed_acute_corner() {
    let mut v = stock(json!([]));
    v["max_edge_altitude_ratio"] = json!(32);
    v["parts"][0]["shape"] = json!({
        "type":"extrude","height":crate::exact::decimal(2,1),"points":[[0,0],[1,0],[1,crate::exact::decimal(1,3)]]
    });
    let err = failed(&v, "sliver");
    assert!(err.message.contains("constrained corner"));
}

#[test]
fn stock_quality_splits_long_edges_on_both_incident_faces() {
    let mut v = stock(json!([]));
    v["parts"][0]["shape"] = json!({
        "type":"cylinder","radius":crate::exact::decimal(315,5),"height":crate::exact::decimal(1084,4),"segments":48,
        "bevel":{"radius":crate::exact::decimal(15,5),"segments":3}
    });
    let raw = parse(&v).unwrap();
    assert!(raw.parts[0].aspect > crate::fixed::q(250));
    v["max_edge_altitude_ratio"] = json!(32);
    let pin = parse(&v).unwrap();
    assert!(pin.parts[0].aspect <= crate::fixed::q(32));
    assert!(pin.parts[0].mesh.triangles.len() > raw.parts[0].mesh.triangles.len());
    assert!(
        (pin.parts[0].volume / raw.parts[0].volume - crate::fixed::ONE).abs()
            < crate::fixed::ONE / crate::fixed::q(1000000)
    );
    assert_eq!(
        pin.report()["uv"]["overlap_ratio"],
        crate::exact::decimal(0, 0)
    );
    assert_eq!(pin.report()["total"]["euler_characteristic"], 2);
    v["max_edge_altitude_ratio"] = json!(0);
    assert_eq!(parse(&v).err().unwrap().code, "invalid_aspect");
}

#[test]
fn tilted_land_and_nonconvex_mill_cut_out_real_volume() {
    let mut s = stock(
        json!([{"id":"channel","datum":"mount","at":[0,0],"min_wall":crate::exact::decimal(4,1),
        "tool":{"type":"subtract","points":[[crate::exact::decimal(-5,1),crate::exact::decimal(-8,1)],[crate::exact::decimal(7,1),crate::exact::decimal(-8,1)],[crate::exact::decimal(7,1),0],[0,0],[0,crate::exact::decimal(8,1)],[crate::exact::decimal(-5,1),crate::exact::decimal(8,1)]],"depth":crate::exact::decimal(9,1)}}]),
    );
    let p = &mut s["parts"][0];
    p["shape"] = json!({"type":"extrude","height":5,"points":[[0,-4],[4,0],[0,4],[-4,0]]});
    p["anchors"] = json!({"mount":{"origin":[2,0,2],"normal":[crate::exact::decimal(70710677,8),0,crate::exact::decimal(70710677,8)],"tangent":[0,1,0]}});
    let r = parse(&s).unwrap().report();
    assert!(
        (r["total"]["signed_volume"].fixed_value().unwrap()
            - (crate::fixed::q(160)
                - (crate::fixed::q(136) / crate::fixed::q(100))
                    * (crate::fixed::q(9) / crate::fixed::q(10))))
        .abs()
            < (crate::fixed::q(1) / crate::fixed::q(100000u128))
    );
    assert_eq!(r["total"]["euler_characteristic"], 2);
    s["parts"][0]["cuts"][0]["tool"]["points"] = json!([[0, 0], [1, 1], [1, 0], [0, 1]]);
    failed(&s, "invalid_polygon");
}

#[test]
fn fitting_checks_both_the_tip_and_the_exterior_shoulder() {
    let mut a = drill();
    a["tool"] = json!({"type":"bore","radius":1,"depth":crate::exact::decimal(25,1)});
    let mut v = stock(json!([a]));
    v["parts"].as_array_mut().unwrap().push(json!({
        "part_id":"plug","material":"alu","shape":{"type":"cylinder","segments":32,"height":crate::exact::decimal(31,1),"radius":crate::exact::decimal(8,1)},
        "parent":"stock","attach":{"parent_anchor":"hole.entry","self_anchor":"top","offset":[0,crate::exact::decimal(-31,1),0]}
    }));
    v["fits"] = json!([{"part":"stock","feature":"hole","shaft":"plug","min_clearance":crate::exact::decimal(1,1),"min_engagement":crate::exact::decimal(1,0)}]);
    failed(&v, "bottom_interference");
    v["parts"][1]["attach"] =
        json!({"parent_anchor":"hole.entry","self_anchor":"bottom","offset":[0,-2,0]});
    let s = parse(&v).unwrap();
    assert!(
        (s.fits[0]["bottom_clearance"].fixed_value().unwrap() - crate::fixed::MID).abs()
            < (crate::fixed::q(1) / crate::fixed::q(10000000u128))
    );
    v["parts"][1]["shape"] = json!({"type":"lathe","segments":32,
        "profile":[{"r":0,"y":0},{"r":crate::exact::decimal(8,1),"y":0},{"r":crate::exact::decimal(8,1),"y":crate::exact::decimal(18,1)},{"r":crate::exact::decimal(15,1),"y":crate::exact::decimal(18,1)},{"r":crate::exact::decimal(15,1),"y":crate::exact::decimal(23,1)},{"r":0,"y":crate::exact::decimal(23,1)}]});
    failed(&v, "insertion_clearance");
}

#[test]
fn a_tube_face_touching_a_nut_is_insufficient_if_ports_are_offset() {
    let mut v = tube();
    v["parts"].as_array_mut().unwrap().push(json!({
        "part_id":"collar","material":"alu","shape":{"type":"cylinder","height":crate::exact::decimal(3,1),"segments":32,"radius":crate::exact::decimal(55,2)},
        "parent":"stock","attach":{"parent_anchor":"end","self_anchor":"bottom"}
    }));
    v["checks"] = json!([{"a":"stock","b":"collar","gap":0,"anchors":["end","bottom"]}]);
    let s = parse(&v).unwrap();
    assert_eq!(
        s.assembly["ports"][0]["normal_error"],
        crate::exact::decimal(0, 0)
    );
    v["parts"][1]["attach"]["offset"] = json!([crate::exact::decimal(8, 2), 0, 0]);
    failed(&v, "port_mismatch");
}

#[test]
fn unknown_domains_and_untyped_cut_finishes_fail_at_parse_time() {
    let mut v = stock(json!([]));
    v["bake"] = json!({"seed":341,"ao_samples":1,"ao_radius":crate::exact::decimal(2,2),"resolution":512,
        "edge_width":crate::exact::decimal(5,4),"atlas_resolutions":{"missing":2048}});
    assert_eq!(parse(&v).err().unwrap().code, "missing_atlas");
    v["materials"][0]["atlas"] = json!("missing");
    assert_eq!(parse(&v).unwrap().uv.sets[0].size, 2048);
    v["materials"][0]["patina"] = json!({"id":"bright","wear":crate::exact::decimal(5,1),"oil":0,"scratches":crate::exact::decimal(5,2),"dirt":0,"oxide":0,"bright_cut":1});
    assert_eq!(parse(&v).err().unwrap().code, "invalid_material");
}
