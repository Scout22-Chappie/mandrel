use super::*;
use crate::storage::{Encoding, FIXED};
mod cross;

const PRIMARY: Key = Key {
    node: 0,
    primitive: 0,
};
const SECONDARY: Key = Key {
    node: 0,
    primitive: 1,
};
const MIRRORED: Key = Key {
    node: 3,
    primitive: 0,
};
const INSTANCE: Key = Key {
    node: 4,
    primitive: 0,
};

// Same cylindrical strip, cut either along a generator or at a station.
// Each material has its own UV island, skin and morph rows, including two
// independently stored copies of the damaged point on the seam.
pub(in crate::studio::fillet) fn strip(longitudinal: bool) -> (Session, Value) {
    cylindrical(longitudinal, false, false)
}
pub(in crate::studio::fillet) fn cross_strip(longitudinal: bool) -> (Session, Value) {
    cylindrical(longitudinal, false, true)
}
fn cylindrical(longitudinal: bool, hole: bool, cross: bool) -> (Session, Value) {
    let mut views = vec![];
    let mut accessors = vec![];
    let mut data = vec![];
    let mut add = |kind: u64, shape: &str, count: usize, bytes: Vec<u8>| {
        let i = views.len();
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        accessors.push(json!({"bufferView":i,"componentType":kind,"count":count,"type":shape}));
        data.extend(bytes);
        i
    };
    let mut primitives = vec![];
    let mut counts = [0; 2];
    for (part, n) in counts.iter_mut().enumerate() {
        let reflected = cross && part == 1;
        let (x, y, w, h) = if longitudinal {
            (part * 5, 0, 6, if hole { 5 } else { 3 })
        } else {
            (0, part, 11, 2)
        };
        let skip = |u: usize, k: usize| hole && k == 2 && (4..=6).contains(&u);
        let mut slots = vec![usize::MAX; w * h];
        for (i, slot) in slots.iter_mut().enumerate() {
            if !skip(x + i % w, y + i / w) {
                *slot = *n;
                *n += 1;
            }
        }
        let mut positions = vec![];
        let mut uv = vec![];
        let mut weights = vec![];
        let mut normals = vec![];
        let mut morph = vec![];
        let mut indices = vec![];
        for z in 0..h {
            for j in 0..w {
                let (u, k) = (x + j, y + z);
                if skip(u, k) {
                    continue;
                }
                let dir = V2::from_angle(RIGHT * num(u.clamp(1, 9) - 1) / num(8));
                let r = num(5)
                    + if !hole && (u, k) == (5, 1) {
                        ONE / num(20)
                    } else {
                        ZERO
                    };
                let p = match u {
                    0 => V2::new(r, -r),
                    10 => V2::new(-r, r),
                    _ => dir * r,
                };
                let mut pos = p.extend(num(k * 5)) / num(1000);
                if reflected {
                    pos.x = ONE - pos.x;
                    pos.z *= TWO;
                }
                for v in pos.to_array() {
                    Encoding::Mgb.store(&mut positions, v);
                }
                let tilt = if !hole && (u, k) == (5, 1) {
                    ONE / num(10)
                } else {
                    ZERO
                };
                let mut n = dir.extend(tilt);
                if reflected {
                    n.x = -n.x;
                    n.z *= MID;
                }
                for v in n.normalize().to_array() {
                    Encoding::Mgb.store(&mut normals, v);
                }
                for v in [num(part * 2) + num(j) / num(w), num(z) / num(h)] {
                    Encoding::Mgb.store(&mut uv, v);
                }
                let t = num(u) / num(10);
                for v in [ONE - t, t, ZERO, ZERO] {
                    Encoding::Mgb.store(&mut weights, v);
                }
                for v in [ZERO, num(k + 1) / num(1000), ZERO] {
                    Encoding::Mgb.store(&mut morph, v);
                }
                if j + 1 < w && z + 1 < h && !(hole && (3..7).contains(&u) && (1..3).contains(&k)) {
                    let i = z * w + j;
                    for mut face in [[i, i + 1, i + w], [i + 1, i + w + 1, i + w]] {
                        if reflected {
                            face.swap(1, 2);
                        }
                        for id in face {
                            indices.extend((slots[id] as u32).to_le_bytes());
                        }
                    }
                }
            }
        }
        let position = add(FIXED, "VEC3", *n, positions);
        let normal = add(FIXED, "VEC3", *n, normals);
        let uv = add(FIXED, "VEC2", *n, uv);
        let weights = add(FIXED, "VEC4", *n, weights);
        let joints = add(5121, "VEC4", *n, [0, 1, 0, 0].repeat(*n));
        let target = add(FIXED, "VEC3", *n, morph);
        let faces = add(5125, "SCALAR", indices.len() / 4, indices);
        primitives.push(json!({"attributes":{"POSITION":position,"NORMAL":normal,"TEXCOORD_0":uv,"WEIGHTS_0":weights,"JOINTS_0":joints},"material":part,"indices":faces,"targets":[{"POSITION":target}]}));
    }
    let second = if cross { MIRRORED } else { SECONDARY };
    let companion = cross.then(|| primitives.pop().unwrap());
    let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1,2]}],"nodes":[{"mesh":0,"skin":0},{},{}],"skins":[{"joints":[1,2]}],"meshes":[{"weights":[0],"primitives":primitives}],"materials":[{"name":"first"},{"name":"second"}],"bufferViews":views,"accessors":accessors});
    if let Some(p) = companion {
        doc["scenes"][0]["nodes"] = json!([0, 1, 2, 3, 4]);
        doc["meshes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"weights":[0],"primitives":[p]}));
        for x in [1, 2] {
            doc["nodes"]
                .as_array_mut()
                .unwrap()
                .push(json!({"mesh":1,"skin":0,"translation":[x,0,0],"scale":[-1,1,MID]}));
        }
    }
    let src = glb::Source::decode(glb::exchange::mgb_container(doc, data).unwrap()).unwrap();
    let mut session = Session::default();
    let r = Arc::make_mut(&mut session.current);
    r.source = Some(Arc::new(src));
    r.region = Some(Region {
        key: PRIMARY,
        free: (0..counts[0]).collect(),
        selected: (0..counts[0]).collect(),
        thickness: vec![],
    });
    (
        session,
        json!([{"key":second,"vertices":(0..counts[1]).collect::<Vec<_>>() }]),
    )
}
fn grid_fixture() -> (Session, Value) {
    let (s, parts) = cylindrical(true, true, false);
    let cmd = json!({"op":"rebuild_fillet","primitives":parts,"method":"hermite","boundary_width":4,
        "boundary":[9,10,11,35,36,40,46,45,44,20,19,15],"continuity":"g0",
        "allow_deforming_topology":true,"preserve_skin":true,"preserve_uv":true,"preserve_morph":true,
        "budget":{"max_added_vertices":4,"max_added_faces":16}});
    (s, cmd)
}

