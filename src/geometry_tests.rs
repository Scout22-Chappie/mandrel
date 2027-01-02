use crate::fixed::{ONE, V3, q};
use crate::legacy_numeric::Measure;
use crate::{
    mesh::{Mesh, Shape},
    scene::Scene,
};
use serde_json::{Value, json};

fn mesh(shape: Value) -> Mesh {
    serde_json::from_value::<Shape>(shape)
        .unwrap()
        .build()
        .unwrap()
}

#[test]
fn closed_solids_have_shared_seams_poles_caps_and_correct_volumes() {
    for (shape, v, t, expected) in [
        (json!({"type":"box","size":[2,3,4]}), 8, 12, q(24)),
        (
            json!({"type":"cylinder","radius":2,"height":3,"segments":4}),
            10,
            16,
            q(24),
        ),
        (
            json!({"type":"cylinder","radius":2,"height":3,"segments":4,"wall":1}),
            16,
            32,
            q(18),
        ),
        (
            json!({"type":"cone","radius":2,"height":3,"segments":4}),
            6,
            8,
            q(8),
        ),
        (
            json!({"type":"cone","radius":2,"top_radius":1,"height":3,"segments":4}),
            10,
            16,
            q(14),
        ),
        (
            json!({"type":"cone","radius":2,"top_radius":1,"height":3,"segments":4,"wall":crate::exact::decimal(5,1)}),
            16,
            32,
            q(15) / q(2),
        ),
        (
            json!({"type":"sphere","radius":1,"segments":4,"rings":2}),
            6,
            8,
            q(4) / q(3),
        ),
        (
            json!({"type":"extrude","points":[[0,0],[3,0],[3,1],[1,1],[1,3],[0,3]],"height":2}),
            12,
            20,
            q(10),
        ),
    ] {
        let solid = mesh(shape);
        assert_eq!((solid.positions.len(), solid.triangles.len()), (v, t));
        let (_, volume, ..) = solid
            .inspect(
                crate::fixed::Affine::IDENTITY,
                crate::fixed::Matrix3::IDENTITY,
            )
            .unwrap();
        assert!(
            (volume - expected).abs() < crate::fixed::ONE / crate::fixed::q(100000),
            "{volume} != {expected}"
        );
    }
}

#[test]
fn two_closed_boxes_pinched_at_one_vertex_are_not_a_manifold() {
    let unit = || mesh(json!({"type":"box","size":[1,1,1]}));
    let mut first = unit();
    let second = unit();
    // Vertex 6 of the first box and vertex 0 of the translated one coincide.
    assert_eq!(
        first.positions[6],
        second.positions[0] + crate::fixed::V3::splat(crate::fixed::ONE)
    );
    first.positions.extend(
        second
            .positions
            .into_iter()
            .skip(1)
            .map(|p| p + crate::fixed::V3::splat(crate::fixed::ONE)),
    );
    for mut tri in second.triangles {
        tri.indices = tri.indices.map(|i| if i == 0 { 6 } else { i + 7 });
        first.triangles.push(tri);
    }
    assert_eq!(
        first
            .inspect(
                crate::fixed::Affine::IDENTITY,
                crate::fixed::Matrix3::IDENTITY
            )
            .unwrap_err()
            .code,
        "non_manifold_vertex"
    );
}

#[test]
fn damaged_topology_never_receives_a_clean_report() {
    let unit = || mesh(json!({"type":"box","size":[1,1,1]}));
    let code = |m: Mesh| {
        m.inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )
        .unwrap_err()
        .code
    };
    let mut m = unit();
    m.triangles.pop();
    assert_eq!(code(m), "invalid_edge");
    let mut m = unit();
    m.triangles[0].indices[1] = m.triangles[0].indices[2];
    assert_eq!(code(m), "degenerate_triangle");
    for invalid in [
        crate::fixed::V3::ZERO,
        crate::fixed::V3::splat(crate::fixed::INVALID),
        crate::fixed::V3::Y,
    ] {
        let mut m = unit();
        m.triangles[0].normals[0] = invalid;
        assert_eq!(code(m), "invalid_normal");
    }
    let mut m = unit();
    for tri in &mut m.triangles {
        tri.indices.swap(1, 2);
        tri.normals = tri.normals.map(|n| -n);
    }
    assert_eq!(code(m), "invalid_volume");
}

