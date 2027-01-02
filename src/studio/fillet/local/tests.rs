use super::*;
use crate::storage::Encoding;
use std::time::Instant;
const KEY: Key = Key {
    node: 0,
    primitive: 0,
};

// The guard surface shares the two outer support vertices. The fillet is at
// the tail of both streams, so treating window IDs as source IDs fails here.
fn panel(nx: usize, nz: usize) -> (Session, usize) {
    let strip = super::super::tests::fixture(num(5), 8, 2, ONE / num(20));
    let mut arc = geometry(&strip.current, KEY).unwrap();
    let count = (nx + 1) * (nz + 1) - 2;
    let mut points = Vec::with_capacity(count + arc.points.len());
    let mut faces = Vec::with_capacity(2 * nx * nz + arc.faces.len());
    let index = |i: usize, k: usize| match (i, k) {
        (0, 0) => count,
        (0, 1) => count + 11,
        _ => i * (nz + 1) + k - 2,
    };
    for i in 0..=nx {
        for k in 0..=nz {
            if i != 0 || k > 1 {
                points.push(V3::new(num(5), -num(i + 5), num(5 * k)));
            }
            if i < nx && k < nz {
                let [a, b, c, d] = [
                    index(i, k),
                    index(i + 1, k),
                    index(i, k + 1),
                    index(i + 1, k + 1),
                ];
                faces.extend([[a, c, b], [b, c, d]]);
            }
        }
    }
    points.append(&mut arc.points);
    faces.extend(arc.faces.iter().map(|f| f.map(|i| count + i)));
    let mut builder = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    assert_eq!(builder.add("panel", &points, &faces).unwrap(), KEY);
    let source = Arc::new(builder.finish().unwrap());
    let ids: BTreeSet<_> = (count..points.len()).collect();
    let region = Region {
        key: KEY,
        selected: ids.clone(),
        free: ids,
        thickness: vec![],
    };
    (
        Session {
            current: Arc::new(Revision {
                source: Some(source),
                region: Some(region),
                ..Default::default()
            }),
            ..Default::default()
        },
        count,
    )
}
fn request(op: &str) -> Value {
    json!({"op":op,"scope":"local","local_margin_mm":1})
}
fn call(s: &mut Session, c: Value) -> Value {
    s.run(json!([c])).unwrap()["results"][0].take()
}
fn exercise(nx: usize, nz: usize) {
    let (mut s, base) = panel(nx, nz);
    let clock = Instant::now();
    let hit = call(&mut s, request("detect_fillet"));
    let cold = clock.elapsed();
    assert_eq!(hit["fillets"].as_array().unwrap().len(), 1, "{hit}");
    let cache = s.fillet_window.clone().unwrap();
    let clock = Instant::now();
    let again = call(&mut s, request("detect_fillet"));
    let warm = clock.elapsed();
    assert_eq!(hit, again);
    assert!(Arc::ptr_eq(&cache, s.fillet_window.as_ref().unwrap()));
    let rebuild = json!({"op":"rebuild_fillet","scope":"local","local_margin_mm":1,
        "fillet_id":hit["fillets"][0]["fillet_id"],"chord_tolerance_mm":ONE/num(100),
        "budget":{"max_added_vertices":40,"max_removed_vertices":20,"max_added_faces":100,"max_removed_faces":40,"max_displacement_mm":1}});
    let mut copy = s.clone();
    let clock = Instant::now();
    let rebuilt = call(&mut copy, rebuild);
    let elapsed = clock.elapsed();
    assert_eq!(rebuilt["changes"]["added_vertices"], 10);
    let patch = &copy.current.changes[&KEY];
    assert_eq!(
        patch.topology.faces.as_ref().unwrap()[..2 * nx * nz],
        cache.parts[0].faces[..2 * nx * nz]
    );
    for v in &patch.topology.added {
        assert!((v.point.x.hypot(v.point.y) - num(5)).abs() < ONE / num(100000));
    }
    drop(copy);
    let mut edit = request("repair_fillet");
    edit["max_displacement_mm"] = json!(1);
    edit["fillet_id"] = hit["fillets"][0]["fillet_id"].clone();
    let clock = Instant::now();
    let result = call(&mut s, edit.clone());
    let repair = clock.elapsed();
    assert_eq!(result["changes"]["moved_vertices"], 1);
    let patch = &s.current.changes[&KEY];
    assert_eq!(
        patch.positions.keys().copied().collect::<Vec<_>>(),
        [base + 5]
    );
    let p = patch.positions[&(base + 5)];
    assert!((p.x.hypot(p.y) - num(5)).abs() < ONE / num(1_000_000));
    assert!(patch.topology.faces.is_none());
    println!(
        "fillet_window vertices={} faces={} window_faces={} cold_us={} warm_us={} repair_us={} rebuild_us={} moved=1",
        base + 22,
        2 * nx * nz + 20,
        cache.parts[0].face_ids.len(),
        cold.as_micros(),
        warm.as_micros(),
        repair.as_micros(),
        elapsed.as_micros()
    );
    if nx <= 64 {
        assert_eq!(
            s.run(json!([edit])).unwrap_err().code,
            "fillet_stale_revision"
        );
        call(&mut s, json!({"op":"undo"}));
        assert!(s.current.changes.is_empty());
        call(&mut s, json!({"op":"redo"}));
        assert_eq!(s.current.changes[&KEY].positions[&(base + 5)], p);
    }
}
#[test]
fn fillet_window_sparse_and_revision_bound() {
    exercise(8, 8);
    exercise(64, 32);
}
#[test]
#[ignore = "explicit million-face measurement"]
fn fillet_window_million() {
    exercise(1000, 500);
}
#[test]
fn fillet_window_rebuild_preserves_remote_faces_and_remaps_new_rows() {
    let (mut s, base) = panel(16, 8);
    let old = geometry(&s.current, KEY).unwrap();
    let cmd = json!({"op":"rebuild_fillet","scope":"local","local_margin_mm":1,"budget":{"max_added_vertices":40,"max_removed_vertices":20,"max_added_faces":100,"max_removed_faces":40,"max_displacement_mm":1}});
    let mut preview = cmd.clone();
    preview["preview_only"] = json!(true);
    let trial = call(&mut s, preview);
    assert!(s.current.changes.is_empty());
    let result = call(&mut s, cmd);
    assert_eq!(trial["changes"], result["changes"]);
    let next = geometry(&s.current, KEY).unwrap();
    assert_eq!(next.points[..base], old.points[..base]);
    assert_eq!(next.faces[..256], old.faces[..256]);
    assert_eq!(next.points.len(), old.points.len() + 10);
    assert!(next.faces.iter().flatten().all(|&v| v < next.points.len()));
    assert!(s.current.inspect_defects(KEY).unwrap()["self_hit"].is_null());
    let saved = s
        .current
        .src()
        .unwrap()
        .encode(&s.current.changes)
        .unwrap()
        .0;
    let loaded = glb::Source::decode(saved)
        .unwrap()
        .geometry(KEY, &Changes::new())
        .unwrap();
    assert_eq!(loaded.points, next.points);
    assert_eq!(loaded.faces, next.faces);
}
#[test]
fn fillet_window_fixed_ids_and_assembly_constraints_fail_closed() {
    let (mut s, base) = panel(10, 6);
    for extra in [
        json!({"fixed_vertices":[base+5]}),
        json!({"min_wall_mm":1}),
        json!({"min_clearance_mm":1}),
        json!({"fixed_vertices":[base-1]}),
    ] {
        let mut c = request("repair_fillet");
        c["max_displacement_mm"] = json!(1);
        c.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        assert!(s.run(json!([c])).is_err());
        assert!(s.current.changes.is_empty());
    }
}
#[test]
fn fillet_window_includes_disconnected_collision_and_does_not_partially_commit() {
    let strip = super::super::tests::fixture(num(5), 8, 2, ONE / num(20));
    let mut g = geometry(&strip.current, KEY).unwrap();
    let n = (V3::X + V3::Y).normalize();
    let t = V3::Z.cross(n);
    let p = n * num(5) + V3::Z * MID;
    // A small stationary cross-section pierces the repaired generator,
    // but not the original bulged surface. None of its rows are selected.
    g.points.extend([
        p - n / num(100),
        p + (n + t) / num(100),
        p + (n - t) / num(100),
    ]);
    g.faces.push([22, 23, 24]);
    let mut builder = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    builder.add("obstruction", &g.points, &g.faces).unwrap();
    let mut s = strip;
    Arc::make_mut(&mut s.current).source = Some(Arc::new(builder.finish().unwrap()));
    assert!(s.current.inspect_defects(KEY).unwrap()["self_hit"].is_null());
    let old = s.current.clone();
    let mut edit = request("repair_fillet");
    edit["max_displacement_mm"] = json!(1);
    let err = s.run(json!([edit])).unwrap_err();
    assert_eq!(err.code, "fillet_self_intersection", "{err:?}");
    assert!(Arc::ptr_eq(&old, &s.current));
}
#[test]
fn fillet_window_skin_and_morph_match_full_repair() {
    let mut full = super::super::tests::strip(num(5), 8, 2, ONE / num(20), true, true);
    let mut local = full.clone();
    let mut c = request("repair_fillet");
    c["max_displacement_mm"] = json!(1);
    let result = call(&mut local, c.clone());
    c["scope"] = json!("selection");
    c.as_object_mut().unwrap().remove("local_margin_mm");
    call(&mut full, c);
    let bytes = |s: &Session| {
        s.current
            .src()
            .unwrap()
            .encode(&s.current.changes)
            .unwrap()
            .0
    };
    assert_eq!(bytes(&local), bytes(&full));
    assert_eq!(result["changes"]["attributes"]["weight_rows_changed"], 0);
}