#[test]
fn fillet_joint_corner_grid_locked_rows_budget_and_window() {
    for scope in ["selection", "local"] {
        let (mut s, mut c) = grid_fixture();
        c["scope"] = json!(scope);
        if scope == "local" {
            c["local_margin_mm"] = json!(1);
        }
        let prior = s.current.clone();
        let mut locked = c.clone();
        locked["primitives"][0]["vertices"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_u64() != Some(8));
        assert!(s.run(json!([locked])).is_err());
        let mut low = c.clone();
        low["budget"]["max_added_vertices"] = json!(3);
        assert_eq!(
            execute(&mut s, low).unwrap_err().code,
            "fillet_budget_exceeded"
        );
        let mut preview = c.clone();
        preview["preview_only"] = json!(true);
        let proposed = one(&mut s, preview);
        assert_eq!(proposed["committed"], false);
        assert!(Arc::ptr_eq(&prior, &s.current));
        assert!(s.history.is_empty());
        let done = one(&mut s, c);
        assert_eq!(done["changes"]["added_faces"], 16);
        assert_eq!(done["changes"]["added_vertices"], 4);
        assert_eq!(
            done["after"]["corner"]["material_partition"]["seam_copies"],
            1
        );
        assert_eq!(done["after"]["audit"]["self_intersections"], 0);
        assert_eq!(done["changes"], proposed["changes"]);
        assert_eq!(seam(&s).len(), 5);
        let src = s.current.src().unwrap();
        let packed = glb::Source::decode(src.encode(&s.current.changes).unwrap().0).unwrap();
        for key in [PRIMARY, SECONDARY] {
            let g = packed.geometry(key, &Changes::new()).unwrap();
            let streams = packed.attributes(key, g.points.len()).unwrap();
            let source = src.attributes(key, 28).unwrap();
            for path in [
                "/attributes/TEXCOORD_0",
                "/attributes/WEIGHTS_0",
                "/attributes/JOINTS_0",
                "/targets/0/POSITION",
            ] {
                for i in 0..28 {
                    assert_eq!(streams[path].row(i), source[path].row(i));
                }
            }
            for id in 28..30 {
                let row = |path: &str| streams[path].values(streams[path].row(id)).unwrap();
                let uv = row("/attributes/TEXCOORD_0");
                assert!((ZERO..ONE).contains(&(uv[0] - num(2 * key.primitive))));
                assert!((uv[1] - TWO / num(5)).abs() < ONE / num(1_000_000));
                let w = row("/attributes/WEIGHTS_0");
                assert_eq!(w.iter().copied().sum::<Q>(), ONE);
                assert!(
                    (row("/targets/0/POSITION")[1] - num(3) / num(1000)).abs()
                        < ONE / num(1_000_000)
                );
            }
        }
        one(&mut s, json!({"op":"undo"}));
        assert_eq!(seam(&s).len(), 4);
        one(&mut s, json!({"op":"redo"}));
        assert_eq!(seam(&s).len(), 5);
    }
}