fn cube(id: &str) -> Value {
    json!({"part_id":id,"material":"ink","shape":{"type":"box","size":[2,2,2]}})
}

fn spec(parts: Vec<Value>) -> Vec<u8> {
    serde_json::to_vec(&json!({"materials":[{"id":"ink","color":[1,2,3]}],"parts":parts})).unwrap()
}

#[test]
fn parent_after_child_and_nonuniform_scale_produce_world_metrics() {
    let mut child = cube("child");
    child["parent"] = json!("root");
    child["translate"] = json!([2, 0, 0]);
    let mut root = cube("root");
    root["rotate_deg"] = json!([0, 0, 90]);
    root["scale"] = json!([2, 1, crate::exact::decimal(5, 1)]);
    root["translate"] = json!([3, 5, 7]);
    let scene = Scene::parse(&spec(vec![child, root])).unwrap();
    let child = &scene.parts[0];
    assert!(
        child
            .bounds
            .min
            .abs_diff_eq(V3::new(q(2), q(7), q(13) / q(2)), ONE / q(100000))
    );
    assert!(
        child
            .bounds
            .max
            .abs_diff_eq(V3::new(q(4), q(11), q(15) / q(2)), ONE / q(100000))
    );
    assert!(
        (child.volume - crate::fixed::q(8)).abs() < crate::fixed::ONE / crate::fixed::q(100000)
    );
    let report = scene.report();
    assert_eq!(report["total"]["triangles"], 24);
    assert_eq!(report["warnings"], json!([]));
}

#[test]
fn rejects_ambiguous_polygons_and_invalid_dimensions_at_the_boundary() {
    let mut part = cube("bad");
    let cases = [
        json!([[0, 0], [0, 1], [1, 0]]),
        json!([[0, 0], [1, 1], [0, 1], [1, 0]]),
        json!([[0, 0], [1, 0], [1, 0], [0, 1]]),
        json!([[0, 0], [1, 0], [2, 0], [0, 1]]),
        json!([[0, 0], [2, 0], [2, 2], [1, 0], [0, 2]]),
    ];
    for points in cases {
        part["shape"] = json!({"type":"extrude","points":points,"height":1});
        let err = Scene::parse(&spec(vec![part.clone()])).err().unwrap();
        assert_eq!(err.code, "invalid_polygon");
        assert_eq!(err.part_id.as_deref(), Some("bad"));
    }
    for (shape, code) in [
        (json!({"type":"box","size":[1,0,2]}), "invalid_dimension"),
        (
            json!({"type":"sphere","segments":3,"rings":1,"radius":1}),
            "invalid_count",
        ),
        (
            json!({"type":"cone","segments":2,"height":2,"radius":1}),
            "invalid_count",
        ),
        (
            json!({"type":"cylinder","segments":8,"height":2,"radius":1,"wall":1}),
            "invalid_dimension",
        ),
        (
            json!({"type":"cone","segments":6,"height":2,"radius":1,"wall":crate::exact::decimal(1,1)}),
            "invalid_dimension",
        ),
        (
            json!({"type":"box","size":[1,2,3],"typo":4}),
            "invalid_spec",
        ),
    ] {
        part["shape"] = shape;
        assert_eq!(
            Scene::parse(&spec(vec![part.clone()])).err().unwrap().code,
            code
        );
    }
}

#[test]
fn bad_references_cycles_and_precision_loss_are_explicit_errors() {
    let code = |parts| Scene::parse(&spec(parts)).err().unwrap().code;
    assert_eq!(code(vec![]), "empty_scene");
    assert_eq!(code(vec![cube("x"), cube("x")]), "duplicate_part");
    let mut a = cube("a");
    let mut b = cube("b");
    a["parent"] = json!("b");
    assert_eq!(code(vec![a.clone()]), "missing_parent");
    b["parent"] = json!("a");
    assert_eq!(code(vec![a, b]), "parent_cycle");
    let mut a = cube("a");
    a["material"] = json!("unknown");
    assert_eq!(code(vec![a]), "missing_material");
    let mut a = cube("a");
    a["scale"] = json!([1, -1, 1]);
    assert_eq!(code(vec![a]), "invalid_transform");
    let mut a = cube("a");
    a["translate"] = json!([crate::exact::decimal(10000000000, 0), 0, 0]);
    assert_eq!(code(vec![a]), "degenerate_triangle");
}