const SECOND: Key = Key {
    node: 0,
    primitive: 1,
};

fn obstacle(shift: Q) -> [V3; 3] {
    let n = (V3::X + V3::Y).normalize();
    let t = V3::Z.cross(n);
    let p = n * num(5) + V3::Z * (MID + shift);
    [
        p - n / num(100),
        p + (n + t) / num(100),
        p + (n - t) / num(100),
    ]
}

// Each support continues into its own panel. The shared damaged generator
// has two independent rows. Both bindings have large, different source
// offsets; use the higher primitive as primary to exercise key restoration.
fn split_panel(
    nx: usize,
    nz: usize,
    obstruction: Option<Q>,
    cross_node: bool,
) -> (Session, usize, Value) {
    let strip = super::super::tests::fixture(num(5), 8, 2, ONE / num(20));
    let g = geometry(&strip.current, KEY).unwrap();
    let mut builder = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    let base = (nx + 1) * (nz + 1) - 2;
    for side in 0..2 {
        let mut points = Vec::with_capacity(base + 12);
        let mut faces = Vec::with_capacity(nx * nz * 2 + 10);
        let index = |i: usize, k: usize| {
            if i == 0 && k < 2 {
                base + 6 * k + side * 5
            } else {
                i * (nz + 1) + k - 2
            }
        };
        for i in 0..=nx {
            for k in 0..=nz {
                if i != 0 || k > 1 {
                    let mut p = V3::new(num(5), -num(i + 5), num(5 * k));
                    if side == 1 {
                        p = V3::new(p.y, p.x, p.z);
                    }
                    points.push(p);
                }
                if i < nx && k < nz {
                    let (a, b, c, d) = (
                        index(i, k),
                        index(i + 1, k),
                        index(i, k + 1),
                        index(i + 1, k + 1),
                    );
                    if side == 0 {
                        faces.extend([[a, c, b], [b, c, d]]);
                    } else {
                        faces.extend([[a, b, c], [b, d, c]]);
                    }
                }
            }
        }
        for k in 0..2 {
            let first = k * 11 + side * 5;
            points.extend_from_slice(&g.points[first..first + 6]);
        }
        for x in 0..5 {
            let a = base + x;
            faces.extend([[a, a + 1, a + 6], [a + 1, a + 7, a + 6]]);
        }
        if cross_node && side == 1 {
            for p in &mut points {
                p.z -= num(1000);
            }
        }
        builder.add("support", &points, &faces).unwrap();
    }
    if let Some(shift) = obstruction {
        builder
            .add("obstacle", &obstacle(shift), &[[0, 1, 2]])
            .unwrap();
    }
    let src = builder.finish().unwrap();
    let mut doc = src.doc.clone();
    let primary = if cross_node {
        // Compact (1,1) to (1,0), with another (0,0) binding and a
        // disconnected unlisted copy one metre from the actual seam.
        doc["nodes"][1]["translation"] = json!([0, 0, 1]);
        let copy = doc["meshes"][0]["primitives"][0].clone();
        doc["meshes"][1]["primitives"]
            .as_array_mut()
            .unwrap()
            .insert(0, copy);
        Key {
            node: 1,
            primitive: 1,
        }
    } else {
        let other = doc["meshes"][1]["primitives"][0].take();
        doc["meshes"][0]["primitives"]
            .as_array_mut()
            .unwrap()
            .push(other);
        doc["nodes"][1] = json!({});
        doc["meshes"].as_array_mut().unwrap().remove(1);
        if obstruction.is_some() {
            doc["nodes"][2]["mesh"] = json!(1);
        }
        SECOND
    };
    let ids: BTreeSet<_> = (base..base + 12).collect();
    let parts = json!([{"key":KEY,"vertices":ids}]);
    let region = Region {
        key: primary,
        selected: ids.clone(),
        free: ids,
        thickness: vec![],
    };
    let s = Session {
        current: Arc::new(Revision {
            source: Some(Arc::new(src.with_doc(&doc).unwrap())),
            region: Some(region),
            ..Default::default()
        }),
        ..Default::default()
    };
    (s, base, parts)
}
fn joint_exercise(nx: usize, nz: usize) {
    let (mut s, base, parts) = split_panel(nx, nz, None, false);
    let mut query = request("detect_fillet");
    query["primitives"] = parts;
    let start = Instant::now();
    let hit = call(&mut s, query.clone());
    let cold = start.elapsed();
    let cache = s.fillet_window.clone().unwrap();
    let start = Instant::now();
    let again = call(&mut s, query.clone());
    let warm = start.elapsed();
    assert!(Arc::ptr_eq(&cache, s.fillet_window.as_ref().unwrap()));
    assert_eq!(hit, again);
    assert_eq!(hit["status"], "success", "{hit}");
    assert_eq!(hit["primitive_ranges"][0]["key"], json!(SECOND));
    assert_eq!(hit["primitive_ranges"][1]["key"], json!(KEY));
    let maps = &hit["window"]["primitives"];
    assert_eq!(maps[1]["first_source_vertex"], base + 12);
    assert_eq!(maps[1]["first_source_face"], 2 * nx * nz + 10);
    let mut edit = query;
    edit["op"] = json!("repair_fillet");
    edit["max_displacement_mm"] = json!(1);
    edit["fillet_id"] = hit["fillets"][0]["fillet_id"].clone();
    if nx <= 64 {
        let mut fixed = edit.clone();
        fixed["fixed_vertices"] = json!([base + 12 + base + 5]);
        assert_eq!(
            s.run(json!([fixed])).unwrap_err().code,
            "fillet_displacement_exceeded"
        );
        let mut locked = edit.clone();
        locked["primitives"][0]["vertices"]
            .as_array_mut()
            .unwrap()
            .remove(5);
        assert!(s.run(json!([locked])).is_err());
        assert!(s.current.changes.is_empty());
    }
    let mut rebuild = edit.clone();
    rebuild["op"] = json!("rebuild_fillet");
    rebuild["segments"] = json!(16);
    rebuild["budget"] = json!({"max_added_vertices":32,"max_removed_vertices":20,"max_added_faces":100,"max_removed_faces":40});
    let mut copy = s.clone();
    let start = Instant::now();
    let out = call(&mut copy, rebuild);
    let rebuilt = start.elapsed();
    assert_eq!(out["changes"]["added_vertices"], 16);
    for (i, key) in [SECOND, KEY].into_iter().enumerate() {
        let p = &copy.current.changes[&key].topology;
        assert_eq!(p.added.len(), 8);
        assert!(
            p.added
                .iter()
                .all(|v| v.source.iter().all(|&j| j >= base && j < base + 12))
        );
        let faces = p.faces.as_ref().unwrap();
        assert_eq!(faces[..2 * nx * nz], cache.parts[i].faces[..2 * nx * nz]);
        let report = &out["window"]["primitives"][i];
        assert_eq!(report["key"], json!(key));
        assert_eq!(report["new_vertices_start"], base + 12);
        assert_eq!(
            report["output_faces"].as_array().unwrap().len(),
            cache.parts[i].face_ids.len() + 8
        );
    }
    let region = copy.current.region.as_ref().unwrap();
    assert_eq!(region.key, SECOND);
    assert!(region.free.contains(&(base + 19)));
    drop(copy);
    let start = Instant::now();
    let result = call(&mut s, edit);
    let repair = start.elapsed();
    assert_eq!(result["changes"]["moved_vertices"], 2);
    assert_eq!(
        s.current.changes[&SECOND].positions[&base],
        s.current.changes[&KEY].positions[&(base + 5)]
    );
    assert_eq!(s.history.len(), 1);
    println!(
        "fillet_window_multi faces={} window_faces={} cold_us={} warm_us={} repair_us={} rebuild_us={}",
        4 * nx * nz + 20,
        cache.parts.iter().map(|p| p.face_ids.len()).sum::<usize>(),
        cold.as_micros(),
        warm.as_micros(),
        repair.as_micros(),
        rebuilt.as_micros()
    );
    call(&mut s, json!({"op":"undo"}));
    assert!(s.current.changes.is_empty());
}
#[test]
fn fillet_window_joint_combined_offsets_permissions_and_lift() {
    joint_exercise(12, 8);
}
#[test]
#[ignore = "explicit multi-primitive million-face measurement"]
fn fillet_window_multi_million() {
    joint_exercise(500, 500);
}
#[test]
fn fillet_window_joint_streams_and_named_selections_match_full_rebuild() {
    for longitudinal in [true, false] {
        let (mut full, parts) = joint::tests::strip(longitudinal);
        let rev = Arc::make_mut(&mut full.current);
        let selected = BTreeSet::<usize>::deserialize(&parts[0]["vertices"]).unwrap();
        rev.selections.insert(
            "second".into(),
            Region {
                key: SECOND,
                free: selected.clone(),
                selected,
                thickness: vec![],
            },
        );
        let mut local = full.clone();
        let mut cmd = json!({"op":"rebuild_fillet","primitives":parts,"segments":16,"max_displacement_mm":1,
            "allow_deforming_topology":true,"budget":{"max_added_vertices":32,"max_added_faces":100,"max_removed_faces":100}});
        call(&mut full, cmd.clone());
        cmd["scope"] = json!("local");
        cmd["local_margin_mm"] = json!(1);
        let mut limited = cmd.clone();
        limited["budget"]["max_added_vertices"] = json!(20);
        assert_eq!(
            local.run(json!([limited])).unwrap_err().code,
            "fillet_budget_exceeded"
        );
        assert!(local.current.changes.is_empty());
        call(&mut local, cmd);
        let bytes = |s: &Session| {
            s.current
                .src()
                .unwrap()
                .encode(&s.current.changes)
                .unwrap()
                .0
        };
        assert_eq!(bytes(&local), bytes(&full));
        assert_eq!(
            local.current.selections["second"].free,
            full.current.selections["second"].free
        );
    }
}
#[test]
fn fillet_window_cross_node_matches_full_projection_and_rebuild() {
    let (panel, base, panel_parts) = split_panel(12, 8, None, true);
    for (source, parts) in [
        (panel, panel_parts),
        joint::tests::cross_strip(true),
        joint::tests::cross_strip(false),
    ] {
        let primary = source.current.region.as_ref().unwrap().key;
        for op in ["repair_fillet", "rebuild_fillet"] {
            let mut full = source.clone();
            let mut local = source.clone();
            let mut cmd = json!({"op":op,"primitives":parts,"max_displacement_mm":1});
            if op == "rebuild_fillet" {
                cmd["segments"] = json!(16);
                cmd["allow_deforming_topology"] = json!(true);
                cmd["budget"] =
                    json!({"max_added_vertices":32,"max_added_faces":100,"max_removed_faces":100});
            }
            call(&mut full, cmd.clone());
            let mut query = request("detect_fillet");
            query["primitives"] = parts.clone();
            let detected = call(&mut local, query);
            assert_eq!(detected["primitive_ranges"][0]["key"], json!(primary));
            assert_eq!(detected["primitive_ranges"][1]["key"], parts[0]["key"]);
            cmd["fillet_id"] = detected["fillets"][0]["fillet_id"].clone();
            cmd["scope"] = json!("local");
            cmd["local_margin_mm"] = json!(1);
            cmd["preview_only"] = json!(true);
            let preview = call(&mut local, cmd.clone());
            assert_eq!(preview["committed"], false);
            assert!(Arc::ptr_eq(&source.current, &local.current));
            assert!(local.history.is_empty());
            cmd["preview_only"] = json!(false);
            let result = call(&mut local, cmd);
            assert_eq!(result["changes"], preview["changes"]);
            assert_eq!(result["committed"], true);
            assert_eq!(local.current.changes.len(), 2);
            let bytes = |s: &Session| {
                s.current
                    .src()
                    .unwrap()
                    .encode(&s.current.changes)
                    .unwrap()
                    .0
            };
            assert_eq!(bytes(&local), bytes(&full));
            assert_eq!(
                local.current.region.as_ref().unwrap().free,
                full.current.region.as_ref().unwrap().free
            );
            if primary.node == 1 {
                let maps = &result["window"]["primitives"];
                assert_eq!(maps[1]["first_source_vertex"], base + 12);
                assert!(maps[0]["source_vertices"].as_array().unwrap().len() < base);
                assert_eq!(
                    result["after"]["primitive_ranges"][0]["key"],
                    json!(primary)
                );
            }
            call(&mut local, json!({"op":"undo"}));
            assert!(local.current.changes.is_empty());
        }
    }
}

