use super::*;
use serde_json::{Value, json};
fn model(field: Value) -> Model {
    serde_json::from_value(
        json!({"bounds_mm":[[-32,-32,-32],[32,32,32]],"cell_mm":(num(15)/num(10)),"edge_mm":(num(177)/num(100)),"field":field}),
    )
    .unwrap()
}
fn ball(x: Q, r: Q) -> Value {
    json!({"type":"ellipsoid","center":[x,0,0],"radii":[r,r,r]})
}
fn euler(mesh: &Mesh) -> isize {
    let (_, volume, aspect, _) = mesh
        .inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )
        .unwrap();
    assert!(volume > ZERO && aspect < num(4), "{volume} {aspect}");
    mesh.positions.len() as isize - (mesh.triangles.len() / 2) as isize
}
#[test]
fn projected_ball_curvature_and_repeatability() {
    let s = model(ball(ZERO, num(17)));
    let a = s.build().unwrap();
    let b = s.build().unwrap();
    assert_eq!(a.positions, b.positions);
    assert_eq!(a.triangles, b.triangles);
    assert_eq!(a.charts, b.charts);
    assert_eq!(euler(&a), 2);
    let m = a.sdf.as_ref().unwrap();
    assert!(
        m.edge_cv < (num(23) / num(100))
            && m.min_normal_alignment > (num(97) / num(100))
            && m.p99_edge_altitude_ratio < (num(28) / num(10)),
        "{m:?}"
    );
    assert!(m.flips > 0 && m.collapses > 0);
    for t in &a.triangles {
        let p = t.indices.map(|i| a.positions[i as usize] * num(1000));
        for i in 0..3 {
            let j = (i + 1) % 3;
            let curvature = t.normals[i].distance(t.normals[j]) / p[i].distance(p[j]);
            assert!((p[i].length() - num(17)).abs() < (num(5) / num(1000000u128)));
            assert!((curvature - ONE / num(17)).abs() < (num(1) / num(100000)));
        }
    }
}
#[test]
fn blended_bore_and_hollow_shell() {
    let s = model(
        json!({"type":"smooth_subtract","radius":4,"a":{"type":"rounded_box","size":[46,42,38],"center":[0,0,0],"radius":6},"b":{"type":"capsule","a":[0,-30,0],"b":[0,30,0],"radius":10}}),
    );
    let m = s.build().unwrap();
    assert_eq!(euler(&m), 0);
    let hollow = model(json!({"type":"shell","thickness":6,"child":ball(ZERO,num(16))}))
        .build()
        .unwrap();
    assert_eq!(euler(&hollow), 4);
    assert_eq!(hollow.sdf.unwrap().boundary_components, 2);
    for op in ["smooth_union", "smooth_intersect"] {
        let s =
            model(json!({"type":op,"radius":6,"a":ball(num(6),num(14)),"b":ball(-num(6),num(14))}));
        let m = s.build().unwrap();
        assert_eq!(euler(&m), 2);
    }
}
#[test]
fn reject_detached_and_clipped_components() {
    let s = model(
        json!({"type":"smooth_union","radius":3,"a":ball(num(14),num(7)),"b":ball(-num(14),num(7))}),
    );
    assert_eq!(s.build().unwrap_err().code, "disconnected_sdf");
    assert_eq!(
        model(ball(num(30), num(10))).build().unwrap_err().code,
        "invalid_sdf"
    );
}
#[test]
fn closed_triangle_distance_and_orientation() {
    let f = model(json!({"type":"mirror","offset":0,"normal":[1,0,0],
        "child":{"type":"transform","translate":[5,0,0],"rotate_deg":[0,0,0],
        "child":{"type":"mesh_sdf","shape":{"type":"box","size":[(num(2)/num(100)),(num(3)/num(100)),(num(4)/num(100))]}}}}))
    .field
    .compile()
    .unwrap();
    for (p, d, n) in [
        (V::ZERO, -num(5), V::X),
        (
            V::new(num(8), num(19), ZERO),
            num(5),
            V::new(num(6) / num(10), num(8) / num(10), ZERO),
        ),
        (-V::X * num(17), TWO, -V::X),
    ] {
        let Sample(v, g) = f.sample(p);
        assert!(
            (v - d).abs() < (num(1) / num(100000u128))
                && n.distance(g) < (num(1) / num(100000u128)),
            "{v} {g}"
        );
    }
}
#[test]
fn variable_bezier_and_blend_chain_rule() {
    for kind in ["spline_ridge", "spline_tube"] {
        let s = model(
            json!({"type":"smooth_union","radius":5,"a":ball(ZERO,num(8)),"b":{
            "type":kind,"axis":[0,0,1],"knots":[
             {"at":[-19,-4,0],"outgoing":[-10,7,-2],"radius":5,"flat":(num(73)/num(100))},
             {"at":[17,5,1],"incoming":[9,-4,2],"radius":8,"flat":(num(92)/num(100))}]}}),
        );
        let f = s.field.compile().unwrap();
        for p in [
            V::new(ZERO, num(6), num(4)),
            V::new(-num(13), TWO, num(4)),
            V::new(num(9), num(4), num(6)),
        ] {
            let g = f.sample(p).1;
            for d in V::AXES {
                let fd = (f.sample(p + (num(1) / num(100000u128)) * d).0
                    - f.sample(p - (num(1) / num(100000u128)) * d).0)
                    / (num(2) / num(100000u128));
                assert!((fd - g.dot(d)).abs() < (num(1) / num(100000u128)));
            }
        }
        assert_eq!(euler(&s.build().unwrap()), 2);
    }
}