#[test]
fn bounds_warn_about_buried_and_disconnected_assemblies() {
    let mut a = cube("loose_a");
    a["translate"] = json!([0, 5, 0]);
    let mut b = cube("loose_b");
    b["translate"] = json!([0, 7, 0]);
    let scene = Scene::parse(&spec(vec![cube("base"), cube("buried"), a, b])).unwrap();
    let report = scene.report();
    let warnings = report["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 3);
    assert_eq!(warnings[0]["kind"], "aabb_overlap");
    assert_eq!(
        warnings[0]["fraction_of_smaller"],
        crate::exact::decimal(10, 1)
    );
    assert_eq!(warnings[1]["kind"], "aabb_floating");
    assert_eq!(warnings[2]["kind"], "aabb_floating");
}

#[test]
fn lamp_joins_and_hollow_clearances_are_measured_in_local_space() {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/01_desk_lamp/lamp.json"
    ))
    .unwrap();
    let scene = Scene::parse(&bytes).unwrap();
    let part = |id: &str| scene.parts.iter().find(|p| p.id == id).unwrap();
    let bounds_in = |reference: &str, id: &str| {
        let inverse = part(reference).world.inverse();
        crate::scene::Bounds::from_points(part(id).positions().map(|v| inverse.transform_point3(v)))
    };
    let bulb = bounds_in("shade", "bulb");
    let socket = bounds_in("shade", "socket");
    let shade = bounds_in("shade", "shade");
    let rim = bounds_in("shade", "rim");
    // The socket grips the globe, the rolled rim meets the shade's lower cap.
    assert!((q(5) / q(1000)..q(7) / q(1000)).contains(&(bulb.max.y - socket.min.y)));
    assert!((shade.min.y - rim.max.y).abs() < ONE / q(1000000));
    assert!(bounds_in("lower_arm", "lower_link").min.z > bounds_in("lower_arm", "upper_arm").max.z);
    assert!(bounds_in("housing", "wrist_front_bolt").min.y > bounds_in("housing", "housing").max.y);

    // These pairs overlap in world AABBs. Every vertex of the enclosed solid
    // must stay on the open side of every inward wall of the convex bore.
    for (shell, inside, clearance) in [
        ("shade", "bulb", q(34) / q(1000)),
        ("shade", "socket", q(6) / q(1000)),
        ("rim", "bulb", q(56) / q(1000)),
    ] {
        let p = part(shell);
        use crate::fixed::*;
        let inverse = p.world.inverse();
        let points: Vec<_> = part(inside)
            .positions()
            .map(|v| inverse.transform_point3(v))
            .collect();
        let mut minimum = Q::MAX;
        for tri in &p.mesh.triangles {
            let [a, b, c] = tri.indices.map(|i| p.mesh.positions[i as usize]);
            let n = (b - a).cross(c - a).normalize();
            if n.dot(V3::new(a.x, ZERO, a.z)) < ZERO {
                for &v in &points {
                    minimum = minimum.min(n.dot(v - a));
                }
            }
        }
        assert!(
            minimum != Q::MAX && minimum.is_finite() && minimum > clearance,
            "{shell}/{inside}: {minimum}"
        );
    }
}

#[test]
fn atlas_checks_overlap_interior_and_accepts_shared_edges() {
    use crate::fixed::*;
    use crate::uv::overlap;
    let a = [V2::ZERO, V2::X, V2::Y];
    assert!(!overlap(a, [V2::splat(ONE), V2::X, V2::Y]));
    assert!(overlap(a, [V2::Y, V2::X, V2::ZERO]));
    assert!(overlap(
        a,
        a.map(|v| v * (q(1) / q(10)) + V2::splat(q(2) / q(10)))
    ));
    assert!(!overlap(a, a.map(|v| v + V2::Y)));
}

