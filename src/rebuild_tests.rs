use crate::fixed::{TAU, TWO, ZERO, q};
use crate::legacy_numeric::Measure;
use crate::{
    error::{Error, Result},
    scene::Scene,
};
use serde_json::{Value, json};

#[test]
fn one_piece_fitting_can_seat_exactly_but_must_not_intrude_into_the_stem_bore() {
    let mut v = json!({"materials":[{"id":"metal","color":[130,134,136]}],
        "parts":[{"part_id":"block","material":"metal","translate":[crate::exact::decimal(13,2),crate::exact::decimal(27,2),crate::exact::decimal(-4,2)],"rotate_deg":[17,-34,10],
            "shape":{"type":"box","size":[crate::exact::decimal(5,2),crate::exact::decimal(34,3),crate::exact::decimal(4,2)]},
            "cuts":[{"id":"port","datum":"+x","at":[0,0],"entry_chamfer":crate::exact::decimal(36,5),
             "min_wall":crate::exact::decimal(1,3),"segments":48,"tool":{"type":"counterbore","radius":crate::exact::decimal(43,4),"head_radius":crate::exact::decimal(76,4),"seat_depth":crate::exact::decimal(3,3),"depth":crate::exact::decimal(62,4)}}]},
          {"part_id":"fitting","material":"metal","parent":"block",
            "shape":{"type":"lathe","profile":[{"r":crate::exact::decimal(2,3),"y":crate::exact::decimal(-3,3)},{"r":crate::exact::decimal(4,3),"y":crate::exact::decimal(-3,3)},
               {"r":crate::exact::decimal(4,3),"y":0},{"r":crate::exact::decimal(73,4),"y":0},{"r":crate::exact::decimal(73,4),"y":crate::exact::decimal(5,3)},{"r":crate::exact::decimal(2,3),"y":crate::exact::decimal(5,3)}],"segments":48},
            "anchors":{"shoulder":{"origin":[0,0,0],"normal":[0,-1,0]}},
            "attach":{"parent_anchor":"port.seat","self_anchor":"shoulder","gap":0}}],
        "fits":[{"part":"block","feature":"port","shaft":"fitting","min_clearance":crate::exact::decimal(28,5),"max_clearance":crate::exact::decimal(31,5),"min_engagement":crate::exact::decimal(29,4)},
            {"part":"block","feature":"port.head","shaft":"fitting","min_clearance":crate::exact::decimal(28,5),"max_clearance":crate::exact::decimal(31,5),"min_engagement":crate::exact::decimal(25,4)}]});
    let model = parse(&v, &[]).unwrap();
    assert_eq!(model.fits.len(), 2);
    v["parts"][1]["attach"]["offset"] = json!([0, crate::exact::decimal(-5, 6), 0]);
    let e = reject(&v, &[], "insertion_clearance");
    assert_eq!(e.details.unwrap()["feature"], "port");
}

