use super::*;
use crate::storage::Encoding;

fn fixture(points: &[V3], faces: &[Tri], attributes: bool) -> (Session, Key, Geometry) {
    let mut builder = blockout::Builder::new(None, Encoding::Mgb).unwrap();
    let key = builder.add("strip", points, faces).unwrap();
    let mut src = builder.finish().unwrap();
    if attributes {
        // The (y,z) projection is a regular UV chart on this quarter cylinder.
        // Interleave it with POSITION; use a uniform scale morph delta.
        let mut doc = src.doc.clone();
        doc["bufferViews"][0]["byteStride"] = json!(96);
        doc["accessors"]
            .as_array_mut()
            .unwrap()
            .push(json!({"bufferView":0,"byteOffset":32,
            "componentType":Encoding::Mgb.kind(),"type":"VEC2","count":points.len()}));
        let primitive = &mut doc["meshes"][0]["primitives"][0];
        primitive["attributes"]["TEXCOORD_0"] = json!(2);
        primitive["targets"] = json!([{"POSITION":0}]);
        primitive["attributes"]["JOINTS_0"] = json!(3);
        primitive["attributes"]["WEIGHTS_0"] = json!(4);
        doc["nodes"][0]["skin"] = json!(0);
        doc["nodes"]
            .as_array_mut()
            .unwrap()
            .extend([json!({}), json!({})]);
        doc["scenes"][0]["nodes"] = json!([0, 1, 2]);
        doc["skins"] = json!([{"joints":[1,2]}]);
        let codec = Encoding::Mgb;
        let mut bin = src.payload().to_vec();
        for weights in [false, true] {
            let offset = bin.len();
            for i in 0..points.len() {
                bin.extend([if weights { 255 } else { (i % 2) as u8 }, 0, 0, 0]);
            }
            let views = doc["bufferViews"].as_array_mut().unwrap();
            let view = views.len();
            views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset}));
            doc["accessors"]
                .as_array_mut()
                .unwrap()
                .push(json!({"bufferView":view,
                "componentType":5121,"normalized":weights,"type":"VEC4","count":points.len()}));
        }
        doc["buffers"][0]["byteLength"] = json!(bin.len());
        let mut header = codec.header(doc).unwrap();
        header.resize(header.len().next_multiple_of(4), b' ');
        let mut bytes = codec.magic().to_vec();
        for value in [
            codec.version(),
            (28 + header.len() + bin.len()) as u32,
            header.len() as u32,
            0x4e4f534a,
        ] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(header);
        bytes.extend((bin.len() as u32).to_le_bytes());
        bytes.extend(b"BIN\0");
        bytes.extend(bin);
        src = glb::Source::decode(bytes).unwrap();
    }
    let mut session = Session::default();
    let r = Arc::make_mut(&mut session.current);
    r.source = Some(Arc::new(src));
    let region = Region {
        key,
        selected: (0..points.len()).collect(),
        free: (0..points.len()).collect(),
        thickness: vec![],
    };
    r.selections.insert("original".into(), region.clone());
    r.region = Some(region);
    let g = geometry(r, key).unwrap();
    (session, key, g)
}
fn strip(count: usize) -> (Vec<V3>, Band) {
    let mut points = Vec::new();
    let sections = (0..2)
        .map(|k| {
            let center = V3::Z * num(4 * k);
            points.extend(
                [
                    V3::X * num(5),
                    V3::new(num(3), num(4), ZERO),
                    V3::Y * num(5),
                ]
                .map(|p| p + center),
            );
            Section {
                ids: (3 * k..3 * k + 3).collect(),
                center,
                radius: num(5),
                axis: V3::Z,
                normals: [V3::X, V3::Y],
            }
        })
        .collect();
    (
        points,
        Band {
            sections,
            faces: (0..count).collect(),
            supports: Default::default(),
            kind: "plane_plane".into(),
            confidence: ONE,
            ambiguity: vec![],
        },
    )
}
fn target(g: &Geometry) -> Vec<Vec<V3>> {
    [0, 3]
        .map(|i| {
            let [a, b, c] = [i, i + 1, i + 2].map(|j| g.points[j]);
            let center = V3::Z * a.z;
            let middle = |u: V3, v: V3| center + (u + v - center * TWO).normalize() * num(5);
            vec![a, middle(a, b), b, middle(b, c), c]
        })
        .into()
}