#[test]
fn every_primitive_has_bounded_deterministic_uv_and_orthonormal_tangents() {
    let mut shapes = vec![
        json!({"type":"box","size":[crate::exact::decimal(3,1),crate::exact::decimal(3,1),crate::exact::decimal(3,1)]}),
        json!({"type":"extrude","height":1,"points":[[0,0],[2,0],[2,1],[1,1],[1,2],[0,2]]}),
    ];
    for n in [3, 4, 6, 11, 12, 17, 32] {
        shapes.push(json!({"type":"sphere","radius":1,"rings":n,"segments":n}));
        shapes.push(json!({"type":"cone","height":2,"radius":1,"segments":n}));
        shapes.push(
            json!({"type":"cone","height":2,"radius":1,"top_radius":crate::exact::decimal(12,1),"segments":n,"wall":crate::exact::decimal(1,1)}),
        );
        shapes.push(
            json!({"type":"cylinder","height":crate::exact::decimal(15,1),"radius":1,"segments":n}),
        );
    }
    for shape in shapes {
        let mut p = cube("item");
        p["shape"] = shape.clone();
        let input = spec(vec![p]);
        let scene = Scene::parse(&input).unwrap_or_else(|err| panic!("{shape} {err:?}"));
        let again = Scene::parse(&input).unwrap();
        assert_eq!(scene.uv.total, again.uv.total);
        assert_eq!(scene.uv.total["overlap_ratio"], crate::exact::decimal(0, 0));
        assert!(scene.uv.total["texels_per_meter"].fixed_value().unwrap() > crate::fixed::ZERO);
        for (i, face) in scene.uv.parts[0].iter().enumerate() {
            let tri = &scene.parts[0].mesh.triangles[i];
            assert_eq!(face.uv, again.uv.parts[0][i].uv);
            use crate::fixed::*;
            let [a, b, c] = face.uv;
            assert_ne!((b - a).perp_dot(c - a), ZERO);
            for (j, t) in face.tangent.iter().enumerate() {
                assert!(face.uv[j].min_element() > ZERO && face.uv[j].max_element() < ONE);
                assert!(t.truncate().is_normalized());
                assert!(
                    t.truncate().dot(tri.normals[j]).abs()
                        < crate::fixed::ONE / crate::fixed::q(100_000)
                );
                assert_eq!(t.w.abs(), ONE);
            }
        }
    }
}

#[test]
fn bake_requires_explicit_seed_and_valid_sample_ranges() {
    let mut model: Value = serde_json::from_slice(&spec(vec![cube("cube")])).unwrap();
    model["bake"] = json!({"resolution":2048,"ao_radius":crate::exact::decimal(5,1),"ao_samples":8,"edge_width":crate::exact::decimal(2,2)});
    let failure = |model: &Value| {
        Scene::parse(&serde_json::to_vec(model).unwrap())
            .err()
            .unwrap()
            .code
    };
    assert_eq!(failure(&model), "invalid_spec");
    model["bake"]["seed"] = json!(0);
    for (field, value) in [
        ("resolution", 1000),
        ("ao_radius", 0),
        ("ao_samples", 65),
        ("edge_width", -1),
    ] {
        let mut bad = model.clone();
        bad["bake"][field] = json!(value);
        assert_eq!(failure(&bad), "invalid_bake");
    }
    model["materials"][0]["finish"] = json!({"id":"bad","pattern":"brushed","period_mm":0,"relief_mm":crate::exact::decimal(1,1),"roughness_variation":crate::exact::decimal(2,1)});
    assert_eq!(failure(&model), "invalid_material");
    model.as_object_mut().unwrap().remove("bake");
    assert_eq!(failure(&model), "missing_bake");
}

fn checked(shape: Value) -> Scene {
    let mut p = cube("test");
    p["shape"] = shape;
    Scene::parse(&spec(vec![p])).unwrap()
}