#[test]
fn fillet_joint_corner_replay_and_batch_rollback() {
    let (fixture, cmd) = grid_fixture();
    let dir = std::env::temp_dir().join(format!(
        "mandrel-joint-corner-session-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("source.mgb");
    let replay = dir.join("session.json");
    std::fs::write(&path, &fixture.current.src().unwrap().bytes).unwrap();
    let mut s = Session::default();
    s.run(json!([{"op":"open","path":path},{"op":"region","key":PRIMARY,"vertices":(0..28).collect::<Vec<_>>(),"lock_boundary":false}])).unwrap();
    assert!(s.run(json!([cmd, cmd])).is_err());
    assert_eq!(seam(&s).len(), 4);
    s.run(json!([cmd,{"op":"asset_fidelity","strict":true},{"op":"session_save","path":replay}]))
        .unwrap();
    let mut loaded = Session::default();
    one(&mut loaded, json!({"op":"session_load","path":replay}));
    let encode = |s: &Session| {
        s.current
            .src()
            .unwrap()
            .encode(&s.current.changes)
            .unwrap()
            .0
    };
    assert_eq!(encode(&loaded), encode(&s));
    std::fs::remove_dir_all(dir).unwrap();
}

#[cfg(feature = "hardware-tests")]
#[test]
fn fillet_joint_corner_hardware() {
    let _scope = crate::studio::DeviceScope;
    let root = std::env::var_os("MANDREL_FILLET_CORNER").map(PathBuf::from);
    let dir = root.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("mandrel-corner-{}", std::process::id()))
    });
    for sphere in [false, true] {
        let (mut s, mut cmd) = if sphere {
            trihedral(false)
        } else {
            grid_fixture()
        };
        let dir = if sphere {
            dir.join("sphere")
        } else {
            dir.clone()
        };
        std::fs::create_dir_all(&dir).unwrap();
        if root.is_some() {
            output(&dir.join("source.mgb"), &s.current.src().unwrap().bytes).unwrap();
        }
        cmd["visualization"] = json!({"directory":dir,"adapter":"hardware","size":384});
        let mut report = one(&mut s, cmd.clone());
        let v = &report["visualization"];
        assert_eq!(v["adapter"]["actual"], "hardware");
        assert_eq!(
            v["macro_primitives"].as_array().unwrap().len(),
            if sphere { 3 } else { 2 }
        );
        assert_eq!(v["macro_target"], "joint_corner");
        assert_ne!(
            v["before"]["images"]["macro"]["readback_fingerprint"],
            v["after"]["images"]["macro"]["readback_fingerprint"]
        );
        if root.is_some() {
            report["command"] = cmd;
            output(
                &dir.join("report.json"),
                &serde_json::to_vec_pretty(&report).unwrap(),
            )
            .unwrap();
        }
    }
    if root.is_none() {
        std::fs::remove_dir_all(dir).unwrap();
    }
}
// Three mutually perpendicular cylinders. Each tangent plane is one triangle
// shared geometrically by neighbouring cylinders, with separate material rows.
fn trihedral(cap: bool) -> (Session, Value) {
    corner_fixture(cap, false)
}
pub(in crate::studio::fillet) fn cross_corner() -> (Session, Value) {
    corner_fixture(false, true)
}
fn corner_fixture(cap: bool, cross: bool) -> (Session, Value) {
    let mut views = vec![];
    let mut accessors = vec![];
    let mut data = vec![];
    let mut add = |kind: u64, shape: &str, count: usize, bytes: Vec<u8>| {
        let i = views.len();
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        accessors.push(json!({"bufferView":i,"componentType":kind,"count":count,"type":shape}));
        data.extend(bytes);
        i
    };
    let count = if cap { 20 } else { 19 };
    let mut primitives = vec![];
    for i in 0..3 {
        let (x, y, z) = (V3::AXES[i], V3::AXES[(i + 1) % 3], V3::AXES[(i + 2) % 3]);
        let mut positions = vec![];
        let mut normals = vec![];
        let mut uv = vec![];
        let mut row = |p: V3, n: V3, u: Q, v: Q| {
            let p = p / num(1000);
            let (p, n) = match (cross, i) {
                (true, 0) => (p - V3::AXES[0], n),
                (true, 1) => (
                    V3::new(-p.x, (p.y - ONE) * TWO, p.z),
                    V3::new(-n.x, n.y * MID, n.z).normalize(),
                ),
                (true, 2) => (V3::new(p.y, p.z + ONE, p.x - ONE), V3::new(n.y, n.z, n.x)),
                _ => (p, n),
            };
            for t in p.to_array() {
                Encoding::Mgb.store(&mut positions, t);
            }
            for t in n.to_array() {
                Encoding::Mgb.store(&mut normals, t);
            }
            for t in [u + num(3 * i), v] {
                Encoding::Mgb.store(&mut uv, t);
            }
        };
        for k in 0..2 {
            for j in 0..=8 {
                let u = num(j) / num(8);
                let (s, c) = (RIGHT * u).sin_cos();
                let n = match j {
                    0 => x,
                    8 => y,
                    _ => x * c + y * s,
                };
                row((n - z * num(1 - k)) * num(5), n, u, num(k));
            }
        }
        row((x - y) * num(5), x, -ONE, ZERO);
        if cap {
            row(V3::splat(TWO), V3::splat(ONE).normalize(), MID, TWO);
        }
        let mut triangles = vec![[0u32, 9, 18]];
        for j in 0..8 {
            triangles.extend([[j, j + 1, j + 9], [j + 1, j + 10, j + 9]]);
        }
        if cap {
            triangles.extend((0..8).map(|j| [j + 9, j + 10, 19]));
        }
        if cross && i == 1 {
            for face in &mut triangles {
                face.swap(1, 2);
            }
        }
        let pos = add(FIXED, "VEC3", count, positions);
        let norm = add(FIXED, "VEC3", count, normals);
        let mut attrs = json!({"POSITION":pos,"NORMAL":norm});
        if cap {
            attrs["TEXCOORD_0"] = json!(add(FIXED, "VEC2", count, uv));
        }
        let faces = add(
            5125,
            "SCALAR",
            triangles.len() * 3,
            triangles
                .into_iter()
                .flatten()
                .flat_map(u32::to_le_bytes)
                .collect(),
        );
        primitives.push(json!({"attributes":attrs,"indices":faces,"material":i}));
    }
    let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"materials":[{},{},{}],"bufferViews":views,"accessors":accessors});
    if cross {
        doc["scenes"][0]["nodes"] = json!([0, 1]);
        doc["nodes"] = json!([
            {"mesh":0,"translation":[1,0,0],"children":[2]},
            {"mesh":1,"translation":[0,1,0],"scale":[-1,MID,1]},
            {"mesh":2,"matrix":[0,1,0,0,0,0,1,0,1,0,0,0,0,0,-1,1]}]);
        doc["meshes"] = Value::Array(
            primitives
                .into_iter()
                .map(|p| json!({"primitives":[p]}))
                .collect(),
        );
    } else {
        doc["meshes"] = json!([{"primitives":primitives}]);
    }
    let src = glb::Source::decode(glb::exchange::mgb_container(doc, data).unwrap()).unwrap();
    let mut session = Session::default();
    let rev = Arc::make_mut(&mut session.current);
    rev.source = Some(Arc::new(src));
    rev.region = Some(Region {
        key: PRIMARY,
        free: (0..count).collect(),
        selected: (0..count).collect(),
        thickness: vec![],
    });
    let parts: Vec<_> = (1..3)
        .map(|i| json!({"key":{"node":0,"primitive":i},"vertices":(0..count).collect::<Vec<_>>()}))
        .collect();
    if cross {
        let mut parts = parts;
        for (i, p) in parts.iter_mut().enumerate() {
            p["key"] = json!({"node":i+1,"primitive":0});
        }
        return (
            session,
            json!({"op":"blend_corner","scope":"local","primitives":parts,"method":"sphere","radius_mm":5,"chord_tolerance_mm":ONE / num(100),"max_segments":64,
            "budget":{"max_added_faces":12000,"max_removed_faces":300,"max_added_vertices":6000,"max_removed_vertices":0}}),
        );
    }
    (
        session,
        json!({"op":"blend_corner","primitives":parts,"method":"sphere","segments":2,"radius_mm":5,"allow_drop_attributes":cap,
        "budget":{"max_added_vertices":30,"max_removed_vertices":3,"max_added_faces":72,"max_removed_faces":24}}),
    )
}

