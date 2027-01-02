use super::*;

fn selection(key: Key, count: usize) -> Value {
    json!({"op":"region","key":key,"vertices":(0..count).collect::<Vec<_>>(),"lock_boundary":false})
}

fn encoded(session: &Session) -> Vec<u8> {
    session
        .current
        .src()
        .unwrap()
        .encode(&session.current.changes)
        .unwrap()
        .0
}

#[test]
fn fillet_cross_node_quantization_does_not_bridge_physical_gap() {
    let (base, parts) = cross_strip(true);
    for (ulps, connected) in [(1, true), (2, false)] {
        let mut s = base.clone();
        let src = s.current.src().unwrap();
        let mut local = src.geometry(MIRRORED, &Changes::new()).unwrap();
        let change = Arc::make_mut(&mut s.current)
            .changes
            .entry(MIRRORED)
            .or_default();
        let delta = Q::ULP * num(1000 * ulps);
        for id in [0, 6, 12] {
            local.points[id].x += delta;
            change.positions.insert(id, local.points[id]);
        }
        let a = Assembly::read(&s.current, [PRIMARY, MIRRORED].into_iter()).unwrap();
        let seam = a.ranges[1].first_vertex;
        assert_eq!(a.g.points[5] == a.g.points[seam], connected);
        assert_eq!(a.seam_gap, if connected { delta } else { ZERO });
        if connected {
            let result = one(&mut s, json!({"op":"detect_fillet","primitives":parts}));
            assert_eq!(result["status"], "success");
        }
    }
}

#[test]
fn fillet_cross_node_strip_mirrored_projection_and_instance_isolation() {
    let (mut s, parts) = cross_strip(true);
    let prior = s.current.clone();
    let read = one(
        &mut s,
        json!({"op":"analyze_fillet","primitives":parts,"include_concave":false}),
    );
    let mut cmd = json!({"op":"repair_fillet","fillet_id":read["fillets"][0]["fillet_id"],"primitives":parts,"max_displacement_mm":1});
    let mut locked = cmd.clone();
    locked["primitives"][0]["vertices"]
        .as_array_mut()
        .unwrap()
        .remove(6);
    assert!(s.run(json!([locked])).is_err());
    assert!(Arc::ptr_eq(&prior, &s.current));
    cmd["preview_only"] = json!(true);
    let preview = one(&mut s, cmd.clone());
    assert!(Arc::ptr_eq(&prior, &s.current));
    cmd["preview_only"] = json!(false);
    let done = one(&mut s, cmd);
    assert_eq!(preview["changes"], done["changes"]);
    assert_eq!(done["changes"]["moved_vertices"], 2);
    assert_eq!(
        scalar(&done["after"]["audit"]["max_seam_gap_mm"]).unwrap(),
        ZERO
    );
    let a = geometry(&s.current, PRIMARY).unwrap();
    let b = geometry(&s.current, MIRRORED).unwrap();
    for i in 0..3 {
        let p = a.points[6 * i + 5];
        assert_eq!(p, b.points[6 * i]);
        assert!((p.x.hypot(p.y) - num(5)).abs() < ONE / num(1_000_000));
    }
    assert!(scalar(&done["after"]["shading"]["max_normal_error_deg"]).unwrap() < ONE / num(1000));
    let original = prior.src().unwrap();
    let loaded = glb::Source::decode(encoded(&s)).unwrap();
    assert_ne!(
        loaded.binding(MIRRORED).unwrap().0,
        loaded.binding(INSTANCE).unwrap().0
    );
    assert_eq!(
        loaded.binding(INSTANCE).unwrap(),
        original.binding(INSTANCE).unwrap()
    );
    assert_eq!(
        loaded.geometry(INSTANCE, &Changes::new()).unwrap().points,
        original.geometry(INSTANCE, &Changes::new()).unwrap().points
    );
    one(&mut s, json!({"op":"undo"}));
    assert!(Arc::ptr_eq(&prior, &s.current));
    one(&mut s, json!({"op":"redo"}));
    assert_eq!(geometry(&s.current, MIRRORED).unwrap().points, b.points);
}