#[test]
fn lathe_handles_poles_bores_spherical_sag_and_analytic_fillet_normals() {
    let lathe =
        |profile| json!({"type":"lathe","profile":profile,"segments":96,"fillet_segments":8});
    let solid = checked(lathe(
        json!([{"r":0,"y":-1},{"r":1,"y":-1},{"r":1,"y":1},{"r":0,"y":1}]),
    ));
    let tube = checked(lathe(
        json!([{"r":crate::exact::decimal(7,1),"y":-1},{"r":1,"y":-1},{"r":1,"y":1},{"r":crate::exact::decimal(7,1),"y":1}]),
    ));
    assert_eq!(solid.report()["total"]["euler_characteristic"], 2);
    assert_eq!(tube.report()["total"]["euler_characteristic"], 0);
    assert!(
        (solid.parts[0].volume * crate::fixed::q(51) / crate::fixed::q(100) - tube.parts[0].volume)
            .abs()
            < crate::fixed::ONE / crate::fixed::q(1000000)
    );
    let curved = checked(lathe(
        json!([{"r":0,"y":crate::exact::decimal(-1,1),"spherical":true},{"r":crate::exact::decimal(8,1),"y":0},
        {"r":1,"y":0,"fillet":crate::exact::decimal(5,2)},{"r":1,"y":crate::exact::decimal(2,1),"fillet":crate::exact::decimal(5,2)},{"r":crate::exact::decimal(8,1),"y":crate::exact::decimal(2,1),"spherical":true},{"r":0,"y":crate::exact::decimal(3,1)}]),
    ));
    let p = &curved.parts[0];
    use crate::fixed::*;
    let mut tangent_count = 0;
    for tri in &p.mesh.triangles {
        for (idx, normal) in tri.indices.into_iter().zip(tri.normals) {
            let v = p.mesh.positions[idx as usize];
            let radius = v.x.hypot(v.z);
            if radius > (q(951) / q(1000)) && v.y < (q(49) / q(1000)) {
                let center = V3::new(v.x, ZERO, v.z).normalize() * (q(95) / q(100))
                    + V3::Y * (q(5) / q(100));
                assert!(((v - center).length() - (q(5) / q(100))).abs() < (q(1) / q(1000000u128)));
                assert!(normal.dot((v - center).normalize()) > (q(99999) / q(100000)));
                tangent_count += 1;
            }
            if v.y > (q(201) / q(1000)) {
                let center = V3::new(ZERO, -(q(295) / q(100)), ZERO);
                assert!((v - center).normalize().dot(normal) > (q(99999) / q(100000)));
            }
        }
    }
    assert!(tangent_count > 100);
}

#[test]
fn bevel_is_a_closed_cut_on_convex_and_concave_and_hollow_solids() {
    for shape in [
        json!({"type":"box","size":[4,2,3]}),
        json!({"type":"cylinder","radius":1,"height":2,"segments":36}),
        json!({"type":"cylinder","radius":1,"height":2,"segments":36,"wall":crate::exact::decimal(4,1)}),
        json!({"type":"extrude","height":2,"points":[[0,0],[3,0],[3,1],[1,1],[1,3],[0,3]]}),
    ] {
        let base = checked(shape.clone());
        let mut count = 0;
        for segments in [1, 2, 3, 6] {
            let mut rounded = shape.clone();
            rounded["bevel"] = json!({"radius":crate::exact::decimal(11,2),"segments":segments});
            let scene = checked(rounded);
            let part = &scene.parts[0];
            assert!(part.volume < base.parts[0].volume);
            assert!(part.mesh.triangles.len() > count);
            count = part.mesh.triangles.len();
            assert_eq!(scene.uv.total["overlap_ratio"], crate::exact::decimal(0, 0));
            assert_eq!(
                base.report()["total"]["euler_characteristic"],
                scene.report()["total"]["euler_characteristic"]
            );
        }
    }
}

#[test]
fn invalid_cut_and_axis_and_self_crossing_profile_are_rejected() {
    for (shape, code) in [
        (
            json!({"type":"box","size":[1,1,1],"bevel":{"radius":crate::exact::decimal(51,2),"segments":4}}),
            "invalid_bevel",
        ),
        (
            json!({"type":"cylinder","height":1,"radius":1,"wall":crate::exact::decimal(1,1),"segments":16,"bevel":{"radius":crate::exact::decimal(6,2),"segments":4}}),
            "invalid_bevel",
        ),
        (
            json!({"type":"lathe","segments":20,"profile":[{"r":1,"y":0},{"r":2,"y":0,"fillet":crate::exact::decimal(6,1)},{"r":2,"y":1,"fillet":crate::exact::decimal(6,1)},{"r":1,"y":1}]}),
            "invalid_fillet",
        ),
        (
            json!({"type":"lathe","segments":20,"profile":[{"r":0,"y":0},{"r":1,"y":0},{"r":1,"y":1}]}),
            "invalid_profile",
        ),
        (
            json!({"type":"lathe","segments":20,"profile":[{"r":1,"y":0},{"r":2,"y":1},{"r":2,"y":0},{"r":1,"y":1}]}),
            "invalid_polygon",
        ),
    ] {
        let mut part = cube("fail");
        part["shape"] = shape;
        let e = Scene::parse(&spec(vec![part])).err().unwrap();
        assert_eq!(e.code, code);
        assert_eq!(e.part_id.as_deref(), Some("fail"));
    }
}