#[test]
fn fillet_joint_corner_automatic_three_band_disk() {
    for cap in [false, true] {
        let (mut session, c) = trihedral(cap);
        let read = one(
            &mut session,
            json!({"op":"detect_fillet","primitives":c["primitives"]}),
        );
        assert_eq!(read["fillets"].as_array().unwrap().len(), 3, "{read}");
        let mut auto = c.clone();
        auto["op"] = json!("repair_fillet_auto");
        auto["allowed_strategies"] = json!(["corner_blend"]);
        auto["allow_topology_change"] = json!(true);
        auto["preview_only"] = json!(true);
        let preview = one(&mut session, auto);
        assert_eq!(preview["status"], "preview", "{preview}");
        assert!(session.history.is_empty());
        if cap {
            let mut pinned = c.clone();
            pinned["fixed_vertices"] = json!([19]);
            assert_eq!(
                execute(&mut session, pinned).unwrap_err().code,
                "fillet_displacement_exceeded"
            );
        }
        let done = one(&mut session, c);
        assert_eq!(done["action"], preview["action"]);
        assert_eq!(done["action"]["material_partition"]["seam_copies"], 5);
        assert_eq!(done["action"]["replaced_faces"], if cap { 24 } else { 0 });
        assert_eq!(done["changes"]["added_vertices"], 30);
        assert_eq!(done["changes"]["added_faces"], 72);
        assert_eq!(done["changes"]["removed_vertices"], if cap { 3 } else { 0 });
        let mut poles = BTreeSet::new();
        for primitive in 0..3 {
            let key = Key { node: 0, primitive };
            let g = geometry(&session.current, key).unwrap();
            let normals = normals::world_normals(&session.current, key)
                .unwrap()
                .unwrap();
            for (id, p) in g.points.iter().enumerate().skip(if cap { 20 } else { 19 }) {
                assert!((p.length() - num(5)).abs() < ONE / num(1_000_000));
                assert!(p.normalize().dot(normals[id]) > ONE - ONE / num(1_000_000));
            }
            poles.insert(*g.points.last().unwrap());
        }
        assert_eq!(poles.len(), 1);
    }
}
fn one(s: &mut Session, c: Value) -> Value {
    s.run(json!([c])).unwrap()["results"][0].take()
}
fn seam(s: &Session) -> Vec<V3> {
    let a = geometry(&s.current, PRIMARY).unwrap();
    let b = geometry(&s.current, SECONDARY).unwrap();
    a.points
        .into_iter()
        .filter(|v| b.points.contains(v))
        .collect()
}
#[test]
fn fillet_joint_seam_projection_is_one_revision() {
    for longitudinal in [true, false] {
        let (mut s, parts) = strip(longitudinal);
        let before = seam(&s);
        let read = one(&mut s, json!({"op":"analyze_fillet","primitives":parts}));
        assert_eq!(read["status"], "success", "{read}");
        let cmd = json!({"op":"repair_fillet","primitives":parts,"fillet_id":read["fillets"][0]["fillet_id"],"max_displacement_mm":1});
        let mut preview = cmd.clone();
        preview["preview_only"] = json!(true);
        assert_eq!(one(&mut s, preview)["committed"], false);
        assert_eq!(seam(&s), before);
        let mut locked = cmd.clone();
        locked["primitives"][0]["vertices"]
            .as_array_mut()
            .unwrap()
            .retain(|v| v.as_u64() != Some(if longitudinal { 6 } else { 5 }));
        assert!(s.run(json!([locked])).is_err());
        assert!(s.history.is_empty());
        let edit = one(&mut s, cmd.clone());
        assert_eq!(edit["changes"]["moved_vertices"], 2);
        let after = seam(&s);
        assert_eq!(after.len(), before.len());
        assert_ne!(after, before);
        for (key, id) in [
            (PRIMARY, if longitudinal { 11 } else { 16 }),
            (SECONDARY, if longitudinal { 6 } else { 5 }),
        ] {
            let n = normals::world_normals(&s.current, key).unwrap().unwrap()[id];
            let p = geometry(&s.current, key).unwrap().points[id];
            let radial = V3::new(p.x, p.y, ZERO).normalize();
            assert!(n.dot(radial) > ONE - ONE / num(100000));
        }
        for v in &after {
            if v.x >= ZERO && v.y >= ZERO {
                assert!((v.x.hypot(v.y) - num(5)).abs() < ONE / num(100000));
            }
        }
        assert_eq!(s.history.len(), 1);
        assert_eq!(
            execute(&mut s, cmd).unwrap_err().code,
            "fillet_stale_revision"
        );
        one(&mut s, json!({"op":"undo"}));
        assert_eq!(seam(&s), before);
        one(&mut s, json!({"op":"redo"}));
        assert_eq!(seam(&s), after);
    }
}
#[test]
fn fillet_joint_g2_keeps_both_shading_charts() {
    let (mut s, parts) = strip(true);
    let report = one(
        &mut s,
        json!({"op":"repair_fillet","primitives":parts,"continuity":"g2","max_displacement_mm":1}),
    );
    assert_eq!(report["committed"], true);
    assert_eq!(seam(&s).len(), 3);
    assert!(scalar(&report["after"]["shading"]["max_normal_error_deg"]).unwrap() < ONE / num(1000));
    assert!(
        scalar(&report["after"]["continuity"]["g2_error_per_mm"]).unwrap() < ONE / num(1000000)
    );
}