#[test]
fn fillet_rebuild_heals_missing_duplicate_and_fragment_with_streams() {
    let (mut points, band) = strip(5);
    points.push(V3::splat(ONE));
    let faces = [[0, 1, 4], [0, 1, 4], [1, 2, 5], [1, 5, 4], [3, 4, 6]];
    let (mut session, key, g) = fixture(&points, &faces, true);
    let result = rebuild(&mut session, key, &g, &band, &target(&g)).unwrap();
    let r = &session.current;
    let out = geometry(r, key).unwrap();
    assert_eq!(out.removed, BTreeSet::from([6]));
    assert_eq!(out.faces.len(), 8);
    assert_eq!(result.faces, (0..8).collect());
    assert_eq!(
        r.selections["original"].selected,
        (0..11).filter(|&i| i != 6).collect()
    );
    for row in &result.sections {
        assert_eq!(row.ids.len(), 5);
        for &i in &row.ids {
            assert!((out.points[i].distance(row.center) - num(5)).abs() < ONE / num(1_000_000));
        }
    }
    for &f in &out.faces {
        let p = out.points[f[0]];
        assert!(normal(&out.points, f).dot(V3::new(p.x, p.y, ZERO)) > ZERO);
    }
    let src = r.src().unwrap();
    let packed = glb::Source::decode(src.encode(&r.changes).unwrap().0).unwrap();
    let streams = packed.attributes(key, 10).unwrap();
    let v = result.sections[0].ids[1];
    let uv = &streams["/attributes/TEXCOORD_0"];
    let morph = &streams["/targets/0/POSITION"];
    let delta = morph.values(morph.row(v)).unwrap();
    assert_eq!(uv.values(uv.row(v)).unwrap(), delta[1..]);
    assert!((delta[1] * num(1000) - TWO).abs() < ONE / num(1_000_000));
    let joints = streams["/attributes/JOINTS_0"].row(v);
    let weights = streams["/attributes/WEIGHTS_0"].row(v);
    assert_eq!(
        BTreeSet::from([joints[0], joints[1]]),
        BTreeSet::from([0, 1])
    );
    assert_eq!(
        BTreeSet::from([weights[0], weights[1]]),
        BTreeSet::from([127, 128])
    );
    assert_eq!(&weights[2..], &[0, 0]);
}

#[test]
fn fillet_rebuild_stitches_split_cap_without_merging_its_slots() {
    let (mut points, band) = strip(4);
    points.extend_from_within(..3);
    points.push(V3::ZERO);
    let faces = [
        [0, 1, 4],
        [0, 4, 3],
        [1, 2, 5],
        [1, 5, 4],
        [7, 6, 9],
        [8, 7, 9],
    ];
    let (mut session, key, g) = fixture(&points, &faces, false);
    let result = rebuild(&mut session, key, &g, &band, &target(&g)).unwrap();
    let next = geometry(&session.current, key).unwrap();
    let mut cap_edges = BTreeSet::new();
    for (i, &f) in next.faces.iter().enumerate() {
        if !result.faces.contains(&i) {
            assert!(normal(&next.points, f).z < ZERO);
            assert!(f.iter().all(|v| !result.sections[0].ids.contains(v)));
            for (a, b) in edges(f) {
                cap_edges.insert((next.points[a], next.points[b]));
            }
        }
    }
    for e in result.sections[0].ids.windows(2) {
        assert!(cap_edges.contains(&(next.points[e[1]], next.points[e[0]])));
    }
}

#[test]
fn fillet_rebuild_ring_preserves_split_closing_station() {
    let mut points = Vec::new();
    let mut sections = Vec::new();
    let mut faces = Vec::new();
    let mut rows = Vec::new();
    for (k, radial) in [V3::X, V3::Y, -V3::X, -V3::Y].into_iter().enumerate() {
        let center = radial * num(10);
        let row = [(5, 0), (4, 3), (3, 4), (0, 5)]
            .map(|(x, y)| center + radial * num(x) + V3::Z * num(y));
        points.extend([row[0], row[2], row[3]]);
        rows.push(row.to_vec());
        sections.push(Section {
            ids: (3 * k..3 * k + 3).collect(),
            center,
            radius: num(5),
            axis: radial.cross(V3::Z),
            normals: [radial, V3::Z],
        });
        for i in 3 * k..3 * k + 2 {
            faces.extend([[i, i + 1, i + 4], [i, i + 4, i + 3]]);
        }
    }
    points.extend_from_within(..3);
    let band = Band {
        sections,
        faces: (0..faces.len()).collect(),
        supports: Default::default(),
        kind: "ring".into(),
        confidence: ONE,
        ambiguity: vec![],
    };
    let (mut session, key, g) = fixture(&points, &faces, false);
    let result = rebuild(&mut session, key, &g, &band, &rows).unwrap();
    let out = geometry(&session.current, key).unwrap();
    assert_eq!(result.faces.len(), 24);
    let seam = result.sections[0].ids[1];
    let copies: Vec<_> = out
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, &p)| (p == out.points[seam]).then_some(i))
        .collect();
    assert_eq!(copies.len(), 2);
    for v in copies {
        let faces: Vec<_> = out.faces.iter().filter(|f| f.contains(&v)).collect();
        assert!(!faces.is_empty());
        assert!(faces.iter().all(|f| f.contains(&seam) == (v == seam)));
    }
}