fn assembly(extra: Value) -> Result<Scene, crate::error::Error> {
    let mut s: Value = serde_json::from_slice(&spec(vec![cube("root")])).unwrap();
    for (k, v) in extra.as_object().unwrap() {
        s[k] = v.clone();
    }
    Scene::parse(&serde_json::to_vec(&s).unwrap())
}

#[test]
fn fillet_assembly_native_sparse_pairs_keep_far_assertions_and_order() {
    let n = 64;
    let parts: Vec<_> = (0..n)
        .map(|i| {
            let mut p = cube(&format!("part{i}"));
            p["translate"] = json!([2 * i, 0, 0]);
            p
        })
        .collect();
    let mut model = json!({"parts":parts,"assembly_tolerance":crate::exact::decimal(1,6),
        "checks":[{"a":"part63","b":"part0","gap":124}]});
    let s = assembly(model.clone()).unwrap();
    assert_eq!(s.assembly["pairs_tested"], n);
    assert_eq!(s.assembly["assertions"][0]["gap"], 124);
    for i in 0..n - 1 {
        assert_eq!(
            s.assembly["contacts"][i]["parts"],
            json!([format!("part{i}"), format!("part{}", i + 1)])
        );
    }
    model["checks"][0]["gap"] = json!(123);
    assert_eq!(assembly(model.clone()).err().unwrap().code, "contact_gap");
    model["checks"] = json!([]);
    model["parts"][32]["translate"] = json!([60, 0, 0]);
    assert_eq!(assembly(model).err().unwrap().code, "interference");
}
#[test]
fn opposing_frames_match_after_twist_parent_transform_and_offset() {
    let root = json!({"part_id":"base","material":"ink","shape":{"type":"box","size":[2,2,2]},
        "rotate_deg":[13,17,31],"scale":[crate::exact::decimal(15,1),1,2],"anchors":{"seat":{"origin":[0,1,0],"normal":[0,1,0],"tangent":[1,0,0]}}});
    let mut child = cube("top");
    child["scale"] = json!([
        crate::exact::decimal(2, 1),
        crate::exact::decimal(5, 1),
        crate::exact::decimal(25, 2)
    ]);
    child["parent"] = json!("base");
    child["attach"] = json!({"parent_anchor":"seat","self_anchor":"-z","twist_deg":90,"offset":[crate::exact::decimal(25,2),crate::exact::decimal(2,2),0],"gap":crate::exact::decimal(2,2)});
    let mut extra = json!({"parts":[child,root]});
    let s = assembly(extra.clone()).unwrap();
    let (a, b) = (&s.parts[0], &s.parts[1]);
    let aa = a.anchors["-z"].world(a.world, a.normal_matrix);
    let bb = b.anchors["seat"].world(b.world, b.normal_matrix);
    use crate::fixed::*;
    assert!(
        aa.origin.abs_diff_eq(
            b.world
                .transform_point3(V3::new(q(25) / q(100), q(102) / q(100), ZERO)),
            ONE / q(1_000_000)
        )
    );
    assert!(aa.normal.dot(bb.normal) < -(q(99999) / q(100000)));
    assert!(aa.tangent.dot(bb.tangent).abs() < (q(1) / q(1000000u128)));
    assert_eq!(s.assembly["assertions"].as_array().unwrap().len(), 1);
    extra["parts"][0]["attach"]["gap"] = json!(crate::exact::decimal(0, 0));
    assert_eq!(assembly(extra.clone()).err().unwrap().code, "contact_gap");
    extra["parts"][0]["attach"]["self_anchor"] = json!("missing");
    assert_eq!(
        assembly(extra.clone()).err().unwrap().code,
        "missing_anchor"
    );
    extra["parts"][0]["translate"] = json!([0, 0, 0]);
    assert_eq!(assembly(extra).err().unwrap().code, "invalid_attach");
}

