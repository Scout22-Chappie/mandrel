use crate::fixed::*;
use crate::mesh::{Mesh, Shape};

use serde_json::{Value, json};

fn checked(v: Value) -> (Mesh, Q) {
    let shape: Shape = serde_json::from_value(v).unwrap();
    let mut m = shape.build().unwrap();
    m.project_charts(&shape);
    let (_, volume, _, _) = m
        .inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )
        .unwrap();
    assert_eq!(m.charts.len(), m.triangles.len());
    for (_, [a, b, c]) in &m.charts {
        assert!((*b - *a).perp_dot(*c - *a).abs() > ZERO);
    }
    (m, volume)
}

#[test]
fn spline_derivative_and_chord_refinement() {
    let p = [V3::ZERO, V3::X, V3::Y, V3::Z, V3::splat(ONE)];
    let axis = crate::parametric::Axis::new(p.len(), 3, None).unwrap();
    let eval = |u| {
        axis.basis(u)
            .terms()
            .fold((V3::ZERO, V3::ZERO), |(x, d), (i, b, db)| {
                (x + p[i] * b, d + p[i] * db)
            })
    };
    for t in [(q(23) / q(100)), q(97) / q(100), ONE, (q(165) / q(100))] {
        let approx = (eval(t + (q(1) / q(1000000u128))).0 - eval(t - (q(1) / q(1000000u128))).0)
            / (q(2) / q(1000000u128));
        assert!(approx.distance(eval(t).1) < (q(1) / q(100000000u128)))
    }
    let patch = |z: Q, tolerance: Q| {
        let control: Vec<_> = (0..4)
            .map(|y| {
                (0..4)
                    .map(|x| [q(x), q(y), if x == 1 || x == 2 { z } else { ZERO }])
                    .collect::<Vec<_>>()
            })
            .collect();
        checked(
            json!({"type":"parametric_surface","control":control,"thickness":(q(1)/q(10)),"tolerance":tolerance}),
        )
    };
    let (flat, v) = patch(ZERO, q(1) / q(100));
    assert!((v - q(9) / q(10)).abs() < (q(1) / q(1000000u128)));
    assert_eq!(flat.positions.len(), 8);
    let (curved, _) = patch(q(7) / q(10), q(5) / q(1000));
    assert!(curved.positions.len() > patch(q(7) / q(10), q(1) / q(10)).0.positions.len());
    let n = curved.positions.len() / 2;
    for j in 0..n {
        assert!(
            (curved.positions[j].distance(curved.positions[j + n]) - q(1) / q(10)).abs()
                < (q(1) / q(1000000u128))
        )
    }
}

#[test]
fn generalized_path_transports_hollow_twisting_profile() {
    let v = json!({"type":"generalized_sweep","section":{"type":"circle","segments":16,"radius":(q(12)/q(100)),"wall":(q(25)/q(1000))},
        "control":[[0,0,0],[0,1,0],[1,1,0],[1,2,1],[2,3,1]],
        "scale":[[1,1],[(q(125)/q(100)),(q(8)/q(10))],[1,(q(89)/q(100))],[1,1],[2,1]],"up":[1,0,0],
        "twist_deg":[0,25,60,78,90],"tolerance":(q(4)/q(1000))});
    let (m, _) = checked(v.clone());
    assert_eq!(m.triangles.len(), m.positions.len() * 2);
    let ports = m.ports.unwrap();
    assert_eq!(ports[1].origin.to_array(), [TWO, q(3), ONE]);
    let mut bad = v;
    bad["scale"][0] = json!([-1, 1]);
    assert_eq!(
        serde_json::from_value::<Shape>(bad)
            .unwrap()
            .build()
            .unwrap_err()
            .code,
        "invalid_sweep"
    );
}

fn rejected(spec: Value) -> &'static str {
    serde_json::from_value::<Shape>(spec)
        .unwrap()
        .build()
        .unwrap_err()
        .code
}