#[test]
fn fillet_rebuild_sharp_trims_both_supports_after_subdivision() {
    let (mut points, mut band) = strip(4);
    points.extend([V3::new(num(5), -ONE, ZERO), V3::new(-ONE, num(5), ZERO)]);
    let faces = [
        [0, 1, 4],
        [0, 4, 3],
        [1, 2, 5],
        [1, 5, 4],
        [0, 3, 6],
        [5, 2, 7],
    ];
    band.supports = [BTreeSet::from([4]), BTreeSet::from([5])];
    let (mut session, key, g) = fixture(&points, &faces, false);
    let mut dense = rebuild(&mut session, key, &g, &band, &target(&g)).unwrap();
    let mid = geometry(&session.current, key).unwrap();
    dense.kind = "sharp".into();
    let rows = [0, 3].map(|i| {
        vec![
            mid.points[i],
            mid.points[i] + V3::Y * num(5),
            mid.points[i + 2],
        ]
    });
    let result = rebuild(&mut session, key, &mid, &dense, &rows).unwrap();
    let out = geometry(&session.current, key).unwrap();
    assert_eq!(out.faces.len(), 6);
    assert_eq!(out.removed.len(), 4);
    for side in 0..2 {
        let id = *result.supports[side].first().unwrap();
        assert_eq!(out.faces[id], faces[4 + side]);
        assert!(result.faces.iter().all(|&i| {
            let tri = out.faces[i].map(|v| out.points[v]);
            tri.iter().all(|p| p.x == tri[0].x) || tri.iter().all(|p| p.y == tri[0].y)
        }));
    }
}

#[test]
fn fillet_rebuild_rejects_locked_source_and_chart_loss() {
    let (points, band) = strip(4);
    let faces = [[0, 1, 4], [0, 4, 3], [1, 2, 5], [1, 5, 4]];
    let (mut session, key, g) = fixture(&points, &faces, false);
    Arc::make_mut(&mut session.current)
        .region
        .as_mut()
        .unwrap()
        .free
        .remove(&4);
    let before = session.current.clone();
    let err = rebuild(&mut session, key, &g, &band, &target(&g))
        .err()
        .unwrap();
    assert_eq!(err.code, "fillet_topology_invalid");
    assert!(Arc::ptr_eq(&before, &session.current));
    let err = Grid::default()
        .row(&g, &[[0, 1], [4, 2]], &[g.points[0], g.points[2]])
        .unwrap_err();
    assert_eq!(err.code, "fillet_attribute_conflict");
}

// Two planar remnants of an R5 blend, with independent trim offsets.
// The first rim has an extra boolean split at z=2.
fn remnants() -> (Vec<V3>, Vec<Tri>) {
    let points = vec![
        V3::new(num(5), -num(6), ZERO),
        V3::new(num(5), -ONE, ZERO),
        V3::new(num(5), -num(6), num(4)),
        V3::new(num(5), -ONE, num(4)),
        V3::new(-TWO, num(5), ZERO),
        V3::new(-num(6), num(5), ZERO),
        V3::new(-TWO, num(5), num(4)),
        V3::new(-num(6), num(5), num(4)),
        V3::new(num(5), -TWO, TWO),
    ];
    (
        points,
        vec![[0, 1, 8], [0, 8, 2], [2, 8, 3], [4, 5, 6], [5, 7, 6]],
    )
}

fn recover_command() -> Value {
    json!({"op":"rebuild_fillet","recovery":{"support_faces":[0,3]},
        "budget":{"max_added_vertices":64,"max_added_faces":80,"max_removed_vertices":16,
            "max_removed_faces":16,"max_displacement_mm":3}})
}

