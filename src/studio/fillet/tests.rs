use super::*;
use crate::storage::{Encoding, FIXED};
use std::time::Instant;
const KEY: Key = Key {
    node: 0,
    primitive: 0,
};

pub(super) fn fixture(radius: Q, segments: usize, stations: usize, damage: Q) -> Session {
    strip(radius, segments, stations, damage, false, false)
}
pub(super) fn strip(
    radius: Q,
    segments: usize,
    stations: usize,
    damage: Q,
    attributes: bool,
    mirror: bool,
) -> Session {
    let width = segments + 3;
    let mut points = Vec::new();
    let mut faces = Vec::new();
    let mut uv = Vec::new();
    let scale = if mirror {
        V3::new(-TWO, ONE, num(3))
    } else {
        V3::splat(ONE)
    };
    for k in 0..stations {
        for j in 0..width {
            let p = match j {
                0 => V2::new(radius, -radius),
                j if j == width - 1 => V2::new(-radius, radius),
                _ => {
                    V2::from_angle(RIGHT * num(j - 1) / num(segments))
                        * (radius
                            + if k == 0 && j == segments / 2 + 1 {
                                damage
                            } else {
                                ZERO
                            })
                }
            };
            points.push(p.extend(num(k) * radius) / scale);
            uv.push([num(j) / num(width), num(k) / num(stations)]);
            if k + 1 < stations && j + 1 < width {
                let i = k * width + j;
                faces.extend([[i, i + 1, i + width], [i + 1, i + width + 1, i + width]]);
            }
        }
    }
    let n = points.len();
    let mut data = vec![];
    let mut views = vec![];
    let mut accessors = vec![];
    let mut add = |kind: u64, shape: &str, count: usize, bytes: Vec<u8>| {
        let i = views.len();
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        accessors.push(json!({"bufferView":i,"componentType":kind,"type":shape,"count":count}));
        data.extend(bytes);
        i
    };
    let pack = |values: Vec<Q>| {
        let mut bytes = vec![];
        for x in values {
            Encoding::Mgb.store(&mut bytes, x);
        }
        bytes
    };
    let pos = add(
        FIXED,
        "VEC3",
        n,
        pack(
            points
                .iter()
                .flat_map(|p| (*p / num(1000)).to_array())
                .collect(),
        ),
    );
    let ix = add(
        5125,
        "SCALAR",
        faces.len() * 3,
        faces
            .iter()
            .flatten()
            .flat_map(|&i| (i as u32).to_le_bytes())
            .collect(),
    );
    let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"scale":scale}],"materials":[{"name":"satin"}],"meshes":[{"primitives":[{"material":0,"attributes":{"POSITION":pos},"indices":ix}]}]});
    if attributes {
        let p = &mut doc["meshes"][0]["primitives"][0];
        p["attributes"]["TEXCOORD_0"] = json!(add(
            FIXED,
            "VEC2",
            n,
            pack(uv.into_iter().flatten().collect())
        ));
        p["attributes"]["JOINTS_0"] = json!(add(5121, "VEC4", n, vec![0; n * 4]));
        p["attributes"]["WEIGHTS_0"] = json!(add(
            FIXED,
            "VEC4",
            n,
            pack([ONE, ZERO, ZERO, ZERO].repeat(n))
        ));
        p["targets"] =
            json!([{"POSITION":add(FIXED,"VEC3",n,pack([ZERO,ONE/num(1000),ZERO].repeat(n)))}]);
        doc["nodes"][0]["skin"] = json!(0);
        doc["nodes"].as_array_mut().unwrap().push(json!({}));
        doc["scenes"][0]["nodes"] = json!([0, 1]);
        doc["skins"] = json!([{"joints":[1]}]);
        doc["meshes"][0]["weights"] = json!([0]);
    }
    doc["accessors"] = json!(accessors);
    doc["bufferViews"] = json!(views);
    let bytes = glb::exchange::mgb_container(doc, data).unwrap();
    let source = Arc::new(glb::Source::decode(bytes).unwrap());
    let region = Region {
        key: KEY,
        selected: (0..n).collect(),
        free: (0..n).collect(),
        thickness: vec![],
    };
    Session {
        current: Arc::new(Revision {
            source: Some(source),
            region: Some(region),
            ..Default::default()
        }),
        ..Default::default()
    }
}
fn one(s: &mut Session, c: Value) -> Value {
    s.run(json!([c])).unwrap()["results"][0].take()
}
fn repair() -> Value {
    json!({"op":"repair_fillet","max_displacement_mm":ONE/num(5)})
}
fn rebuild() -> Value {
    json!({"op":"rebuild_fillet","method":"rolling_ball","chord_tolerance_mm":ONE/num(100),"budget":{"max_added_vertices":1000,"max_removed_vertices":1000,"max_added_faces":2000,"max_removed_faces":2000,"max_displacement_mm":ONE}})
}
fn check_strip(s: &Session, r: Q, tol: Q) {
    let g = geometry(&s.current, KEY).unwrap();
    let mut error = ZERO;
    let mut sag = ZERO;
    for &f in &g.faces {
        for (i, j) in edges(f) {
            let a = g.points[i];
            let b = g.points[j];
            if [a, b].iter().any(|p| p.x < -tol || p.y < -tol) {
                continue;
            }
            error = error.max((a.x.hypot(a.y) - r).abs());
            let m = (a + b) * MID;
            sag = sag.max(r - m.x.hypot(m.y));
        }
    }
    println!(
        "truth R={r} radial={error} chord={sag} faces={}",
        g.faces.len()
    );
    assert!(error <= tol, "R={r} error={error}");
    assert!(sag <= ONE / num(100), "R={r} sag={sag}");
}
#[test]
fn fillet_precision_and_history() {
    for (radius, segments) in [(ONE / num(10), 8), (ONE, 8), (num(5), 16), (num(20), 32)] {
        let mut s = fixture(radius, segments, 2, radius / num(200));
        let original = geometry(&s.current, KEY).unwrap();
        let detect = one(&mut s, json!({"op":"detect_fillet","scope":"selection"}));
        assert_eq!(detect["status"], "success", "{detect}");
        let mut c = repair();
        c["fillet_id"] = detect["fillets"][0]["fillet_id"].clone();
        let result = one(&mut s, c.clone());
        assert_eq!(result["committed"], true);
        assert_eq!(result["preservation"]["topology"], true);
        let edited = geometry(&s.current, KEY).unwrap();
        assert_eq!(edited.faces, original.faces);
        check_strip(&s, radius, radius / num(100000));
        assert_eq!(
            execute(&mut s, c).unwrap_err().code,
            "fillet_stale_revision"
        );
        one(&mut s, json!({"op":"undo"}));
        assert_eq!(geometry(&s.current, KEY).unwrap().points, original.points);
        one(&mut s, json!({"op":"redo"}));
        assert_eq!(geometry(&s.current, KEY).unwrap().points, edited.points);
    }
}
#[test]
fn fillet_rollback_and_selection() {
    let mut s = fixture(num(5), 8, 2, -ONE / num(20));
    for cmd in [
        json!({"op":"repair_fillet","max_displacement_mm":ONE/num(1000)}),
        json!({"op":"repair_fillet","continuity":"g2","radius_mode":"constant"}),
        json!({"op":"replace_fillet","radius_mm":100}),
        json!({"op":"rebuild_fillet","max_segments":3}),
        json!({"op":"rebuild_fillet","budget":{"max_added_vertices":1}}),
        json!({"op":"refit_fillet","fit":{"method":"least_squares","iterations":1,"convergence_mm":ONE/num(1000000000)}}),
    ] {
        let prior = s.replay_identity().unwrap();
        let err = s.run(json!([cmd])).unwrap_err();
        println!("rejected {}: {}", cmd["op"], err.message);
        assert_eq!(prior, s.replay_identity().unwrap());
        assert!(s.history.is_empty());
    }
    let r = Arc::make_mut(&mut s.current).region.as_mut().unwrap();
    r.free.remove(&5);
    r.selected.remove(&5);
    let old = geometry(&s.current, KEY).unwrap().points;
    assert!(s.run(json!([repair()])).is_err());
    assert_eq!(old, geometry(&s.current, KEY).unwrap().points);
}
#[test]
fn fillet_attributes_and_mirror() {
    let mut s = strip(num(5), 8, 2, ONE / num(20), true, true);
    let result = one(&mut s, repair());
    let delta = &result["changes"]["attributes"];
    assert_eq!(delta["deforming"], true);
    assert_eq!(delta["uv_rows_changed"], 0);
    assert_eq!(delta["weight_rows_changed"], 0);
    assert_eq!(
        delta["streams"]["/targets/0/POSITION"]["changed_vertices"],
        json!([])
    );
    assert_eq!(delta["material_changed"], false);
    let old = s.replay_identity().unwrap();
    assert!(s.run(json!([rebuild()])).is_err());
    assert_eq!(old, s.replay_identity().unwrap());
}
#[test]
fn fillet_reconstruct_and_auto_preview() {
    let mut s = fixture(num(5), 8, 2, ONE / num(20));
    let mut replay = s.clone();
    let old = s.replay_identity().unwrap();
    let report = one(
        &mut s,
        json!({"op":"repair_fillet_auto","allowed_strategies":["normals_only","project_to_arc","local_rebuild"],"preview_only":true,"max_displacement_mm":1}),
    );
    assert_eq!(report["strategy"], "project_to_arc", "{report}");
    assert_eq!(s.replay_identity().unwrap(), old);
    let rebuilt = one(&mut s, rebuild());
    assert!(rebuilt["changes"]["added_faces"].as_u64().unwrap() > 0);
    assert_eq!(rebuilt["after"]["audit"]["self_intersections"], 0);
    assert_eq!(rebuilt["after"]["audit"]["nonmanifold"], 0);
    check_strip(&s, num(5), ONE / num(100000));
    one(&mut replay, rebuild());
    assert_eq!(
        s.replay_identity().unwrap(),
        replay.replay_identity().unwrap()
    );
}
#[test]
fn fillet_circle_constraints() {
    let s = fixture(num(5), 8, 2, ZERO);
    let g = geometry(&s.current, KEY).unwrap();
    let bands = detection::detect(&g, &BTreeSet::new(), ONE / num(100)).unwrap();
    for method in [
        "three_point",
        "least_squares",
        "robust",
        "endpoints",
        "tangents",
    ] {
        let mut b = bands[0].clone();
        fitting::apply(
            &g,
            &mut b,
            &json!({"fit":{"method":method,"weights":[1,2,1,1,1,1,1,2,1]}}),
        )
        .unwrap();
        for station in b.sections {
            assert!((station.radius - num(5)).abs() < ONE / num(1000000));
            assert!(station.center.x.hypot(station.center.y) < ONE / num(1000000));
        }
    }
}
#[test]
fn fillet_session_round_trip_and_fidelity() {
    let original = fixture(num(5), 8, 2, ONE / num(20));
    let dir = std::env::temp_dir().join(format!("mandrel-fillet-session-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("strip.mgb");
    let replay = dir.join("session.json");
    let bytes = &original.current.src().unwrap().bytes;
    std::fs::write(&path, bytes).unwrap();
    if let Some(out) = std::env::var_os("MANDREL_FILLET_FIXTURE") {
        std::fs::write(out, bytes).unwrap();
    }
    let mut session = Session::default();
    let mut command = repair();
    command["fillet_id"] = json!({"$step":2,"pointer":"/fillets/0/fillet_id"});
    let batch = json!([
        {"op":"open","path":path},
        {"op":"region","key":KEY,"vertices":(0..22).collect::<Vec<_>>(),"lock_boundary":false},
        {"op":"analyze_fillet","scope":"selection"},
        {"op":"preview","command":command},
        command,
        {"op":"asset_fidelity","strict":true},
        {"op":"session_save","path":replay}
    ]);
    let output = session.run(batch).unwrap();
    let results = &output["results"];
    assert_eq!(results[3]["preview"]["changes"], results[4]["changes"]);
    assert_eq!(results[4]["committed"], true);
    let mut loaded = Session::default();
    one(&mut loaded, json!({"op":"session_load","path":replay}));
    assert_eq!(
        geometry(&session.current, KEY).unwrap().points,
        geometry(&loaded.current, KEY).unwrap().points
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn fillet_replacement_removal_and_variable_envelope() {
    let mut s = fixture(num(5), 8, 5, ZERO);
    let mut removed = s.clone();
    let mut changed = s.clone();
    let mut remove = json!({"op":"remove_fillet","budget":rebuild()["budget"]});
    remove["budget"]["max_displacement_mm"] = json!(3);
    let result = one(&mut removed, remove);
    assert_eq!(result["after"]["surface"], "sharp_support_intersection");
    let g = geometry(&removed.current, KEY).unwrap();
    assert!(
        g.faces
            .iter()
            .flatten()
            .any(|&i| g.points[i].distance(V3::new(num(5), num(5), ZERO)) < ONE / num(100000))
    );
    let mut replace = rebuild();
    replace["op"] = json!("replace_fillet");
    replace["radius_mm"] = json!(num(9) / TWO);
    let result = one(&mut changed, replace);
    assert!(
        (scalar(&result["after"]["radius_mean_mm"]).unwrap() - num(9) / TWO).abs()
            < ONE / num(100000)
    );
    let variable = one(
        &mut s,
        json!({"op":"variable_fillet","max_displacement_mm":1,"distribution":"uniform_angle",
        "interpolation":"monotone_cubic","radius_profile":[{"t":0,"radius_mm":5},{"t":MID,"radius_mm":num(9)/TWO},{"t":1,"radius_mm":5}]}),
    );
    assert!(scalar(&variable["after"]["radius_max_error_mm"]).unwrap() < ONE / num(100000));
    let g = geometry(&s.current, KEY).unwrap();
    for k in 0..5 {
        assert!((g.points[k * 11 + 1].x - num(5)).abs() < ONE / num(100000));
        assert!((g.points[k * 11 + 9].y - num(5)).abs() < ONE / num(100000));
    }
}

#[test]
fn fillet_auto_rejects_projection_of_a_hole() {
    let mut s = fixture(num(5), 8, 3, ONE / num(20));
    let mut faces = geometry(&s.current, KEY).unwrap().faces;
    faces.remove(9);
    Arc::make_mut(&mut s.current)
        .changes
        .entry(KEY)
        .or_default()
        .topology
        .faces = Some(Arc::new(faces));
    let mut cmd = rebuild();
    cmd["op"] = json!("repair_fillet_auto");
    cmd["allowed_strategies"] = json!(["project_to_arc", "rolling_ball_rebuild"]);
    cmd["allow_topology_change"] = json!(true);
    let result = one(&mut s, cmd);
    assert_eq!(result["strategy"], "rolling_ball_rebuild", "{result}");
    assert_eq!(
        result["candidates"][0]["error"]["code"],
        "fillet_topology_invalid"
    );
    check_strip(&s, num(5), ONE / num(100000));
}

#[test]
fn fillet_noise_is_local_and_deterministic() {
    let mut s = fixture(num(5), 16, 4, ZERO);
    let original = geometry(&s.current, KEY).unwrap();
    let mut seed = 84213u32;
    let mut points = BTreeMap::new();
    for station in 0..4 {
        for j in 4..15 {
            let i = station * 19 + j;
            let p = original.points[i];
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let amplitude = (num(seed % 201) - num(100)) / num(10000);
            points.insert(i, p + p.truncate().normalize().extend(ZERO) * amplitude);
        }
    }
    s.step(Command::SetPositions { world_mm: points }).unwrap();
    let region = Arc::make_mut(&mut s.current).region.as_mut().unwrap();
    region.free.retain(|i| (4..15).contains(&(i % 19)));
    region.selected = region.free.clone();
    one(&mut s, repair());
    check_strip(&s, num(5), ONE / num(100000));
    let g = geometry(&s.current, KEY).unwrap();
    for (id, p) in original.points.iter().enumerate() {
        if !(4..15).contains(&(id % 19)) {
            assert_eq!(*p, g.points[id]);
        }
    }
}

#[test]
fn fillet_local_cost() {
    for stations in [2, 8, 32] {
        let s = fixture(num(5), 8, stations, ONE / num(20));
        let g = geometry(&s.current, KEY).unwrap();
        let start = Instant::now();
        let bands = detection::detect(&g, &BTreeSet::new(), ONE / num(100)).unwrap();
        let detect = start.elapsed();
        let start = Instant::now();
        let (b, rows) = surface::generate(&g, &bands[0], &rebuild(), true).unwrap();
        let fit = start.elapsed();
        let start = Instant::now();
        let mut t = s.clone();
        let result = reconstruction::rebuild(&mut t, KEY, &g, &b, &rows).unwrap();
        let build = start.elapsed();
        let start = Instant::now();
        let d = t.current.inspect_defects(KEY).unwrap();
        let contact = start.elapsed();
        assert!(d["self_hit"].is_null());
        let attributed = strip(num(5), 8, stations, ZERO, true, false);
        let streams = attributed
            .current
            .src()
            .unwrap()
            .attributes(KEY, g.points.len())
            .unwrap();
        let patch = Patch::default();
        let mut discarded = ZERO;
        let start = Instant::now();
        for v in &t.current.changes[&KEY].topology.added {
            let rows =
                glb::stream::transfer(&streams, &patch, v.source, v.bary, &mut discarded).unwrap();
            assert_eq!(discarded, ZERO);
            assert_eq!(rows["/attributes/JOINTS_0"], [0; 4]);
        }
        let transfer = start.elapsed();
        println!(
            "fillet_perf vertices={} faces={} detect_us={} fit_us={} rebuild_including_transfer_us={} inspect_defects_us={} rig_transfer_us={} patch_faces={} added={} moved={}",
            g.points.len(),
            g.faces.len(),
            detect.as_micros(),
            fit.as_micros(),
            build.as_micros(),
            contact.as_micros(),
            transfer.as_micros(),
            result.faces.len(),
            t.current.changes[&KEY].topology.added.len(),
            t.current.changes[&KEY].positions.len()
        );
    }
}