#[test]
fn rational_joined_arcs_preserve_radius_and_ports() {
    let s = MID.sqrt();
    let mut spec = json!({
        "type":"generalized_sweep", "degree":2, "knots":[0,0,0,2,2,5,5,5],
        "control":[[1,0,0],[1,1,0],[0,1,0],[-1,1,0],[-1,0,0]],
        "weights":[1,s,1,s,1], "up":[0,0,1],
        "section":{"type":"circle","segments":8,"radius":(ONE/q(10))},
        "tolerance":(ONE/q(100))
    });
    let (m, _) = checked(spec.clone());
    let [start, end] = m.ports.unwrap();
    assert_eq!(start.origin, V3::X);
    assert_eq!(end.origin, -V3::X);
    assert!(start.normal.distance(-V3::Y) < ONE / q(1000000000));
    assert!(end.normal.distance(-V3::Y) < ONE / q(1000000000));
    let rings = &m.positions[..m.positions.len() - 2];
    let mut join = 0;
    for ring in rings.as_chunks::<8>().0 {
        let xy = ring[0].truncate(); // the first rail is parallel to the XY plane
        assert!((xy.length() - ONE).abs() < ONE / q(1000000000));
        if xy == V2::Y {
            join += 1;
        }
    }
    assert_eq!(join, 1);
    spec["weights"][1] = json!(0);
    assert_eq!(rejected(spec.clone()), "invalid_weights");
    spec["weights"][1] = json!(s);
    spec["knots"] = json!([0, 0, 0, 2, 1, 5, 5, 5]);
    assert_eq!(rejected(spec.clone()), "invalid_knots");
    spec["knots"] = json!([0, 0, 0, 2, 5, 5, 5, 5]);
    assert_eq!(rejected(spec), "invalid_knots");
}

#[test]
fn nonuniform_shell_projects_thickness_and_taper_normals() {
    // At u=1 the two active basis functions are 3/4 and 1/4. After
    // weighting they are equal: x=2 rather than 1.5 or 2.5.
    let row = [q(2), q(3), q(5), q(6)].map(|x| x / q(20));
    let mut spec = json!({
        "type":"parametric_surface","degree_u":2,"degree_v":1,
        "knots_u":[0,0,0,1,4,4,4],"knots_v":[-1,-1,1,1],
        "control":[[[0,0,0],[1,0,0],[3,0,0],[4,0,0]],[[0,1,0],[1,1,0],[3,1,0],[4,1,0]]],
        "weights":[[1,1,3,1],[2,2,6,2]],"thickness":[row,row],"tolerance":(ONE/q(50))
    });
    let (mesh, volume) = checked(spec.clone());
    let eps = ONE / q(1000000000);
    assert!((volume - q(4) / q(5)).abs() < eps);
    let (outer, inner) = mesh.positions.split_at(mesh.positions.len() / 2);
    assert!(
        outer
            .iter()
            .any(|p| p.x == TWO && (p.y * q(3) - TWO).abs() < eps)
    );
    for (p, inside) in outer.iter().zip(inner) {
        let thickness = (TWO + p.x) / q(20);
        assert!(inside.distance(*p - V3::Z * thickness) < eps);
    }
    let n = mesh.triangles[1].normals[0];
    assert!(n.distance(V3::new(-ONE, ZERO, -q(20)).normalize()) < eps);
    spec["thickness"][0][0] = json!(-1);
    assert_eq!(rejected(spec.clone()), "invalid_surface");
    spec["thickness"] = json!(ONE / q(10));
    spec["weights"][1] = json!([1, 1]);
    assert_eq!(rejected(spec), "invalid_weights");
}

#[test]
fn shell_refines_a_flat_patch_for_the_inner_skin() {
    let (mesh, _) = checked(json!({
        "type":"parametric_surface","degree_u":2,"degree_v":1,
        "control":[[[0,0,0],[1,0,0],[2,0,0]],[[0,1,0],[1,1,0],[2,1,0]]],
        "thickness":[[1,2,1],[1,2,1]],"tolerance":(ONE/q(100))
    }));
    assert!(mesh.positions.contains(&V3::new(ONE, ZERO, -q(3) * MID)));
    let inside = &mesh.positions[mesh.positions.len() / 2..];
    for edge in inside.windows(2).filter(|e| e[0].y == e[1].y) {
        let mid = (edge[0] + edge[1]) * MID;
        let depth = ONE + mid.x * (ONE - mid.x * MID);
        assert!((mid.z + depth).abs() <= ONE / q(100));
    }
}