#[test]
fn fillet_cross_node_rebuild_mirrored_primary_named_selections_and_replay() {
    let (fixture, _) = cross_strip(false);
    let dir = std::env::temp_dir().join(format!(
        "mandrel-fillet-cross-replay-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mgb");
    let replay = dir.join("session.json");
    std::fs::write(&source, &fixture.current.src().unwrap().bytes).unwrap();
    let mut s = Session::default();
    s.run(json!([{"op":"open","path":source},{"op":"modify_region","spec":{"key":PRIMARY,"mode":"part","name":"rim"}},selection(MIRRORED,22)])).unwrap();
    let parts = json!([{"key":PRIMARY,"vertices":(0..22).collect::<Vec<_>>()}]);
    let read = one(
        &mut s,
        json!({"op":"detect_fillet","primitives":parts,"include_concave":false}),
    );
    assert_eq!(read["fillets"][0]["convexity"], "convex");
    let cmd = json!({"op":"rebuild_fillet","primitives":parts,"fillet_id":read["fillets"][0]["fillet_id"],"segments":16,"chord_tolerance_mm":ONE / num(100),"max_displacement_mm":1,"allow_deforming_topology":true,"budget":{"max_added_vertices":32,"max_added_faces":100,"max_removed_faces":100}});
    let prior = s.current.clone();
    assert!(s.run(json!([cmd, cmd])).is_err());
    assert!(Arc::ptr_eq(&s.current, &prior));
    let done = s
        .run(json!([cmd,{"op":"asset_fidelity","strict":true},{"op":"session_save","path":replay}]))
        .unwrap();
    assert_eq!(done["results"][0]["changes"]["added_vertices"], 32);
    let named = &s.current.selections["rim"];
    assert_eq!(named.key, PRIMARY);
    assert_eq!(named.free, (0..38).collect());
    let a = geometry(&s.current, PRIMARY).unwrap();
    let b = geometry(&s.current, MIRRORED).unwrap();
    assert_eq!(a.points.iter().filter(|v| b.points.contains(v)).count(), 19);
    let packed = glb::Source::decode(encoded(&s)).unwrap();
    for key in [PRIMARY, MIRRORED] {
        let src = s.current.src().unwrap();
        let old = src.attributes(key, 22).unwrap();
        let rows = packed.attributes(key, 38).unwrap();
        for path in [
            "/attributes/TEXCOORD_0",
            "/attributes/JOINTS_0",
            "/attributes/WEIGHTS_0",
            "/targets/0/POSITION",
        ] {
            for i in 0..22 {
                assert_eq!(rows[path].row(i), old[path].row(i));
            }
        }
        for i in 22..38 {
            let uv = &rows["/attributes/TEXCOORD_0"];
            let u = uv.values(uv.row(i)).unwrap()[0] - if key == MIRRORED { TWO } else { ZERO };
            assert!((ZERO..ONE).contains(&u));
        }
    }
    assert_eq!(
        packed.binding(INSTANCE).unwrap(),
        fixture.current.src().unwrap().binding(INSTANCE).unwrap()
    );
    let mut loaded = Session::default();
    one(&mut loaded, json!({"op":"session_load","path":replay}));
    assert_eq!(encoded(&loaded), encoded(&s));
    assert_eq!(loaded.current.selections["rim"].free, named.free);
    std::fs::remove_dir_all(dir).unwrap();
}

// Independent R5 check on raw, round-tripped world vertices, not the solver's
// fitted center, welded geometry or an average of vertex errors. Minimize |p|
// over the triangle using its Gram matrix and all three bounded edges.
fn sphere_error([a, b, c]: [V3; 3]) -> Q {
    let (u, v) = (b - a, c - a);
    let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
    let det = uu * vv - uv * uv;
    assert!(det > ZERO);
    let s = (uv * v.dot(a) - vv * u.dot(a)) / det;
    let t = (uv * u.dot(a) - uu * v.dot(a)) / det;
    let mut nearest = if s >= ZERO && t >= ZERO && s + t <= ONE {
        (a + u * s + v * t).length()
    } else {
        Q::MAX
    };
    for (x, y) in [(a, b), (b, c), (c, a)] {
        let d = y - x;
        nearest = nearest.min((x + d * (-x.dot(d) / d.dot(d)).clamp(ZERO, ONE)).length());
    }
    let farthest = a.length().max(b.length()).max(c.length());
    (num(5) - nearest).max(farthest - num(5))
}
fn stored_corner(s: &Session) -> Value {
    let mut worst = ZERO;
    let mut checked = 0;
    let mut directed = BTreeSet::new();
    let mut rim = BTreeSet::new();
    for node in 0..3 {
        let key = Key { node, primitive: 0 };
        let g = geometry(&s.current, key).unwrap();
        let world = s.current.src().unwrap().world(node).unwrap();
        let sign = world.basis.determinant().signum();
        let normals = normals::world_normals(&s.current, key).unwrap().unwrap();
        let mut count = 0;
        for &f in &g.faces {
            let tri = f.map(|v| g.points[v]);
            // The retained outer station and planar support slots are
            // outside the disk. Each adjacent split child retains its tip.
            if f.iter().any(|&i| i < 9 || i == 18) {
                for (i, j) in edges(f) {
                    let (a, b) = (g.points[i], g.points[j]);
                    rim.insert(if sign > ZERO { (a, b) } else { (b, a) });
                }
                continue;
            }
            let n = normal(&g.points, f) * sign;
            for i in f {
                assert!(n.dot(normals[i]) > ZERO && n.dot(g.points[i]) > ZERO);
            }
            for (i, j) in edges(f) {
                let (a, b) = (g.points[i], g.points[j]);
                assert!(directed.insert(if sign > ZERO { (a, b) } else { (b, a) }));
            }
            count += 1;
            worst = worst.max(sphere_error(tri));
        }
        assert!(count > 0);
        checked += count;
    }
    for &(a, b) in &directed {
        // Every side is paired in the stored MGB, including the full
        // refined rim against its adjacent incident cylinder.
        assert!(directed.contains(&(b, a)) || rim.contains(&(b, a)));
    }
    assert!(worst <= ONE / num(100), "stored R5 error {worst}");
    json!({"center_mm":[0,0,0],"radius_mm":5,"triangles":checked,"max_error_mm":worst})
}

#[test]
fn fillet_cross_node_corner_adaptive_roundtrip_and_budget() {
    let (mut s, cmd) = cross_corner();
    let prior = s.current.clone();
    let mut low = cmd.clone();
    low["budget"]["max_added_faces"] = json!(1);
    assert_eq!(
        s.run(json!([low])).unwrap_err().code,
        "fillet_budget_exceeded"
    );
    assert!(Arc::ptr_eq(&prior, &s.current));
    let read = one(
        &mut s,
        json!({"op":"detect_fillet","scope":"local","primitives":cmd["primitives"]}),
    );
    assert_eq!(read["fillets"].as_array().unwrap().len(), 3);
    let done = one(&mut s, cmd);
    assert_eq!(done["committed"], true);
    assert_eq!(done["changes"]["removed_vertices"], 0);
    assert_eq!(done["after"]["audit"]["self_intersections"], 0);
    assert!(scalar(&done["after"]["corner"]["chord_error_mm"]).unwrap() <= ONE / num(100));
    one(&mut s, json!({"op":"asset_fidelity","strict":true}));
    let mut loaded = Session::default();
    Arc::make_mut(&mut loaded.current).source =
        Some(Arc::new(glb::Source::decode(encoded(&s)).unwrap()));
    assert_eq!(stored_corner(&loaded), stored_corner(&s));
}

#[cfg(feature = "hardware-tests")]
#[test]
fn fillet_cross_node_corner_hardware() {
    let _scope = crate::studio::DeviceScope;
    let root = std::env::var_os("MANDREL_FILLET_CROSS").map(PathBuf::from);
    let dir = root.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("mandrel-fillet-cross-{}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).unwrap();
    let (fixture, mut cmd) = cross_corner();
    let source = dir.join("source.mgb");
    let saved = dir.join("repaired.mgb");
    output(&source, &fixture.current.src().unwrap().bytes).unwrap();
    let mut s = Session::default();
    let region = selection(PRIMARY, 19);
    s.run(json!([{"op":"open","path":source},region])).unwrap();
    cmd["visualization"] = json!({"directory":dir,"adapter":"hardware","size":384});
    let mut report = one(&mut s, cmd.clone());
    assert_eq!(report["committed"], true);
    let visual = &report["visualization"];
    assert_eq!(visual["adapter"]["actual"], "hardware");
    assert_eq!(visual["macro_target"], "joint_corner");
    assert_eq!(visual["macro_primitives"].as_array().unwrap().len(), 3);
    assert_ne!(
        visual["before"]["images"]["macro"]["readback_fingerprint"],
        visual["after"]["images"]["macro"]["readback_fingerprint"]
    );
    report["command"] = cmd;
    report["selection"] = region;
    report["fidelity"] = one(&mut s, json!({"op":"asset_fidelity","strict":true}));
    let save = one(&mut s, json!({"op":"save","path":saved,"strict":true}));
    assert_eq!(save["lossless_save"], true);
    let mut loaded = Session::default();
    one(&mut loaded, json!({"op":"open","path":saved}));
    let reloaded = stored_corner(&loaded);
    assert_eq!(reloaded, stored_corner(&s));
    report["reload"] = reloaded;
    report["reload"]["file"] = json!("repaired.mgb");
    report["reload"]["lossless_save"] = save["lossless_save"].clone();
    if root.is_some() {
        output(
            &dir.join("report.json"),
            &serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    } else {
        std::fs::remove_dir_all(dir).unwrap();
    }
}