#[test]
fn actual_mesh_checks_reject_penetration_but_measure_empty_bores() {
    let outer = json!({"part_id":"tube","material":"ink","shape":{"type":"cylinder","radius":2,"height":3,"wall":crate::exact::decimal(75,2),"segments":64}});
    let inner = json!({"part_id":"pin","material":"ink","shape":{"type":"cylinder","radius":1,"height":3,"segments":64}});
    let mut model = json!({"parts":[outer,inner],"checks":[{"a":"tube","b":"pin","gap":(crate::fixed::ONE/crate::fixed::q(4)*(crate::fixed::PI/crate::fixed::q(64)).cos())}]});
    let s = assembly(model.clone()).unwrap();
    assert_eq!(s.report()["warnings"][0]["kind"], "aabb_overlap");
    assert_eq!(s.assembly["contacts"], json!([]));
    model["assembly_tolerance"] = json!(crate::exact::decimal(1, 6));
    assert_eq!(assembly(model.clone()).err().unwrap().code, "floating_part");
    model["parts"][1]["translate"] = json!([crate::exact::decimal(26, 2), 0, 0]);
    assert_eq!(assembly(model).err().unwrap().code, "interference");
    for (offset, size) in [
        (
            [
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
            ],
            [
                crate::exact::decimal(2, 0),
                crate::exact::decimal(2, 0),
                crate::exact::decimal(2, 0),
            ],
        ),
        (
            [
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
            ],
            [
                crate::exact::decimal(3, 1),
                crate::exact::decimal(3, 1),
                crate::exact::decimal(3, 1),
            ],
        ),
        (
            [
                crate::exact::decimal(19, 1),
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
            ],
            [
                crate::exact::decimal(2, 0),
                crate::exact::decimal(2, 0),
                crate::exact::decimal(2, 0),
            ],
        ),
        (
            [
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
                crate::exact::decimal(0, 0),
            ],
            [
                crate::exact::decimal(1, 1),
                crate::exact::decimal(4, 0),
                crate::exact::decimal(5, 2),
            ],
        ),
    ] {
        let mut b = cube("b");
        b["translate"] = json!(offset);
        b["shape"]["size"] = json!(size);
        let e = assembly(
            json!({"assembly_tolerance":crate::exact::decimal(1,6),"parts":[cube("a"),b]}),
        )
        .err()
        .unwrap();
        assert_eq!(e.code, "interference", "{e:?}");
    }
}

#[test]
fn linear_circular_and_reflected_subassemblies_keep_stable_parent_ids() {
    let model = json!({
        "templates":{"stud":[
            {"part_id":"cap","material":"ink","parent":"washer","shape":{"type":"cylinder","radius":crate::exact::decimal(1,1),"height":crate::exact::decimal(6,2),"segments":12},
             "attach":{"parent_anchor":"top","self_anchor":"bottom","gap":0}},
            {"part_id":"washer","material":"ink","shape":{"type":"cylinder","radius":crate::exact::decimal(13,2),"height":crate::exact::decimal(2,2),"segments":12,"wall":crate::exact::decimal(5,2)}}]},
        "instances":[
            {"id":"arc","template":"stud","parent":"root","attach":{"parent_anchor":"top","self_anchor":"bottom","offset":[crate::exact::decimal(8,1),0,0],"gap":0},
             "array":{"type":"circular","count":9,"axis":"y"}},
            {"id":"pair","template":"stud","parent":"root","attach":{"parent_anchor":"+x","self_anchor":"bottom","gap":0},
             "array":{"type":"mirror","axis":"x"}},
            {"id":"row","template":"stud","parent":"root","attach":{"parent_anchor":"bottom","self_anchor":"bottom","offset":[crate::exact::decimal(-5,1),0,0],"gap":0},
             "array":{"type":"linear","count":3,"step":[crate::exact::decimal(5,1),0,0]}}],"assembly_tolerance":crate::exact::decimal(1,6)
    });
    let s = assembly(model.clone()).unwrap();
    assert_eq!(s.parts.len(), 29);
    assert_eq!(s.assembly["assertions"].as_array().unwrap().len(), 28);
    let part = |name: &str| s.parts.iter().find(|p| p.id == name).unwrap();
    assert_eq!(
        s.parts[part("arc.08.cap").parent.unwrap()].id,
        "arc.08.washer"
    );
    assert_eq!(part("pair.01.cap").parity, -crate::fixed::ONE);
    assert!(
        (part("pair.01.cap").bounds.min.x + part("pair.00.cap").bounds.max.x).abs()
            < ONE / q(1000000)
    );
    assert!(part("row.02.cap").bounds.min.x > q(39) / q(100));
    assert_eq!(s.report(), assembly(model.clone()).unwrap().report());
    let mut bad = model;
    bad["instances"][0]["array"]["count"] = json!(0);
    assert_eq!(assembly(bad).err().unwrap().code, "invalid_array");
}