#[test]
fn free_helix_follows_signed_fractional_turns_and_budgets_outer_rail() {
    let tolerance = ONE / q(50);
    let mut spec = json!({
        "type":"helix","axis":[0,0,1],"up":[1,0,0],"origin":[1,2,3],
        "radius":1,"pitch":1,"turns":(-q(5)/q(4)),"tolerance":tolerance,
        "section":{"type":"circle","radius":(ONE/q(10)),"wall":(ONE/q(25)),"segments":8}
    });
    let (mesh, _) = checked(spec.clone());
    let [start, end] = mesh.ports.unwrap();
    assert_eq!(start.origin, V3::new(TWO, TWO, q(3)));
    assert!(end.origin.distance(V3::new(ONE, ONE, q(17) / q(4))) < ONE / q(1000000));
    let outer = &mesh.positions[..mesh.positions.len() / 2];
    for step in outer.windows(9).step_by(8) {
        let mid = (step[0] + step[8]) * MID;
        let radius = (mid.truncate() - V2::new(ONE, TWO)).length();
        assert!(q(11) / q(10) - radius <= tolerance);
    }
    spec["tolerance"] = json!(ONE / q(1000000000));
    assert_eq!(rejected(spec.clone()), "tessellation_limit");
    spec["axis"] = json!([1, 0, 0]);
    assert_eq!(rejected(spec), "invalid_helix");
}

#[test]
fn boolean_source_attributes_and_signed_volumes() {
    for (op, volume) in [
        ("union", q(85) / q(10)),
        ("difference", q(75) / q(10)),
        ("intersection", MID),
    ] {
        let (_, actual) = checked(
            json!({"type":"csg","op":op,"left":{"type":"box","size":[2,2,2]},
            "right":{"type":"box","size":[1,1,1]},"translate":[1,(q(93)/q(1000)),-(q(17)/q(1000))]}),
        );
        assert!(
            (actual - volume).abs() < (q(1) / q(100000u128)),
            "{op} = {actual}"
        )
    }
}

#[test]
fn coplanar_contact_and_near_tangent_boolean() {
    let csg = |op: &str, x: Q, size: Q| {
        json!({"type":"csg","op":op,
        "left":{"type":"box","size":[2,2,2]},"right":{"type":"box","size":[size,size,size]},"translate":[x,0,0]})
    };
    for gap in [ZERO, ONE / q(1_000_000_000_000u64)] {
        let size = ONE / q(1024);
        let x = ONE + size * MID + gap;
        assert_eq!(checked(csg("difference", x, size)).1, q(8));
        assert_eq!(rejected(csg("intersection", x, size)), "empty_boolean");
    }
    assert_eq!(checked(csg("union", ZERO, TWO)).1, q(8));
    assert_eq!(checked(csg("intersection", ZERO, TWO)).1, q(8));
    assert_eq!(rejected(csg("difference", ZERO, TWO)), "empty_boolean");
    assert_eq!(checked(csg("union", TWO, TWO)).1, q(16));
    let overlap = ONE / q(1024);
    assert_eq!(
        checked(csg("intersection", TWO - overlap, TWO)).1,
        q(4) * overlap
    );
}

#[test]
fn lattice_volume_and_bevel_error() {
    let shape =
        |t: Q| json!({"type":"box","size":[2,1,2],"bevel":{"radius":(q(13)/q(100)),"tolerance":t}});
    let (stock, volume) = checked(shape(q(2) / q(1000)));
    assert!(checked(shape(q(2) / q(100))).0.positions.len() < stock.positions.len());
    let bend = |x: Q| {
        json!({"type":"ffd","source":shape(q(2)/q(1000)),
        "displacements":vec![vec![[[ZERO,ZERO,ZERO],[x,(q(25)/q(100)),ZERO]];2];2]})
    };
    let (_, v) = checked(bend(ONE));
    assert!((v - volume * q(15) / q(10)).abs() < (q(1) / q(100000u128)));
    assert_eq!(
        serde_json::from_value::<Shape>(bend(-q(3)))
            .unwrap()
            .build()
            .unwrap_err()
            .code,
        "invalid_ffd"
    );
    assert!(serde_json::from_value::<Shape>(json!({"type":"box","size":[2,2,2],"bevel":{"radius":(q(1)/q(100)),"tolerance":(q(1)/q(1000)),"segments":2}})).is_err());
}
