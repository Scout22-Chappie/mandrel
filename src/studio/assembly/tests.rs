use super::*;
use crate::storage::Encoding;
use std::time::Instant;
const ROOT: Key = Key {
    node: 0,
    primitive: 0,
};
fn triangle() -> [V3; 3] {
    [V3::ZERO, V3::X * num(5), V3::Y * num(5)]
}
fn scene(n: usize) -> Revision {
    let mut builder = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    builder.add("base", &triangle(), &[[0, 1, 2]]).unwrap();
    let src = builder.finish().unwrap();
    let mut doc = src.doc.clone();
    for i in 1..=n {
        let z = if i == n { 2 } else { 20 + i };
        doc["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"mesh":0,"translation":[0,0,num(z)/num(1000)],"scale":[-1,2,1]}));
        doc["scenes"][0]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!(i));
    }
    // Do not let untrusted accessor metadata affect broad-phase decisions.
    doc["accessors"][0]["min"] = json!([5000, 5000, 5000]);
    doc["accessors"][0]["max"] = json!([5001, 5001, 5001]);
    Revision {
        source: Some(Arc::new(src.with_doc(&doc).unwrap())),
        ..Default::default()
    }
}
fn compare(n: usize) {
    let rev = scene(n);
    let (target, closed) = rev.indexed_solid(ROOT).unwrap();
    let t = Instant::now();
    let mut exact = Q::MAX;
    for node in 1..=n {
        let (other, s) = rev.indexed_solid(Key { node, primitive: 0 }).unwrap();
        let (gap, _, hit) = target.posed_contact(&other, closed, s);
        assert!(!hit);
        exact = exact.min(gap);
    }
    let exhaustive = t.elapsed();
    let t = Instant::now();
    let index = Index::new(&rev, std::iter::once(ROOT)).unwrap();
    let cold = index.query(&rev, ROOT, &target, closed, true).unwrap();
    let build = t.elapsed();
    let t = Instant::now();
    let warm = index.query(&rev, ROOT, &target, closed, true).unwrap();
    let repeat = t.elapsed();
    assert!((exact - TWO).abs() < num(1000) * Q::ULP);
    assert_eq!(cold.gap, Some(exact));
    assert_eq!(warm.gap, cold.gap);
    assert_eq!(warm.tested, cold.tested);
    assert!(cold.tested < n && cold.hits.is_empty());
    assert_eq!(
        index
            .query(&rev, ROOT, &target, closed, false)
            .unwrap()
            .tested,
        0
    );
    println!(
        "assembly_instances outside={n} exhaustive_us={} cold_us={} warm_us={} narrow={} gap={exact}",
        exhaustive.as_micros(),
        build.as_micros(),
        repeat.as_micros(),
        cold.tested
    );
}
#[test]
fn fillet_assembly_nearest_matches_exhaustive() {
    compare(32);
    compare(256);
}
#[test]
#[ignore = "explicit shared-instance assembly measurement"]
fn fillet_assembly_large() {
    compare(4096);
}
#[test]
fn fillet_assembly_zero_gap_does_not_hide_containment_and_crossing() {
    let mut b = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    b.add("sheet", &triangle(), &[[0, 1, 2]]).unwrap();
    b.add("touch", &[V3::ZERO, -V3::X, -V3::Y], &[[0, 1, 2]])
        .unwrap();
    b.add(
        "cross",
        &[
            V3::new(ONE, ONE, -ONE),
            V3::new(ONE, ONE, ONE),
            V3::new(ONE, num(6), ONE),
        ],
        &[[0, 1, 2]],
    )
    .unwrap();
    let p = V3::splat(-num(2));
    b.add(
        "shell",
        &[
            p,
            p + V3::X * num(20),
            p + V3::Y * num(20),
            p + V3::Z * num(20),
        ],
        &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    )
    .unwrap();
    let rev = Revision {
        source: Some(Arc::new(b.finish().unwrap())),
        ..Default::default()
    };
    let index = Index::new(&rev, std::iter::once(ROOT)).unwrap();
    let (tree, closed) = rev.indexed_solid(ROOT).unwrap();
    for nearest in [true, false] {
        let m = index.query(&rev, ROOT, &tree, closed, nearest).unwrap();
        assert_eq!(m.gap, nearest.then_some(ZERO));
        assert_eq!(
            m.hits
                .iter()
                .map(|v| v["keys"][1]["node"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [2, 3]
        );
        assert_eq!(
            m.enforce(ZERO).unwrap_err().code,
            "fillet_self_intersection"
        );
    }
}
#[test]
fn fillet_assembly_sparse_edits_override_shared_instance_bounds() {
    let mut rev = scene(36);
    let key = Key {
        node: 26,
        primitive: 0,
    };
    let patch = rev.changes.entry(key).or_default();
    for (i, p) in triangle().into_iter().enumerate() {
        patch.positions.insert(i, p - V3::Z * num(45));
    }
    let index = Index::new(&rev, std::iter::once(ROOT)).unwrap();
    let (tree, s) = rev.indexed_solid(ROOT).unwrap();
    let result = index.query(&rev, ROOT, &tree, s, true).unwrap();
    assert!((result.gap.unwrap() - ONE).abs() < num(1000) * Q::ULP);
    assert_eq!(
        result.enforce(TWO).unwrap_err().code,
        "fillet_radius_too_large"
    );
}
#[test]
fn fillet_assembly_split_shared_edge_requires_second_material() {
    let mut b = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    b.add("a", &[V3::ZERO, V3::X, V3::Y, V3::X * MID], &[[0, 1, 2]])
        .unwrap();
    b.add("b", &[V3::X, V3::ZERO, -V3::Y], &[[0, 1, 2]])
        .unwrap();
    let src = b.finish().unwrap();
    let mut doc = src.doc.clone();
    let second = doc["meshes"][1]["primitives"][0].take();
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .unwrap()
        .push(second);
    doc["meshes"].as_array_mut().unwrap().pop();
    doc["nodes"][1] = json!({});
    let before = Revision {
        source: Some(Arc::new(src.with_doc(&doc).unwrap())),
        ..Default::default()
    };
    let mut after = before.clone();
    after.changes.entry(ROOT).or_default().topology.faces =
        Some(Arc::new(vec![[0, 3, 2], [3, 1, 2]]));
    let index = Index::new(&before, std::iter::once(ROOT)).unwrap();
    assert_eq!(
        index
            .protect_seams(&before, &after, &[ROOT])
            .unwrap_err()
            .code,
        "fillet_attribute_conflict"
    );
}