#[test]
fn blind_hex_socket_replaces_the_cap_without_tearing_the_rim() {
    let mut s = json!({"type":"cylinder","radius":5,"height":4,"segments":48,
        "bevel":{"radius":crate::exact::decimal(33,2),"segments":3},"socket":{"radius":2,"depth":crate::exact::decimal(23,1),"chamfer":crate::exact::decimal(25,2)}});
    let hole = checked(s.clone());
    let m = &hole.parts[0].mesh;
    assert_eq!(hole.report()["total"]["euler_characteristic"], 2);
    assert!(
        m.positions
            .iter()
            .any(|p| (*p + V3::Y * (q(3) / q(10))).abs().max_element() <= ONE / q(1_000_000))
    );
    use crate::fixed::*;
    let mouth = m
        .positions
        .iter()
        .filter(|p| p.y == TWO)
        .map(|p| p.x.hypot(p.z))
        .min()
        .unwrap();
    assert!((mouth - q(9) / q(4) * (PI / q(6)).cos()).abs() < ONE / q(1000000));
    s["segments"] = json!(47);
    assert_eq!(
        serde_json::from_value::<Shape>(s)
            .unwrap()
            .build()
            .unwrap_err()
            .code,
        "invalid_socket"
    );
}

#[test]
fn substrate_opacity_and_cylindrical_stencil_parameters_are_checked() {
    let mut m = json!({
        "bake":{"resolution":256,"ao_radius":crate::exact::decimal(1,1),"ao_samples":4,"edge_width":crate::exact::decimal(1,2),"seed":75},
        "materials":[{"id":"ink","color":[20,22,25],"opacity":crate::exact::decimal(4,1),
            "patina":{"id":"wear","wear":crate::exact::decimal(7,1),"scratches":crate::exact::decimal(2,1),"dirt":crate::exact::decimal(0,0),"oil":crate::exact::decimal(0,0),"oxide":crate::exact::decimal(0,0),
                "substrate":{"color":[212,221,229],"metallic":crate::exact::decimal(95,2),"roughness":crate::exact::decimal(29,2)}}}]
    });
    assembly(m.clone()).unwrap();
    for (path, x) in [
        (
            "/materials/0/patina/substrate/roughness",
            crate::exact::decimal(-1, 2),
        ),
        (
            "/materials/0/patina/substrate/metallic",
            crate::exact::decimal(11, 1),
        ),
        ("/materials/0/opacity", crate::exact::decimal(0, 0)),
    ] {
        let mut bad = m.clone();
        *bad.pointer_mut(path).unwrap() = json!(x);
        assert_eq!(assembly(bad).err().unwrap().code, "invalid_material");
    }
    let mut p = cube("part");
    p["decal"] = json!({"id":"mark","text":"1.4","projection":"cylindrical","right":[1,0,0],
        "up":[0,1,0],"center":[0,0,0],"height_mm":5,"color":[255,255,255],"engraving_mm":crate::exact::decimal(2,2)});
    m["parts"] = json!([p]);
    assert_eq!(assembly(m).err().unwrap().code, "invalid_decal");
}

#[test]
fn mirrored_tight_fit_uses_consistent_plane_and_edge_orientation() {
    let mut model = json!({
        "assembly_tolerance":crate::exact::decimal(1,6),
        "templates":{"pin":[
            {"part_id":"washer","material":"ink","shape":{"type":"cylinder","radius":crate::exact::decimal(24,2),"height":crate::exact::decimal(8,2),
                "wall":crate::exact::decimal(1,1),"segments":48,"bevel":{"radius":crate::exact::decimal(12,3),"segments":3}}},
            {"part_id":"pin","material":"ink","parent":"washer",
                "attach":{"parent_anchor":"center","self_anchor":"center","gap":0},
                "shape":{"type":"cylinder","radius":crate::exact::decimal(14,2),"height":crate::exact::decimal(8,2),"segments":48}}]},
        "instances":[{"id":"pins","template":"pin","parent":"root",
            "attach":{"parent_anchor":"top","self_anchor":"bottom","offset":[crate::exact::decimal(5,1),0,0],"gap":0},
            "array":{"type":"mirror","axis":"x"}}]
    });
    let scene = assembly(model.clone()).unwrap();
    assert_eq!(scene.assembly["assertions"].as_array().unwrap().len(), 4);
    model["templates"]["pin"][1]["shape"]["radius"] = json!(crate::exact::decimal(142, 3));
    assert_eq!(assembly(model).err().unwrap().code, "interference");
}
