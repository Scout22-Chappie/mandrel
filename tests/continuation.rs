mod alignment_support;
mod exact;
use alignment_support::{example, fixture, run};
use serde_json::{Value, json};
use std::{fs, path::Path};

#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
use exact::decimal;
use num_bigint::BigInt;

fn numerator(milli: i64) -> BigInt {
    let magnitude = (BigInt::from(milli.unsigned_abs()) << 128usize) + 500i32;
    magnitude / 1000i32 * milli.signum()
}
fn component(milli: i64) -> [u8; 32] {
    let mut bytes = numerator(milli).to_signed_bytes_le();
    bytes.resize(32, if milli < 0 { 255 } else { 0 });
    bytes.try_into().unwrap()
}
fn field(milli: i64) -> Value {
    json!({"$q128":numerator(milli).to_string()})
}
fn key() -> Value {
    json!({"node":0,"primitive":0})
}
fn mesh(dir: &Path, points: &[[i64; 3]], faces: &[[u32; 3]], extra: &str) {
    let mut data = vec![];
    let mut views = vec![];
    let mut attrs = vec![];
    let mut add = |bytes: Vec<u8>, shape: &str, kind: u32, n: usize| {
        views.push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":bytes.len()}));
        attrs.push(json!({"bufferView":views.len()-1,"type":shape,"componentType":kind,"count":n}));
        data.extend(bytes);
        data.resize(data.len().next_multiple_of(4), 0);
    };
    add(
        points
            .iter()
            .flatten()
            .flat_map(|x| component(*x))
            .collect(),
        "VEC3",
        0x4d51,
        points.len(),
    );
    add(
        faces
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect(),
        "SCALAR",
        5125,
        faces.len() * 3,
    );
    let mut streams = json!({"POSITION":0});
    if extra == "uv" {
        add(
            [0, 0, 1000, 0, 1000, 1000, 500, 500]
                .into_iter()
                .flat_map(component)
                .collect(),
            "VEC2",
            0x4d51,
            4,
        );
        streams["TEXCOORD_0"] = json!(2);
    }
    if extra == "weights" {
        add(
            [0u8, 0, 0, 0].repeat(points.len()),
            "VEC4",
            5121,
            points.len(),
        );
        add(
            (0..points.len())
                .flat_map(|i| [if i == 0 { 700 } else { 1000 }, 0, 0, 0])
                .flat_map(component)
                .collect(),
            "VEC4",
            0x4d51,
            points.len(),
        );
        streams["JOINTS_0"] = json!(2);
        streams["WEIGHTS_0"] = json!(3);
    }
    let mut doc = json!({"asset":{"version":"2.0","format":"mandrel-binary-1"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":streams,"indices":1}]}],"buffers":[{"byteLength":data.len()}],"bufferViews":views,"accessors":attrs});
    if extra == "weights" {
        doc["nodes"][0]["skin"] = json!(0);
        doc["skins"] = json!([{"joints":[1]}]);
        doc["nodes"].as_array_mut().unwrap().push(json!({}));
        doc["scenes"][0]["nodes"] = json!([0, 1]);
    }
    if extra == "instance" {
        doc["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!({"mesh":0,"translation":[field(1),field(1),field(1)]}));
        doc["scenes"][0]["nodes"] = json!([0, 1]);
    }
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for n in [1, 28 + header.len() + data.len(), header.len(), 0x4e4f534a] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(header);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(data);
    fs::write(dir.join("input.mgb"), out).unwrap();
}
fn verify_repair(dir: &Path, defect: &str, policy: Value, vertices: Vec<usize>) {
    let inspect = json!({"op":"inspect_defects","key":key()});
    let mut job = vec![
        json!({"op":"open","path":"input.mgb"}),
        json!({"op":"region","key":key(),"vertices":vertices,"lock_boundary":false}),
        inspect.clone(),
        json!({"op":"repair_auto","defect":defect,"policy":policy}),
        json!({"op":"undo"}),
        inspect.clone(),
        json!({"op":"redo"}),
        inspect.clone(),
        json!({"op":"save","path":"fixed.mgb"}),
    ];
    let r = run(dir, &job, true);
    assert_eq!(r[2], r[5]);
    assert_eq!(r[3]["remaining"], 0);
    assert_eq!(r[3]["after"], r[7]);
    assert_ne!(r[2][defect], r[7][defect]);
    let verify = run(
        dir,
        &[json!({"op":"open","path":"fixed.mgb"}), inspect],
        true,
    );
    assert_eq!(verify[1], r[7]);
    job.truncate(4);
    job[1]["fixed"] = json!(vertices);
    let e = run(dir, &job, false);
    assert!(
        matches!(
            e["code"].as_str(),
            Some("repair_failed" | "constraint_conflict" | "ambiguous_repair" | "invalid_studio")
        ),
        "{e}"
    );
}
#[test]
fn repair_policy_matrix() {
    let quad = [[0, 0, 0], [24, 0, 0], [24, 24, 0], [0, 24, 0]];
    let faces = [[0, 1, 2], [0, 2, 3]];
    let tet = [quad[0], quad[1], quad[3], [0, 0, 24]];
    let solid = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let d = fixture("weights");
    mesh(&d, &quad, &faces, "weights");
    verify_repair(
        &d,
        "invalid_weights",
        json!({"kind":"normalize_weights"}),
        vec![0],
    );
    let d = fixture("chart");
    mesh(&d, &quad, &faces, "uv");
    verify_repair(
        &d,
        "degenerate_uv",
        json!({"kind":"extend_uv","set":0}),
        vec![3],
    );
    let d = fixture("hole");
    mesh(&d, &tet, &solid[..3], "");
    verify_repair(
        &d,
        "boundary",
        json!({"kind":"fill","max_perimeter_mm":110}),
        vec![1, 2, 3],
    );
    let d = fixture("dup");
    mesh(
        &d,
        &[quad[0], quad[1], quad[2], quad[3], quad[0]],
        &[[0, 1, 2], [4, 2, 3]],
        "",
    );
    verify_repair(
        &d,
        "coincident_pairs",
        json!({"kind":"weld"}),
        (0..5).collect(),
    );
    let d = fixture("winding");
    mesh(&d, &tet, &[[0, 1, 2], solid[1], solid[2], solid[3]], "");
    verify_repair(&d, "flipped", json!({"kind":"orient"}), (0..4).collect());
    let d = fixture("triple");
    let mut repeated = solid.to_vec();
    repeated.push([2, 1, 0]);
    mesh(&d, &tet, &repeated, "");
    verify_repair(
        &d,
        "nonmanifold",
        json!({"kind":"remove_duplicate_faces"}),
        (0..4).collect(),
    );
    let d = fixture("flat");
    mesh(&d, &[quad[0], quad[1], [12, 0, 0], quad[3]], &faces, "");
    verify_repair(
        &d,
        "degenerate",
        json!({"kind":"relax","max_displacement_mm":12}),
        vec![2],
    );
    let d = fixture("cross");
    let policy =
        json!({"kind":"separate","direction":[0,0,1],"clearance_mm":1,"max_displacement_mm":40});
    mesh(
        &d,
        &[
            quad[0],
            quad[1],
            quad[2],
            [12, 4, -3],
            [12, 4, 5],
            [16, 7, 1],
        ],
        &[[0, 1, 2], [3, 4, 5]],
        "",
    );
    verify_repair(&d, "self_hit", policy.clone(), vec![3, 4, 5]);
    let d = fixture("intersect");
    mesh(&d, &tet, &solid, "instance");
    verify_repair(&d, "penetration", policy, (0..4).collect());
}
#[test]
fn budget_and_open_orientation_are_not_guessed() {
    let d = fixture("ambiguity");
    mesh(
        &d,
        &[[0, 0, 0], [23, 0, 0], [23, 22, 0], [0, 22, 0]],
        &[[0, 1, 2], [0, 3, 2]],
        "",
    );
    let mut job = vec![
        json!({"op":"open","path":"input.mgb"}),
        json!({"op":"modify_region","spec":{"key":key(),"mode":"part"}}),
        json!({"op":"repair_auto","defect":"flipped","policy":{"kind":"orient"}}),
    ];
    assert_eq!(run(&d, &job, false)["code"], "ambiguous_repair");
    let mut sample = example()[..5].to_vec();
    sample[4]["bind"] = json!(false);
    sample.push(json!({"op":"mesh_edit","action":{"kind":"delete_faces","faces":[0]}}));
    job = sample;
    job.push(json!({"op":"repair_auto","defect":"boundary","policy":{"kind":"fill","max_perimeter_mm":decimal(1,3)}}));
    assert_eq!(run(&d, &job, false)["code"], "repair_budget_exceeded");
}

#[test]
fn joint_native_hard_equality_and_permutation() {
    let mut reference = None;
    for scale in [1i128, 2, 5] {
        for swap in [false, true] {
            let d = fixture("joint-fit");
            let mut job = example();
            let size = exact::decimal(800 / scale, 4);
            let doc = json!({"materials":[{"id":"steel","color":[90,120,130]}],"parts":[{"part_id":"body","material":"steel","shape":{"type":"box","size":[size,size,decimal(3,2)]}}]});
            fs::write(d.join("native.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
            job[1]["camera"]["lens"]["px_per_mm"] = json!(scale);
            job[2]["points_px"] = json!([[110, 70], [210, 70], [210, 170], [110, 170]]);
            let mut vars=(0..2).map(|i|json!({"pointer":format!("/parts/0/shape/size/{i}"),"probe":exact::decimal(10/scale,4),"range":[exact::decimal(300/scale,4),exact::decimal(1200/scale,4)]})).collect::<Vec<_>>();
            if swap {
                vars.reverse();
            }
            let mut ops = vec![json!({"op":"native_open","path":"native.json"})];
            ops.extend_from_slice(&job[..4]);
            ops.extend([json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":[7,6,2,3],"back":[4,5,1,0],"thickness_mm":30}),
            json!({"op":"modify_region","spec":{"key":key(),"mode":"binding","name":"body.outer"}}),
            json!({"op":"constrain","id":"square","rule":{"key":key(),"vertices":[7,6,6,2],"condition":{"kind":"equal_distance"},"tolerance":decimal(1,6)}}),
            job[7].clone(),json!({"op":"fit_auto","budget":8,"parameters":vars}),
            json!({"op":"finish_asset","contract":"expected.json","path":"fitted.json","report":"proof.json"})]);
            let r = run(&d, &ops, true);
            assert_eq!(r[9]["iterations"][0]["joint_rank"], 1);
            assert_eq!(r[9]["iterations"][0]["constrained_rank"], 1);
            assert_eq!(
                r[9]["iterations"][0]["changes"].as_array().unwrap().len(),
                2
            );
            assert_eq!(r[10]["reload"]["constraints"]["square"], 0);
            assert_eq!(r[10]["verified"], true);
            let saved: Value =
                serde_json::from_slice(&fs::read(d.join("fitted.json")).unwrap()).unwrap();
            for i in [0, 1] {
                let raw = saved["parts"][0]["shape"]["size"][i]["$q128"]
                    .as_str()
                    .unwrap()
                    .parse::<num_bigint::BigInt>()
                    .unwrap();
                let one = num_bigint::BigInt::from(1) << 128usize;
                let error = raw * scale * 10i32 - &one;
                assert!(error.magnitude() * 10000u32 < *one.magnitude());
            }
            if swap {
                assert_eq!(reference.as_ref(), Some(&saved));
            } else {
                reference = Some(saved);
            }
        }
    }
}

#[test]
fn estimate_camera_two_families_and_degeneracy() {
    let d = fixture("axes");
    for (cx, cy, f) in [
        (160000, 120000, 320000),
        (129500, 81500, 280000),
        (211000, 139000, 89000),
    ] {
        let axis = |sign: i128| {
            let v = cx + sign * f;
            [-500, 125, 350].map(|m| {
                [cx - 20000, cx + 30000]
                    .map(|x| [decimal(x, 3), decimal(1000 * cy + m * (x - v), 6)])
            })
        };
        let job = json!({"op":"estimate_camera","principal_px":[decimal(cx,3),decimal(cy,3)],"families":[axis(1),axis(-1)]});
        let r = run(&d, &[job], true);
        let error = r[0]["focal_px"].scaled(100000000) - compare::Amount::from(f * 100000);
        assert!(error > -1 && error < 1);
        assert_eq!(r[0]["calibrated"], false);
    }
    let invalid = json!({"op":"estimate_camera","principal_px":[0,0],"families":[[[[1,2],[2,2]],[[0,4],[5,4]]],[[[0,3],[3,3]],[[1,4],[1,3]]]]});
    assert_eq!(run(&d, &[invalid], false)["code"], "unobservable_camera");
}
#[test]
fn alternative_forms_and_real_structure() {
    let d = fixture("choices");
    let j = example();
    let r = run(
        &d,
        &[json!({"op":"analyze_reference","id":"a","image":"fixture.png"})],
        true,
    );
    assert!(
        r[0]["analysis"]["structure_lines_px"]
            .as_array()
            .unwrap()
            .len()
            >= 4
    );
    let mut a = j[..4].to_vec();
    let extrusion = json!({"method":"extrude","thickness_mm":8});
    let cage = json!({"method":"control_cage","thickness_mm":8,"levels":2});
    a.push(
        json!({"op":"build_from_reference","outer":"body.outer","alternatives":[cage,extrusion]}),
    );
    let r = run(&d, &a, true);
    assert_eq!(r[4]["expanded"][0]["method"], "extrude");
    assert_eq!(r[4]["alternatives"].as_array().unwrap().len(), 2);
    a[4]["alternatives"][0] = json!({"method":"extrude","thickness_mm":12});
    assert_eq!(run(&d, &a, false)["code"], "shape_prior_required");
}
#[test]
fn certify_only_declared_skinned_morph_frame() {
    let d = fixture("pose");
    let mut j = example();
    j[2]["points_px"] = json!([[64, 50], [250, 50], [250, 188], [64, 188]]);
    j[4]["encoding"] = json!("mgb");
    j[12]["path"] = json!("verified.mgb");
    let mut start = j[..5].to_vec();
    start.push(json!({"op":"save","path":"base.mgb"}));
    let base = run(&d, &start, true);
    let bytes = fs::read(d.join("base.mgb")).unwrap();
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    let mut data = bytes[28 + n..].to_vec();
    let mut add = |src: Vec<u8>, count: usize, ty: &str, kind: u32| {
        let v = doc["bufferViews"].as_array().unwrap().len();
        let id = doc["accessors"].as_array().unwrap().len();
        doc["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":src.len()}));
        doc["accessors"]
            .as_array_mut()
            .unwrap()
            .push(json!({"bufferView":v,"componentType":kind,"type":ty,"count":count}));
        data.extend(src);
        id
    };
    let components = |v: Vec<i64>| v.into_iter().flat_map(component).collect::<Vec<_>>();
    let joints = add(vec![0; 32], 8, "VEC4", 5121);
    let weights = add(components([1000, 0, 0, 0].repeat(8)), 8, "VEC4", 0x4d51);
    let morph = add(components([1, 0, 0].repeat(8)), 8, "VEC3", 0x4d51);
    let input = add(components(vec![0, 1000]), 2, "SCALAR", 0x4d51);
    let output = add(components(vec![0, 0, 0, 2, 0, 0]), 2, "VEC3", 0x4d51);
    doc["accessors"][input]["min"] = json!([0]);
    doc["accessors"][input]["max"] = json!([1]);
    doc["nodes"][0]["skin"] = json!(0);
    doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"rootJoint"}));
    doc["scenes"][0]["nodes"] = json!([0, 1]);
    doc["skins"] = json!([{"joints":[1]}]);
    doc["animations"] = json!([{"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}],"samplers":[{"input":input,"output":output}]}]);
    doc["meshes"][0]["weights"] = json!([field(500)]);
    let prim = &mut doc["meshes"][0]["primitives"][0];
    prim["attributes"]["JOINTS_0"] = json!(joints);
    prim["attributes"]["WEIGHTS_0"] = json!(weights);
    prim["targets"] = json!([{"POSITION":morph}]);
    doc["buffers"][0]["byteLength"] = json!(data.len());
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for n in [1, 28 + header.len() + data.len(), header.len(), 0x4e4f534a] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(header);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(data);
    fs::write(d.join("source.mgb"), &out).unwrap();
    let b = &base[4]["mapping"]["body.outer"];
    let mut job = vec![json!({"op":"open","path":"source.mgb"})];
    j[2]["points_px"] = json!([[67, 50], [253, 50], [253, 188], [67, 188]]);
    j[7]["pose"] = json!({"animation":0,"time_s":decimal(5,1)});
    job.extend_from_slice(&j[..4]);
    job.push(json!({"op":"bind_curve","id":"body.outer","key":key(),"vertices":b["vertices"],"back":b["back"],"thickness_mm":12}));
    job.extend([j[7].clone(), j[8].clone(), j[12].clone()]);
    let r = run(&d, &job, true);
    assert_eq!(r[7]["status"], "pass");
    assert_eq!(r[8]["reload"]["pose"], j[7]["pose"]);
    assert_eq!(r[8]["before_save"], r[8]["reload"]);
    assert_eq!(fs::read(d.join("verified.mgb")).unwrap(), out);
    job[6]["path"] = json!("other.json");
    job[6]["pose"]["time_s"] = json!(0);
    job[8] = j[11].clone();
    job[7].as_object_mut().unwrap().remove("overlay");
    let e = run(&d, &job, false);
    assert_eq!(e["code"], "precision_unverified");
    assert!(e["details"]["max_lower_px"].scaled(10) > 19);
    job[6]["pose"]["time_s"] = json!(decimal(11, 1));
    assert_eq!(run(&d, &job, false)["code"], "invalid_studio");
}

#[test]
fn paths_follow_indexed_splits_and_reopen() {
    let d = fixture("paths");
    let mut a = example()[..5].to_vec();
    a[4]["bind"] = json!(false);
    a[4]["encoding"] = json!("mgb");
    let q = json!({"op":"path_query","id":"feature"});
    a.extend([
        json!({"op":"path_bind","id":"feature","transfer_mm":decimal(1,4),"sites":[
        {"kind":"face","key":key(),"face":0,"barycentric":[decimal(23,2),decimal(54,2),decimal(23,2)]},
        {"kind":"edge","key":key(),"edge":[0,1],"t":decimal(33,2)},
        {"kind":"vertex","key":key(),"vertex":4}]}),
        json!({"op":"mesh_edit","action":{"kind":"split_edge","edge":[0,1],"t":decimal(4,1)}}),
        q.clone(),
        json!({"op":"undo"}),
        q.clone(),
        json!({"op":"redo"}),
        q.clone(),
        json!({"op":"path_save","path":"feature.json"}),
        json!({"op":"save","path":"feature.mgb"}),
    ]);
    let r = run(&d, &a, true);
    assert_eq!(r[5], r[9]);
    assert_eq!(r[7], r[11]);
    assert!(
        r[6]["path_transfers"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["distance_mm"].scaled(10000) <= 1)
    );
    let delta = r[5]["length_mm"].scaled(10000) - r[7]["length_mm"].scaled(10000);
    assert!(delta > -3 && delta < 3);
    let open = json!({"op":"open","path":"feature.mgb"});
    let read = json!({"op":"path_load","path":"feature.json"});
    let b = run(&d, &[open.clone(), read.clone(), q], true);
    assert_eq!(b[2]["world_mm"], r[7]["world_mm"]);
    let mut doc: Value =
        serde_json::from_slice(&fs::read(d.join("feature.json")).unwrap()).unwrap();
    doc["model"] = json!("stale");
    fs::write(d.join("feature.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    assert_eq!(run(&d, &[open, read], false)["code"], "binding_invalid");
}

#[test]
fn profile_scale_contact_and_material_are_independent() {
    let d = fixture("quality-contract");
    let mut profile = vec![
        json!({"r":decimal(12,3),"y":decimal(-25,3)}),
        json!({"r":decimal(32,3),"y":decimal(-25,3)}),
    ];
    for i in 1..=24 {
        let y = decimal(-25 + i as i128 * 2, 3);
        // Exact sine of i quarter turns.
        let r = decimal(
            32 + 3 * (i % 2) as i128 * (1 - 2 * ((i / 2) % 2) as i128),
            3,
        );
        profile.push(json!({"r":r,"y":y}));
    }
    profile.extend([
        json!({"r":decimal(32,3),"y":decimal(25,3)}),
        json!({"r":decimal(12,3),"y":decimal(25,3)}),
    ]);
    let shape = json!({"type":"lathe","segments":80,"profile":profile});
    let spec = json!({"materials":[{"id":"coat","color":[190,190,199],"roughness":decimal(45,2)},{"id":"inlay","color":[119,83,53],"metallic":decimal(92,2),"roughness":decimal(22,2)}],
        "parts":[{"part_id":"a","material":"coat","shape":shape},{"part_id":"b","material":"inlay","shape":shape,"translate":[decimal(9,2),0,0]}]});
    fs::write(d.join("product.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
    let part = |name: &str| json!({"material":name,"size_mm":[70,50,70],"tolerance_mm":decimal(1,3),"roughness":[decimal(2,1),decimal(5,1)],"metallic":[0,1],"max_dihedral_deg":110,"min_vertices_per_m2":2000});
    let policy = json!({"kind":"assembly","parts":{"a":part("coat"),"b":part("inlay")},"gaps":[{"a":"a","b":"b","range_mm":[decimal(19999,3),decimal(20001,3)]}]});
    let check = |p: &Value, ok: bool| {
        fs::write(d.join("profile.json"), serde_json::to_vec(p).unwrap()).unwrap();
        let r = std::process::Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .args([
                "check",
                "product.json",
                "--geometry-only",
                "--profile",
                "profile.json",
            ])
            .current_dir(&d)
            .output()
            .unwrap();
        assert_eq!(
            r.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&r.stderr)
        );
        serde_json::from_slice::<Value>(if ok { &r.stdout } else { &r.stderr }).unwrap()
    };
    // The first corrugation is deliberately retained as the over-angle
    // control. Its opposing slopes are +/-3:2 (2 atan(1.5) > 110 degrees).
    let sharp = check(&policy, false);
    assert_eq!(sharp["error"]["code"], "profile_geometry_mismatch");
    assert!(sharp["error"]["details"]["max_dihedral_deg"].scaled(1) > 110);
    fs::write(
        d.join("over-angle.json"),
        serde_json::to_vec(&spec).unwrap(),
    )
    .unwrap();
    // Manufacture a separate rounder part with the same outer diameter,
    // length, bore, number of rings, evaluation rules and gap.
    let mut smooth = spec.clone();
    for part in smooth["parts"].as_array_mut().unwrap() {
        for (i, row) in part["shape"]["profile"].as_array_mut().unwrap()[1..=25]
            .iter_mut()
            .enumerate()
        {
            // cos((i+1)*pi/3)=cos(i*pi/3)-cos((i-1)*pi/3).
            let (_, twice) = (0..i).fold((1, 2), |(a, b), _| (b, b - a));
            row["r"] = decimal(340 + 5 * twice, 4);
        }
        part["shape"]["profile"][26]["r"] = json!(decimal(3475, 5));
    }
    fs::write(d.join("product.json"), serde_json::to_vec(&smooth).unwrap()).unwrap();
    let evidence = check(&policy, true);
    assert_eq!(
        evidence["quality_gate"]["profile"]["parts"]
            .as_object()
            .unwrap()
            .len(),
        2
    );
    for (ptr, value, code) in [
        (
            "/parts/a/size_mm/1",
            json!(500),
            "profile_geometry_mismatch",
        ),
        (
            "/parts/a/material",
            json!("inlay"),
            "profile_material_mismatch",
        ),
        (
            "/gaps/0/range_mm",
            json!([0, 1]),
            "profile_contact_mismatch",
        ),
        (
            "/parts/a/max_dihedral_deg",
            json!(30),
            "profile_geometry_mismatch",
        ),
        (
            "/parts/a/min_vertices_per_m2",
            json!(1000000000),
            "profile_geometry_mismatch",
        ),
    ] {
        let mut bad = policy.clone();
        *bad.pointer_mut(ptr).unwrap() = value;
        assert_eq!(check(&bad, false)["error"]["code"], code);
    }
    let mut omitted = policy;
    omitted["parts"].as_object_mut().unwrap().remove("b");
    assert_eq!(
        check(&omitted, false)["error"]["code"],
        "invalid_quality_profile"
    );
}

#[test]
fn neutral_balance_and_confidence_png() {
    let d = fixture("confidence");
    let mut png = png::Encoder::new(fs::File::create(d.join("tinted.png")).unwrap(), 33, 25);
    png.set_color(png::ColorType::Rgba);
    let mut pixels = [137, 111, 86, 255].repeat(33 * 25);
    pixels[..4].copy_from_slice(&[231, 1, 123, 0]);
    pixels[4..8].copy_from_slice(&[255; 4]);
    png.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    let mut j = example()[..2].to_vec();
    j[0]["image"] = json!("tinted.png");
    j.push(json!({"op":"material_from_reference","region_px":[2,2,18,20],"neutral":{"region_px":[2,2,18,20],"reflectance":decimal(18,2)},"confidence_path":"confidence.png"}));
    let r = run(&d, &j, true);
    let fill = &r[2]["graph"]["nodes"]["fill"]["srgb"];
    assert_eq!(fill, &json!([118, 118, 118]));
    let mut reader = png::Decoder::new(std::io::BufReader::new(
        fs::File::open(d.join("confidence.png")).unwrap(),
    ))
    .read_info()
    .unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    assert_eq!(info.bit_depth, png::BitDepth::Sixteen);
    assert_eq!(&data[..4], &[0; 4]);
    assert!(data[134] > 127);
    j[2]["neutral"]["region_px"] = json!([0, 0, 1, 1]);
    assert_eq!(run(&d, &j, false)["code"], "invalid_studio");
}

#[test]
fn paired_render_reveals_hidden_depth_and_brdf() {
    let d = fixture("held-out");
    let doc = json!({"studio_yaw_deg":12,"materials":[{"id":"paint","roughness":decimal(24,2),"color":[189,116,77]}],
        "parts":[{"part_id":"plate","material":"paint","shape":{"type":"box","size":[decimal(25,2),decimal(18,2),decimal(4,2)]}}]});
    fs::write(d.join("reference.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let frame = |name: &str, yaw: i32, holdout: bool| json!({"id":name,"holdout":holdout,"camera":[0,0,0,yaw,0],"span_m":decimal(4,1),"size":128,"light_yaw_deg":17,"passes":["shaded","part_id"]});
    let evaluate = |candidate: &Value, views: Value| {
        fs::write(
            d.join("candidate.json"),
            serde_json::to_vec(candidate).unwrap(),
        )
        .unwrap();
        fs::write(d.join("task.json"),serde_json::to_vec(&json!({"reference":"reference.json","candidate":"candidate.json","adapter":"hardware","views":views})).unwrap()).unwrap();
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&d)
            .args(["evaluate-pair", "task.json"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let mut c = doc.clone();
    c["parts"][0]["shape"]["size"][2] = json!(decimal(12, 2));
    let a = evaluate(
        &c,
        json!([frame("front", 0, false), frame("side", 90, true)]),
    );
    assert_eq!(a["views"][0]["passes"]["part_id"]["iou"], 1);
    assert!(a["views"][1]["passes"]["part_id"]["iou"].scaled(10) < 4);
    assert_eq!(a["views"][1]["holdout"], true);
    assert_eq!(a["verified"], false);
    let mut c = doc.clone();
    c["materials"][0]["color"] = json!([15, 107, 220]);
    let b = evaluate(&c, json!([frame("front", 0, false)]));
    assert_eq!(b["views"][0]["passes"]["part_id"]["wrong_id_pixels"], 0);
    assert!(b["views"][0]["passes"]["shaded"]["mean_abs_rgb8"].scaled(1) > 1);
    assert_eq!(b["space"]["plate"]["min_delta_mm"], json!([0, 0, 0]));
}