fn parse(spec: &Value, sets: &[(&str, crate::fixed::Q)]) -> Result<Scene> {
    Scene::parse_with(
        &serde_json::to_vec(spec).unwrap(),
        &sets.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
    )
}
fn reject(spec: &Value, sets: &[(&str, crate::fixed::Q)], code: &str) -> Error {
    let err = parse(spec, sets).err().expect("invalid model accepted");
    assert_eq!(err.code, code, "{err:?}");
    err
}
fn fixture() -> Value {
    json!({
        "materials":[{"id":"alloy","color":[120,140,155]}],
        "params":{"length":"=(200-stroke_mm)/1000","stroke_mm":{"default":0,"min":0,"max":40},"size":crate::exact::decimal(8,3)},
        "parts":[
        {"part_id":"rod","material":"alloy","parent":"lower",
            "shape":{"type":"cylinder","height":"=distance(@lower:top,@upper:bottom)","radius":"=size/2","segments":"=6*4"},
            "attach":{"self_anchor":"bottom","parent_anchor":"top","offset":["=dx(@lower:top,@upper:bottom)",0,0],"gap":0}},
        {"part_id":"lower","material":"alloy","shape":{"type":"cylinder","radius":crate::exact::decimal(48,3),"height":crate::exact::decimal(1,2),"segments":48}},
        {"part_id":"upper","material":"alloy","translate":[0,"=length+0.010",0],
            "shape":{"type":"cylinder","radius":crate::exact::decimal(48,3),"height":crate::exact::decimal(1,2),"segments":48}}],
        "checks":[{"a":"rod","b":"upper","gap":0}]
    })
}
#[test]
fn forward_anchor_dimensions_placement_and_pose_cache_are_deterministic() {
    let mut raw = fixture();
    raw["parts"][0]["shape"]["height"] = json!("=span(@lower:top,@upper:bottom)");
    let base = parse(&raw, &[]).unwrap();
    let default = parse(&raw, &[("stroke_mm", crate::fixed::q(0))]).unwrap();
    assert_eq!(base.report(), default.report());
    assert_eq!(base.fingerprint, default.fingerprint);
    let s = parse(&raw, &[("stroke_mm", crate::fixed::q(24))]).unwrap();
    assert!(
        (s.parts[0].bounds.extent().y - crate::fixed::q(176) / crate::fixed::q(1000)).abs()
            < crate::fixed::ONE / crate::fixed::q(10000000)
    );
    assert_ne!(s.fingerprint, base.fingerprint);
    assert_eq!(
        s.maps_path(std::path::Path::new("test.json")),
        std::path::PathBuf::from("test.stroke_mm-24.maps")
    );
    assert_eq!(
        s.report()["params"]["stroke_mm"],
        crate::exact::decimal(24, 0)
    );
    assert_eq!(
        s.report()["assembly"]["contacts"].as_array().unwrap().len(),
        2
    );
    raw["parts"][0].as_object_mut().unwrap().remove("attach");
    raw["parts"][0]["orient"] = json!({"from":"@lower:top","to":"@upper:bottom"});
    raw["parts"][0]["shape"] = json!({"type":"lathe","profile":[{"r":0,"y":0},{"r":crate::exact::decimal(3,3),"y":0},{"r":crate::exact::decimal(3,3),"y":"=distance(@lower:top,@upper:bottom)"},{"r":0,"y":"=distance(@lower:top,@upper:bottom)"}],"segments":16});
    raw["parts"][2]["translate"][0] = json!("=0.02*sind(30)");
    raw["checks"] = json!([]);
    let moved = parse(&raw, &[]).unwrap();
    let a = &moved.parts[0];
    let b = &moved.parts[2];
    assert!(
        a.world
            .transform_point3(a.anchors["top"].origin)
            .abs_diff_eq(
                b.world.transform_point3(b.anchors["bottom"].origin),
                crate::fixed::ONE / crate::fixed::q(10_000_000)
            )
    );
}

#[test]
fn parameter_domains_unknown_references_and_cycles_fail_with_context() {
    let mut v = fixture();
    reject(&v, &[("stroke_mm", crate::fixed::q(41))], "parameter_range");
    reject(
        &v,
        &[("length", crate::fixed::ONE / crate::fixed::q(10))],
        "invalid_parameter",
    );
    reject(&v, &[("typo", crate::fixed::ZERO)], "unknown_parameter");
    for (expr, code) in [
        ("=distance(@missing:top,@upper:bottom)", "missing_part"),
        ("=x(@lower:missing)", "missing_anchor"),
        ("=span(@rod:top,@upper:bottom)", "dependency_cycle"),
        ("=undeclared", "unknown_parameter"),
        ("=sqrt(-1)", "invalid_expression"),
        ("=length / 0", "invalid_expression"),
        ("=length + 1foo", "invalid_expression"),
        ("=0.1; echo 1", "invalid_expression"),
    ] {
        v["parts"][0]["shape"]["height"] = json!(expr);
        let e = reject(&v, &[], code);
        assert_eq!(e.part_id.as_deref(), Some("rod"));
    }
    v["params"]["a"] = json!("=b");
    v["params"]["b"] = json!("=a");
    reject(&v, &[], "parameter_cycle");
    for bad in ["@ lower:top", "@lower:top:bottom", "@:top", "@lower:"] {
        let mut input = hose();
        input["parts"][0]["shape"]["route"]["from"] = json!(bad);
        reject(&input, &[], "invalid_expression");
    }
}