#[cfg(feature = "hardware-tests")]
#[test]
fn fillet_joint_hardware() {
    let _scope = crate::studio::DeviceScope;
    let (mut s, parts) = strip(true);
    let root = std::env::var_os("MANDREL_FILLET_SPECIAL").map(PathBuf::from);
    let dir = root
        .clone()
        .unwrap_or_else(|| {
            std::env::temp_dir().join(format!("mandrel-joint-{}", std::process::id()))
        })
        .join("joint");
    std::fs::create_dir_all(&dir).unwrap();
    if root.is_some() {
        output(&dir.join("source.mgb"), &s.current.src().unwrap().bytes).unwrap();
    }
    let report = one(
        &mut s,
        json!({"op":"rebuild_fillet","primitives":parts,"segments":16,"max_displacement_mm":1,"allow_deforming_topology":true,"budget":{"max_added_vertices":32,"max_added_faces":100,"max_removed_faces":100},"visualization":{"directory":dir,"adapter":"hardware","size":384}}),
    );
    let v = &report["visualization"];
    assert_eq!(v["adapter"]["actual"], "hardware");
    assert_eq!(v["macro_primitives"], json!([PRIMARY, SECONDARY]));
    assert_ne!(
        v["before"]["images"]["radius_error"]["readback_fingerprint"],
        v["after"]["images"]["radius_error"]["readback_fingerprint"]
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
fn fillet_joint_rebuild_budgets_and_stream_provenance() {
    for longitudinal in [true, false] {
        let (mut s, parts) = strip(longitudinal);
        let mut command = json!({"op":"rebuild_fillet","primitives":parts,"segments":16,"max_displacement_mm":1,"budget":{"max_added_vertices":100,"max_added_faces":100,"max_removed_faces":100}});
        let prior = s.current.clone();
        assert!(s.run(json!([command])).is_err());
        command["allow_deforming_topology"] = json!(true);
        command["budget"]["max_added_vertices"] = json!(20);
        assert_eq!(
            execute(&mut s, command.clone()).unwrap_err().code,
            "fillet_budget_exceeded"
        );
        assert!(Arc::ptr_eq(&s.current, &prior));
        command["budget"]["max_added_vertices"] = json!(32);
        let edited = one(&mut s, command);
        assert_eq!(
            edited["changes"]["added_vertices"],
            if longitudinal { 24 } else { 32 }
        );
        assert_eq!(seam(&s).len(), if longitudinal { 3 } else { 19 });
        let src = s.current.src().unwrap();
        let packed = glb::Source::decode(src.encode(&s.current.changes).unwrap().0).unwrap();
        for key in [PRIMARY, SECONDARY] {
            assert_eq!(packed.binding(key).unwrap().1["material"], key.primitive);
            let original = src.triangle_streams(key).unwrap().0.count;
            let geometry = packed.geometry(key, &Changes::new()).unwrap();
            let streams = packed.attributes(key, geometry.points.len()).unwrap();
            let old = src.attributes(key, original).unwrap();
            for path in [
                "/attributes/TEXCOORD_0",
                "/attributes/WEIGHTS_0",
                "/attributes/JOINTS_0",
                "/targets/0/POSITION",
            ] {
                for i in 0..original {
                    assert_eq!(streams[path].row(i), old[path].row(i));
                }
            }
            for i in original..geometry.points.len() {
                let values = |path: &str| streams[path].values(streams[path].row(i)).unwrap();
                let u = values("/attributes/TEXCOORD_0")[0] - num(key.primitive * 2);
                assert!((ZERO..ONE).contains(&u));
                let w = values("/attributes/WEIGHTS_0");
                assert_eq!(w.iter().copied().sum::<Q>(), ONE);
                assert!(w[0] > ZERO && w[1] > ZERO);
                assert!(values("/targets/0/POSITION")[1] > ZERO);
            }
        }
    }
}