#[test]
fn fillet_recovery_missing_bridge_trims_split_rims_and_undoes() {
    let (points, faces) = remnants();
    let (mut session, key, g) = fixture(&points, &faces, false);
    let mut command = recover_command();
    // The two setbacks disagree, so there is no radius to infer.
    assert!(session.run(json!([command])).is_err());
    assert_eq!(geometry(&session.current, key).unwrap().faces, g.faces);
    command["radius_mm"] = json!(5);
    let report = session.run(json!([command])).unwrap();
    assert_eq!(report["results"][0]["committed"], true);
    let out = geometry(&session.current, key).unwrap();
    let tol = ONE / num(1_000_000);
    for v in [1, 8, 3] {
        assert!(out.points[v].distance(V3::new(num(5), ZERO, g.points[v].z)) < tol);
    }
    for v in [4, 6] {
        assert!(out.points[v].distance(V3::new(ZERO, num(5), g.points[v].z)) < tol);
    }
    for (a, b) in [(1, 8), (8, 3), (6, 4)] {
        assert_eq!(
            out.faces
                .iter()
                .filter(|&&f| edges(f).contains(&(b, a)))
                .count(),
            1
        );
    }
    assert_eq!(
        out.faces.len(),
        faces.len() + (out.points.len() - points.len()) + 3
    );
    for p in &out.points[points.len()..] {
        assert!((p.x.hypot(p.y) - num(5)).abs() < tol);
    }
    session.run(json!([{"op":"undo"}])).unwrap();
    let prior = geometry(&session.current, key).unwrap();
    assert_eq!(prior.faces, g.faces);
    assert_eq!(prior.points, g.points);
}

#[cfg(feature = "hardware-tests")]
#[test]
fn fillet_recovery_hardware() {
    let _scope = crate::studio::DeviceScope;
    let (points, faces) = remnants();
    let (mut session, _, _) = fixture(&points, &faces, false);
    let root = std::env::var_os("MANDREL_FILLET_SPECIAL").map(PathBuf::from);
    let dir = root
        .clone()
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("mandrel-recovery-{}", std::process::id()))
        })
        .join("bridge");
    std::fs::create_dir_all(&dir).unwrap();
    if root.is_some() {
        output(
            &dir.join("source.mgb"),
            &session.current.src().unwrap().bytes,
        )
        .unwrap();
    }
    let mut command = recover_command();
    command["radius_mm"] = json!(5);
    command["visualization"] = json!({"adapter":"hardware","size":384,"directory":dir});
    let report = session.run(json!([command])).unwrap()["results"][0].take();
    let v = &report["visualization"];
    assert_eq!(v["adapter"]["actual"], "hardware");
    assert_eq!(
        v["before"]["images"]["radius_error"]["status"],
        "absent_source_profile"
    );
    assert!(
        v["after"]["images"]["radius_error"]["coverage"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert_ne!(
        v["before"]["images"]["wireframe"]["readback_fingerprint"],
        v["after"]["images"]["wireframe"]["readback_fingerprint"]
    );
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

#[test]
fn fillet_recovery_irregular_fragments_constrain_both_lost_trims() {
    let (mut points, mut faces) = remnants();
    // No station pair has equal setbacks. Two off-station samples on the
    // same rolling-ball surface determine the missing radius independently.
    points.extend([
        V3::new(num(4), num(3), ONE),
        V3::new(num(3), num(4), num(3)),
    ]);
    faces.extend([[1, 9, 8], [8, 10, 3], [8, 9, 10], [9, 4, 10], [10, 4, 6]]);
    let (mut session, key, _) = fixture(&points, &faces, false);
    let detected = session
        .run(json!([{"op":"detect_fillet","recovery":{}}]))
        .unwrap();
    let band = &detected["results"][0]["fillets"][0];
    assert_eq!(band["fillet_type"], "recovered_plane_plane");
    assert!((scalar(&band["estimated_radius_mm"]).unwrap() - num(5)).abs() < ONE / num(1_000_000));
    let mut command = recover_command();
    command["recovery"] = json!({"fragment_faces":[5,6,7,8,9],"support_faces":[0,3]});
    let report = session.run(json!([command])).unwrap();
    assert_eq!(report["results"][0]["committed"], true);
    let out = geometry(&session.current, key).unwrap();
    assert_eq!(out.removed, BTreeSet::from([9, 10]));
    assert!(
        out.faces
            .iter()
            .all(|f| !f.contains(&9) && !f.contains(&10))
    );
    for p in &out.points[points.len()..] {
        assert!((p.x.hypot(p.y) - num(5)).abs() < ONE / num(1_000_000));
    }
}

#[test]
fn fillet_recovery_refuses_partial_fragment_excision() {
    let (mut points, mut faces) = remnants();
    points.push(V3::new(num(4), num(3), ONE));
    faces.extend([[1, 9, 8], [8, 9, 3]]);
    let (mut session, key, g) = fixture(&points, &faces, false);
    let mut command = recover_command();
    command["radius_mm"] = json!(5);
    command["recovery"]["fragment_faces"] = json!([5]);
    assert!(session.run(json!([command])).is_err());
    let out = geometry(&session.current, key).unwrap();
    assert_eq!(out.faces, g.faces);
    assert_eq!(out.points, g.points);
}