fn spring() -> Value {
    let mut v = fixture();
    v["parts"].as_array_mut().unwrap().push(json!({
        "part_id":"coil","material":"alloy",
        "shape":{"type":"sweep","route":{"type":"helix","from":"@lower:top","to":"@upper:bottom",
           "radius":crate::exact::decimal(33,3),"turns":7,"samples_per_turn":48,"end_ramp_turns":crate::exact::decimal(6,1)},
           "section":{"type":"circle","radius":crate::exact::decimal(4,3),"segments":16}}
    }));
    v["assembly_tolerance"] = json!(crate::exact::decimal(1, 6));
    v["checks"].as_array_mut().unwrap().extend([
        json!({"a":"coil","b":"lower","anchors":["start","top"],"gap":0}),
        json!({"a":"coil","b":"upper","anchors":["end","bottom"],"gap":0}),
    ]);
    v
}
#[test]
fn constant_turn_coil_contacts_real_seats_and_detects_bind() {
    let mut v = spring();
    for stroke in [0, 24, 40] {
        let a = parse(&v, &[("stroke_mm", crate::fixed::q(stroke))])
            .unwrap()
            .report();
        let s = &a["parts"][3]["route"];
        assert_eq!(s["turns"], 7);
        assert!(
            (s["pitch"].fixed_value().unwrap()
                - ((crate::fixed::q(192) / crate::fixed::q(1000))
                    - crate::fixed::q(stroke) / crate::fixed::q(1000))
                    / (crate::fixed::q(64) / crate::fixed::q(10)))
            .abs()
                < (crate::fixed::q(1) / crate::fixed::q(10000000u128))
        );
        assert_eq!(a["assembly"]["contacts"].as_array().unwrap().len(), 4);
        assert_eq!(a["assembly"]["interferences"], 0);
        assert_eq!(a["parts"][3]["manifold"], true);
        assert_eq!(a["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    }
    v["parts"][3]["shape"]["route"]["turns"] = json!(16);
    reject(&v, &[("stroke_mm", crate::fixed::q(40))], "coil_bind");
    v["parts"][2]["translate"][0] = json!(crate::exact::decimal(1, 3));
    reject(&v, &[], "misaligned_seats");
}
fn hose() -> Value {
    let mut v = fixture();
    v["parts"][0] = json!({"part_id":"hose","material":"alloy",
      "shape":{"type":"sweep","route":{"type":"hermite","from":"@lower:top","to":"@upper:top",
               "segments":64,"min_radius":crate::exact::decimal(32,3),"tangent_lengths":[crate::exact::decimal(25,2),crate::exact::decimal(28,2)]},
      "section":{"type":"circle","radius":crate::exact::decimal(4,3),"wall":crate::exact::decimal(12,4),"segments":20}}});
    v["parts"][2]["translate"] = json!([
        crate::exact::decimal(175, 3),
        "=length-0.18",
        crate::exact::decimal(7, 2)
    ]);
    v["parts"][2]["rotate_deg"] = json!([0, "=20+stroke_mm", 0]);
    v["assembly_tolerance"] = json!(crate::exact::decimal(1, 6));
    v["checks"] = json!([
      {"a":"hose","b":"lower","anchors":["start","top"],"gap":0},
      {"a":"hose","b":"upper","anchors":["end","top"],"gap":0}
    ]);
    v
}
#[test]
fn hose_rebuilds_with_rotating_ports_and_checks_curvature_between_samples() {
    let mut v = hose();
    let a = parse(&v, &[]).unwrap();
    let b = parse(&v, &[("stroke_mm", crate::fixed::q(25))]).unwrap();
    assert_ne!(
        a.parts[0].mesh.positions[600],
        b.parts[0].mesh.positions[600]
    );
    for s in [a, b] {
        let r = &s.parts[0].mesh.route;
        assert!(
            r["minimum_bend_radius"].fixed_value().unwrap()
                > (crate::fixed::q(32) / crate::fixed::q(1000))
        );
        for end in r["ends"].as_array().unwrap() {
            for key in ["origin_error", "normal_error", "tangent_error"] {
                assert!(
                    end[key].fixed_value().unwrap()
                        < (crate::fixed::q(1) / crate::fixed::q(1000000u128))
                );
            }
        }
        assert!(s.parts[0].anchors["start"].normal.abs_diff_eq(
            -crate::fixed::V3::Y,
            crate::fixed::ONE / crate::fixed::q(10_000_000)
        ));
        assert_eq!(s.report()["parts"][0]["euler_characteristic"], 0);
    }
    let route = &mut v["parts"][0]["shape"]["route"];
    route["segments"] = json!(8);
    route["min_radius"] = json!(crate::exact::decimal(12, 2));
    reject(&v, &[], "bend_radius");
    let r = &mut v["parts"][0]["shape"]["route"];
    r.as_object_mut().unwrap().remove("tangent_lengths");
    r["segments"] = json!(64);
    r["min_radius"] = json!(crate::exact::decimal(55, 3));
    parse(&v, &[]).unwrap();
}
#[test]
fn hose_stock_and_flat_end_coils_rebuild_without_changing_the_wire() {
    let mut pressure = hose();
    let req = &mut pressure["parts"][0]["shape"]["route"];
    req.as_object_mut().unwrap().remove("tangent_lengths");
    req["length"] = json!(crate::exact::decimal(267, 3));
    for mm in [0, 25] {
        let s = parse(&pressure, &[("stroke_mm", crate::fixed::q(mm))]).unwrap();
        let r = &s.parts[0].mesh.route;
        assert!(
            (r["length"].fixed_value().unwrap() - (crate::fixed::q(267) / crate::fixed::q(1000)))
                .abs()
                < (crate::fixed::q(1) / crate::fixed::q(10000000000u128))
        );
        assert!(
            r["minimum_bend_radius"].fixed_value().unwrap()
                >= (crate::fixed::q(32) / crate::fixed::q(1000))
        );
    }
    pressure["parts"][0]["shape"]["route"]["length"] = json!(crate::exact::decimal(10, 2));
    reject(&pressure, &[], "hose_length");
    pressure["parts"][0]["shape"]["route"]["length"] = json!(crate::exact::decimal(267, 3));
    pressure["parts"][0]["shape"]["route"]["tangent_lengths"] =
        json!([crate::exact::decimal(25, 2), crate::exact::decimal(28, 2)]);
    reject(&pressure, &[], "hose_length");

    let mut v = spring();
    v["parts"][3]["shape"]["route"]["end_flat_turns"] = json!(crate::exact::decimal(25, 2));
    for mm in [0, 24] {
        let s = parse(&v, &[("stroke_mm", crate::fixed::q(mm))]).unwrap();
        let m = &s.parts[3].mesh;
        let pitch = m.route["pitch"].fixed_value().unwrap();
        assert!(
            (pitch - (crate::fixed::q(192 - mm) / crate::fixed::q(5900))).abs()
                < crate::fixed::ONE / crate::fixed::q(10000000)
        );
        // Twelve full ring steps per quarter turn rest on each seat.
        let seats = [
            crate::fixed::q(5) / crate::fixed::q(1000),
            (crate::fixed::q(205) - crate::fixed::q(mm)) / crate::fixed::q(1000),
        ];
        for (end, height) in seats.into_iter().enumerate() {
            for i in 0..=12 {
                let row = if end == 0 { i } else { 7 * 48 - i };
                assert!(m.positions[16 * row..16 * (row + 1)].iter().any(
                    |p| (p.y - height).abs() < crate::fixed::ONE / crate::fixed::q(10_000_000)
                ));
            }
        }
    }
    v["parts"][3]["shape"]["route"]["end_flat_turns"] = json!(crate::exact::decimal(5, 1));
    reject(&v, &[], "invalid_helix");
    // The entire ramp is shorter than a single step of this 48-step mesh.
    let mut kink = spring();
    kink["parts"][3]["shape"]["route"]["end_ramp_turns"] = json!(crate::exact::decimal(1, 3));
    let e = reject(&kink, &[], "bend_radius");
    assert!(
        e.details.unwrap()["measured"].fixed_value().unwrap()
            < (crate::fixed::q(4) / crate::fixed::q(1000))
    );
}

#[test]
fn loft_bearing_cuts_share_rims_and_retain_station_frames() {
    let mut v = json!({"materials":[{"id":"weave","color":[21,24,26]}],"parts":[
      {"part_id":"rocker","material":"weave","shape":{"type":"loft","segments":6,"steps":6,
          "sections":[{"y":crate::exact::decimal(-6,2),"size":[crate::exact::decimal(24,3),crate::exact::decimal(28,3)],"radius":crate::exact::decimal(4,3)},
           {"y":crate::exact::decimal(-4,2),"size":[crate::exact::decimal(24,3),crate::exact::decimal(4,2)],"radius":crate::exact::decimal(4,3)},
           {"y":crate::exact::decimal(0,0),"center":[0,crate::exact::decimal(6,3)],"size":[crate::exact::decimal(24,3),crate::exact::decimal(25,3)],"radius":crate::exact::decimal(4,3)},
           {"y":crate::exact::decimal(4,2),"size":[crate::exact::decimal(24,3),crate::exact::decimal(4,2)],"radius":crate::exact::decimal(4,3)},
           {"y":crate::exact::decimal(6,2),"size":[crate::exact::decimal(24,3),crate::exact::decimal(26,3)],"radius":crate::exact::decimal(4,3)}]},
        "anchors":{"boss":{"origin":[crate::exact::decimal(12,3),0,0],"normal":[1,0,0],"tangent":[0,1,0]}},
        "cuts":[{"id":"bearing","datum":"boss","at":[crate::exact::decimal(-4,2),0],"tool":{"type":"through_hole","radius":crate::exact::decimal(8,3)},
          "min_wall":crate::exact::decimal(2,3),"segments":48,"entry_chamfer":crate::exact::decimal(7,4),"array":{"type":"linear","step":[crate::exact::decimal(8,2),0],"count":2}}]}]});
    let r = parse(&v, &[]).unwrap().report();
    assert_eq!(r["total"]["euler_characteristic"], -2);
    assert_eq!(r["total"]["watertight"], true);
    assert_eq!(r["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    let a = &r["parts"][0]["anchors"];
    assert!(
        a["section.2"]["origin"][2].fixed_value().unwrap()
            > (crate::fixed::q(59) / crate::fixed::q(10000))
    );
    assert_eq!(a["end"]["normal"], json!([0, 1, 0]));
    assert!(a["bearing.01.exit"].is_object());
    v["parts"][0]["shape"]["sections"][1]["y"] = json!(crate::exact::decimal(5, 2));
    reject(&v, &[], "invalid_loft");
}

#[test]
fn oblique_boolean_in_a_twisted_loft_tracks_the_surface_across_its_uv_seams() {
    let mut v = json!({"materials":[{"id":"forge","color":[71,95,101]}],
      "parts":[{"part_id":"rocker","material":"forge",
        "shape":{"type":"loft","segments":7,"steps":5,"sections":[
           {"y":crate::exact::decimal(-4,2),"size":[crate::exact::decimal(32,3),crate::exact::decimal(22,3)],"radius":crate::exact::decimal(3,3)},
           {"y":crate::exact::decimal(-17,3),"size":[crate::exact::decimal(23,3),crate::exact::decimal(17,3)],"radius":crate::exact::decimal(4,3),"twist_deg":5},
           {"y":crate::exact::decimal(15,3),"size":[crate::exact::decimal(26,3),crate::exact::decimal(16,3)],"radius":crate::exact::decimal(4,3),"twist_deg":12,"center":[crate::exact::decimal(2,3),crate::exact::decimal(3,3)]},
           {"y":crate::exact::decimal(4,2),"size":[crate::exact::decimal(38,3),crate::exact::decimal(22,3)],"radius":crate::exact::decimal(5,3),"twist_deg":6}]},
        "subtract":[{"id":"cross","datum":"origin","offset":[crate::exact::decimal(7,4),crate::exact::decimal(45,4),0],"rotate_deg":[84,0,0],
           "tool":{"type":"cylinder","segments":32,"height":crate::exact::decimal(55,3),"radius":crate::exact::decimal(28,4)},
           "opens":["stock","stock"],"min_wall":crate::exact::decimal(31,4)}]}]});
    let r = parse(&v, &[]).unwrap().report();
    assert_eq!(r["total"]["euler_characteristic"], 0);
    assert_eq!(r["total"]["watertight"], true);
    assert!(
        r["machining"]["minimum_wall"].fixed_value().unwrap()
            > (crate::fixed::q(333) / crate::fixed::q(100000))
    );
    assert_eq!(r["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    assert_eq!(r["uv"]["degenerate_triangles"], 0);
    v["parts"][0]["subtract"][0]["tool"]["radius"] = json!(crate::exact::decimal(31, 4));
    let err = reject(&v, &[], "thin_wall");
    assert!(
        err.details.unwrap()["remaining_wall"]
            .fixed_value()
            .unwrap()
            < (crate::fixed::q(31) / crate::fixed::q(10000))
    );
    v["parts"][0]["subtract"][0]["offset"][0] = json!(crate::exact::decimal(93, 4));
    reject(&v, &[], "wall_breakthrough");
}

#[test]
fn closed_spline_loft_interpolates_tilted_profiles_and_rejects_foldovers() {
    let mut v = json!({"materials":[{"id":"paint","color":[21,24,26]}],"parts":[
     {"part_id":"body","material":"paint","shape":{"type":"loft","segments":10,"steps":8,"sections":[
       {"y":0,"points":[[-1,-1],[1,-1],[1,1],[-1,1]]},
       {"y":crate::exact::decimal(18,1),"points":[[-1,crate::exact::decimal(-5,1)],[1,crate::exact::decimal(-5,1)],[crate::exact::decimal(65,2),crate::exact::decimal(5,1)],[crate::exact::decimal(-65,2),crate::exact::decimal(5,1)]],"twist_deg":15},
       {"y":crate::exact::decimal(32,1),"points":[[-1,-1],[1,-1],[1,1],[-1,1]],"twist_deg":25,"center":[crate::exact::decimal(2,1),crate::exact::decimal(1,1)]}
    ]}}]});
    let r = parse(&v, &[]).unwrap().report();
    assert_eq!(r["total"]["euler_characteristic"], 2);
    assert_eq!(r["uv"]["overlap_ratio"], crate::exact::decimal(0, 0));
    assert_eq!(r["total"]["invalid_normals"], 0);
    let ports = &r["parts"][0]["anchors"];
    assert_eq!(ports["section.2"], ports["end"]);
    assert!(
        (ports["section.1"]["tangent"][2].fixed_value().unwrap()
            - crate::fixed::q(15).to_radians().sin())
        .abs()
            < (crate::fixed::q(1) / crate::fixed::q(10000000u128))
    );
    v["parts"][0]["shape"]["sections"][2]["points"] = json!([[0, 0], [1, 1], [1, 0], [0, 1]]);
    reject(&v, &[], "invalid_polygon");
}
#[test]
fn section_has_exact_annular_area_and_separate_axial_walls() {
    use crate::section::{Plane, cut};
    let spec = json!({"materials":[{"id":"steel","color":[12,12,12]}],
      "parts":[{"part_id":"body","material":"steel","shape":{"type":"cylinder","height":(q(40)/q(1000)),"radius":(q(10)/q(1000)),"wall":(q(2)/q(1000)),"segments":64}}]});
    let scene = parse(&spec, &[]).unwrap();
    let part = &scene.parts[0];
    let ring = cut(part, Plane::parse("0,2,0,0.006").unwrap()).unwrap();
    let expected =
        q(32) * (TAU / q(64)).sin() * ((q(10) / q(1000)).powi(2) - (q(8) / q(1000)).powi(2));
    assert!((ring.area - expected).abs() < (q(1) / q(10000000000u128)));
    assert_eq!(ring.loops, 2);
    assert!(ring.faces.iter().all(|f| {
        f.xyz
            .iter()
            .all(|p| (p.y - (q(3) / q(1000))).abs() < (q(1) / q(10000000u128)))
    }));
    let walls = cut(part, Plane::parse("0,0,-1,0").unwrap()).unwrap();
    assert_eq!(walls.loops, 2);
    assert!((walls.area - (q(16) / q(100000))).abs() < (q(1) / q(10000000000u128)));
    let missed = cut(part, Plane::parse("0,0,1,1").unwrap()).unwrap();
    assert_eq!(missed.area, ZERO);
    for s in ["0,0,0,0", "NaN,0,1,0", "1,1,1", "0,1,0,inf"] {
        assert!(Plane::parse(s).is_err());
    }
}
#[test]
fn diagonal_section_through_existing_edges_uses_the_same_area_in_either_direction() {
    use crate::section::{Plane, cut};
    let spec = json!({"materials":[{"id":"m","color":[80,90,100]}],"parts":[
        {"part_id":"block","material":"m","shape":{"type":"box","size":[1,1,1]}}]});
    let model = parse(&spec, &[]).unwrap();
    for normal in ["1,1,0,0", "-2,-2,0,0"] {
        let plane = Plane::parse(normal).unwrap();
        let cap = cut(&model.parts[0], plane).unwrap();
        assert_eq!(cap.loops, 1);
        assert!((cap.area - TWO.sqrt()).abs() < (q(1) / q(1000000u128)));
        for triangle in cap.faces {
            let [a, b, c] = triangle.xyz;
            assert!((b - a).cross(c - a).dot(plane.normal) > ZERO);
        }
    }
}

#[test]
fn adaptive_sets_pack_to_measured_density_and_honor_explicit_sizes() {
    let mut v = json!({"bake":{"target_px_per_mm":6,"seed":12,"edge_width":crate::exact::decimal(3,4),"ao_samples":4,"ao_radius":crate::exact::decimal(5,3),"atlas_resolutions":{"override":1024}},
         "materials":[{"id":"m","color":[15,12,12],"clearcoat":{"factor":crate::exact::decimal(7,1),"roughness":crate::exact::decimal(2,1)}}],
         "parts":[]});
    for (name, side) in [
        ("small", crate::exact::decimal(25, 3)),
        ("medium", crate::exact::decimal(85, 3)),
        ("large", crate::exact::decimal(16, 2)),
        ("override", crate::exact::decimal(16, 2)),
    ] {
        v["parts"].as_array_mut().unwrap().push(json!({"part_id":name,"material":"m","atlas":name,"shape":{"type":"box","size":[side,side,side]}}));
    }
    let r = parse(&v, &[]).unwrap().report();
    for (name, size) in [
        ("small", 1024),
        ("medium", 2048),
        ("large", 4096),
        ("override", 1024),
    ] {
        let atlas = &r["uv"]["atlases"][name];
        assert_eq!(atlas["resolution"], size, "{name}");
        if name != "override" {
            assert!(atlas["px_per_mm"].fixed_value().unwrap() >= crate::fixed::q(6));
        }
    }
    v["bake"]["resolution"] = json!(2048);
    let e = reject(&v, &[], "atlas_density");
    assert_eq!(e.details.unwrap()["atlas"], "large");
    let settings = v["bake"].as_object_mut().unwrap();
    settings.remove("resolution");
    settings.remove("target_px_per_mm");
    reject(&v, &[], "missing_resolution");
    v["bake"]["atlas_resolutions"] =
        json!({"override":1024,"small":1024,"medium":2048,"large":4096});
    assert_eq!(
        parse(&v, &[]).unwrap().report()["uv"]["atlases"]["medium"]["resolution"],
        2048
    );
    v["materials"][0]["clearcoat"]["factor"] = json!(crate::exact::decimal(101, 2));
    reject(&v, &[], "invalid_material");
}