#[test]
fn fillet_window_cross_node_named_thickness_vetoes_preview_and_commit() {
    let (mut s, base, parts) = split_panel(8, 6, None, true);
    let pair = [base + 5, base + 11];
    let g = geometry(&s.current, KEY).unwrap();
    let distance = g.points[pair[0]].distance(g.points[pair[1]]);
    let selected: BTreeSet<_> = pair.into_iter().collect();
    Arc::make_mut(&mut s.current).selections.insert(
        "seam".into(),
        Region {
            key: KEY,
            free: selected.clone(),
            selected,
            thickness: vec![Thickness {
                pair,
                range_mm: [distance, distance],
            }],
        },
    );
    let old = s.current.clone();
    for preview in [true, false] {
        let cmd = json!({"op":"repair_fillet","scope":"local","local_margin_mm":1,
            "primitives":parts,"max_displacement_mm":1,"preview_only":preview});
        let err = s.run(json!([cmd])).unwrap_err();
        assert!(err.message.contains("thickness"), "{err:?}");
        assert!(Arc::ptr_eq(&old, &s.current));
        assert!(s.history.is_empty());
    }
}

#[test]
fn fillet_window_global_collision_and_clearance_are_atomic() {
    for (joint, cross_node) in [(false, false), (true, false), (true, true)] {
        for shift in [ZERO, num(10)] {
            let mut cmd = request("repair_fillet");
            cmd["max_displacement_mm"] = json!(1);
            let mut s = if joint {
                let (s, _, parts) = split_panel(5, 5, Some(shift), cross_node);
                cmd["primitives"] = parts;
                s
            } else {
                let mut s = super::super::tests::fixture(num(5), 8, 2, ONE / num(20));
                let mut builder =
                    blockout::Builder::new(Some(s.current.src().unwrap()), Encoding::Mgb).unwrap();
                builder
                    .add("obstacle", &obstacle(shift), &[[0, 1, 2]])
                    .unwrap();
                Arc::make_mut(&mut s.current).source = Some(Arc::new(builder.finish().unwrap()));
                s
            };
            let old = s.current.clone();
            if shift != ZERO {
                cmd["min_clearance_mm"] = json!(20);
            }
            for preview in [true, false] {
                cmd["preview_only"] = json!(preview);
                let err = s.run(json!([cmd])).unwrap_err();
                assert_eq!(
                    err.code,
                    if shift == ZERO {
                        "fillet_self_intersection"
                    } else {
                        "fillet_radius_too_large"
                    },
                    "{err:?}"
                );
                assert!(Arc::ptr_eq(&s.current, &old));
                assert!(s.history.is_empty());
            }
            if shift != ZERO {
                cmd["min_clearance_mm"] = json!(1);
                cmd["preview_only"] = json!(true);
                let preview = call(&mut s, cmd.clone());
                assert!(Arc::ptr_eq(&s.current, &old));
                assert!(scalar(&preview["assembly"]["clearance_mm"]).unwrap() >= ONE);
                cmd["preview_only"] = json!(false);
                let result = call(&mut s, cmd);
                assert_eq!(result["assembly"], preview["assembly"]);
                assert_eq!(result["committed"], true);
                assert_eq!(s.current.changes.len(), if joint { 2 } else { 1 });
            }
        }
    }
}
