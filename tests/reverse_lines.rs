mod alignment_support;
#[path = "exact/compare.rs"]
mod exact;
use alignment_support::*;
use exact::Measure;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn data(dir: &Path, file: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(file)).unwrap()).unwrap()
}
fn base() -> Vec<Value> {
    let mut job = example()[..5].to_vec();
    job[2]["points_px"] = json!([[40, 40], [280, 40], [280, 200], [40, 200]]);
    job[4]["bind"] = json!(false);
    job
}
fn reverse(name: &str) -> Value {
    json!({"op":"redline_reverse","reference":"front","source":"geometry","path":name})
}
fn compare(name: &str) -> Value {
    json!({"op":"redline_compare","reference":"front","model_lines":name,"limit_px":example()[7]["limit_px"]})
}
fn moved() -> Value {
    json!({"op":"move","motion":{"kind":"translate","delta_mm":[2,0,0]}})
}
#[test]
fn orthographic_independence_and_correction() {
    let dir = fixture("reverse");
    let mut job = base();
    job.extend([
        reverse("orig.json"),
        json!({"op":"redline_unlock","ids":["body.outer"]}),
        json!({"op":"redline_edit","id":"body.outer","edit":{"kind":"translate","delta_px":[1,0]}}),
        reverse("other.json"),
        moved(),
        reverse("moved.json"),
    ]);
    run(&dir, &job, true);
    let a = data(&dir, "orig.json");
    assert_eq!(a["automatic"], data(&dir, "other.json")["automatic"]);
    assert_ne!(a["automatic"], data(&dir, "moved.json")["automatic"]);
    assert_eq!(a["automatic"].as_array().unwrap().len(), 1);
    assert_eq!(a["automatic"][0]["closed"], true);
    let mut job = base();
    job.push(moved());
    job.push(compare("orig.json"));
    assert_eq!(run(&dir, &job, false)["code"], "stale_model_lines");
    job.pop();
    job.push(compare("moved.json"));
    let mut repair = compare("moved.json");
    repair["correction"] = json!({"op":"move","motion":{"kind":"translate","delta_mm":[-2,0,0]}});
    repair["redrawn"] = json!("fixed.json");
    job.push(repair);
    let r = run(&dir, &job, true);
    assert_eq!(r[6]["status"], "fail");
    let b = &r[6]["lines"][0]["blue_to_red"];
    assert!(b["lower_px"].scaled(100) >= 399 && b["upper_px"].scaled(100) <= 401);
    assert!(b["correction_px"][0].scaled(100) <= -399);
    assert_eq!(r[7]["status"], "pass");
    assert_eq!(r[7]["verified"], false);
}
#[test]
fn hole_missing_feature_occlusion_and_perspective() {
    let dir = fixture("hole-reverse");
    let mut job = base();
    job[2]["points_px"] = json!([
        [40, 40],
        [280, 40],
        [280, 120],
        [200, 120],
        [200, 200],
        [40, 200]
    ]);
    job[3]["ids"] = json!(["body.outer", "inner", "groove"]);
    job[4]["holes"] = json!(["inner"]);
    job.insert(3,json!({"op":"redline_draw","id":"inner","reference":"front","role":"hole","part":"body","closed":true,"required":true,"points_px":[[75,70],[99,70],[99,90],[75,90]]}));
    job.insert(4,json!({"op":"redline_draw","id":"groove","reference":"front","role":"seam","part":"body","closed":false,"required":true,"points_px":[[110,75],[150,75]]}));
    job.extend([reverse("hole.json"), compare("hole.json")]);
    assert_eq!(run(&dir, &job, true)[8]["missing"], json!(["groove"]));
    job[6]["holes"] = json!([]);
    job[7] = reverse("filled.json");
    job[8] = compare("filled.json");
    assert_eq!(
        run(&dir, &job, true)[8]["missing"],
        json!(["groove", "inner"])
    );
    job.truncate(7);
    job.extend([json!({"op":"redline_draw","reference":"front","id":"tab","role":"outer","part":"tab","closed":true,"required":true,"points_px":[[130,10],[150,10],[150,210],[130,210]]}),json!({"op":"redline_lock","ids":["tab"]}),json!({"op":"blockout","method":"extrude","part":"tab","outer":"tab","thickness_mm":2,"center_mm":-15,"bind":false}),json!({"op":"redline_unlock","ids":["tab"]}),reverse("split.json"),compare("split.json")]);
    let a = run(&dir, &job, true);
    assert!(!a[12]["extra"].as_array().unwrap().is_empty());
    let split = data(&dir, "split.json");
    assert!(
        split["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v["part"] == "body" && v["closed"] == false)
            .count()
            >= 2
    );
    let mut job = base();
    let mut cam = job[1].clone();
    cam["camera"]["yaw_deg"] = json!(18);
    cam["camera"]["lens"] = json!({"kind":"perspective","distance_mm":350,"focal_px":640});
    job.extend([cam, reverse("perspective.json")]);
    run(&dir, &job, true);
    assert!(
        data(&dir, "perspective.json")["lines"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["role"] == "crease")
    );
}
#[test]
fn edit_empty_stale_and_mcp() {
    let dir = fixture("blue");
    let mut job = base();
    job.push(reverse("a.json"));
    run(&dir, &job, true);
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("mcp")
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    job[5] = reverse("rpc.json");
    writeln!(child.stdin.take().unwrap(),"{}",json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"studio","arguments":{"commands":job}}})).unwrap();
    let reply = child.wait_with_output().unwrap();
    assert!(reply.status.success());
    assert_eq!(data(&dir, "a.json"), data(&dir, "rpc.json"));
    job[5] = reverse("repeat.json");
    job[5]["overlay"] = json!("same.png");
    job[5]["clay"] = json!("same.png");
    run(&dir, &job, false);
    assert!(!dir.join("same.png").exists());
    job[5] = json!({"op":"move","motion":{"kind":"translate","delta_mm":[300,0,0]}});
    job.extend([reverse("empty.json"), compare("empty.json")]);
    assert_eq!(run(&dir, &job, true)[7]["status"], "inconclusive");
    let mut job = base();
    let mut cam = job[1].clone();
    cam["camera"]["principal_px"] = json!([159, 120]);
    job.extend([cam, compare("a.json")]);
    assert_eq!(run(&dir, &job, false)["code"], "stale_model_lines");
}
#[cfg(feature = "hardware-tests")]
#[test]
fn hardware_reverse_clay() {
    let dir = fixture("blue-hardware");
    let mut job: Vec<Value> =
        serde_json::from_str(include_str!("../acceptance/reverse.json")).unwrap();
    let mut other = job[8].clone();
    other["tile_px"] = json!(1024);
    other["path"] = json!("large.json");
    for key in ["overlay", "svg", "clay"] {
        other.as_object_mut().unwrap().remove(key);
    }
    job.push(other);
    job.push(json!({"op":"redline_reverse","source":"manual","reference":"front","adapter":"hardware","path":"edit.json","model_lines":"large.json","edits":[{"kind":"draw","id":"manual","key":{"node":0,"primitive":0},"role":"seam","points_px":[[120,110],[140,130]],"closed":false},{"kind":"replace","id":"manual","start":0,"end":1,"points_px":[[112,106]]},{"kind":"undo"}]}));
    let r = run(&dir, &job, true);
    let doc = data(&dir, "model-lines.json");
    assert_eq!(doc["render"]["adapter"]["actual"], "hardware");
    assert_eq!(doc["automatic"], data(&dir, "large.json")["automatic"]);
    assert_eq!(data(&dir, "edit.json")["automatic"], doc["automatic"]);
    let diff = data(&dir, "diff.json");
    assert_eq!(diff["status"], "fail");
    assert!(diff["max_upper_px"].scaled(10) <= 45 && diff["max_lower_px"].scaled(10) >= 35);
    assert_eq!(r[9]["verified"], false);
    println!(
        "{} {} px {}",
        dir.display(),
        diff["max_upper_px"],
        doc["render"]["adapter"]
    );
}

#[test]
fn internal_groove_and_swapped_image() {
    let dir = fixture("groove");
    let alternate = draw("alternate", |x, y| x > y);
    fs::copy(alternate.join("fixture.png"), dir.join("other.png")).unwrap();
    let mut doc:Value=serde_json::from_str(r#"{"materials":[{"id":"clay","color":[90,80,70],"roughness":0.4}],"parts":[{"part_id":"plate","material":"clay","shape":{"type":"extrude","height":0.06,"points":[[-0.05,-0.003],[0.05,-0.003],[0.05,0.003],[0.003,0.003],[0,0],[-0.003,0.003],[-0.05,0.003]]}}]}"#).unwrap();
    fs::write(dir.join("grooved.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    doc["parts"][0]["shape"] =
        serde_json::from_str(r#"{"type":"box","size":[0.1,0.06,0.006]}"#).unwrap();
    fs::write(dir.join("flat.json"), serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut job = vec![json!({"op":"native_open","path":"grooved.json"})];
    job.extend_from_slice(&example()[..2]);
    job.extend([json!({"op":"redline_draw","id":"ridge","role":"seam","part":"plate","reference":"front","closed":false,"required":true,"points_px":[[160,60],[160,180]]}),
        json!({"op":"redline_lock","ids":["ridge"]}), reverse("features.json"),compare("features.json")]);
    let result = run(&dir, &job, true);
    assert_eq!(result[6]["lines"][0]["status"], "pass");
    let features = data(&dir, "features.json");
    assert_eq!(
        features["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["role"] == "crease")
            .count(),
        3
    );
    let mut other = job[..3].to_vec();
    other[1]["image"] = json!("other.png");
    other.push(reverse("independent.json"));
    run(&dir, &other, true);
    assert_eq!(
        features["automatic"],
        data(&dir, "independent.json")["automatic"]
    );
    job[0]["path"] = json!("flat.json");
    job[5] = reverse("flat-lines.json");
    job[6] = compare("flat-lines.json");
    let result = run(&dir, &job, true);
    assert_eq!(result[6]["missing"], json!(["ridge"]));
}

// Keep the source vertices and face buffer from Mandrel's own blockout.
// The two analytic joint palettes are I and T(15) Rz T(-15), in mm.
// Right-hand vertices blend them equally. Both inherit root translation.
#[cfg(feature = "hardware-tests")]
fn rigged_plate(dir: &Path) {
    let mut src = base();
    src[2]["points_px"] = json!([[100, 90], [220, 90], [220, 150], [100, 150]]);
    src.push(json!({"op":"save","path":"stock.mgb"}));
    run(dir, &src, true);
    let input = fs::read(dir.join("stock.mgb")).unwrap();
    let end = 20 + u32::from_le_bytes(input[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&input[20..end]).unwrap();
    let mut bin = input[end + 8..].to_vec();
    let fixed = |v: i64, d: i64| {
        let x = (num_bigint::BigInt::from(v) << 128usize) / d;
        let mut bytes = x.to_signed_bytes_le();
        bytes.resize(32, if v < 0 { 255 } else { 0 });
        bytes
    };
    let mut weights = vec![];
    for i in 0..8 {
        let right = bin[i * 96 + 31] & 128 == 0;
        for w in if right { [1, 1, 0, 0] } else { [2, 0, 0, 0] } {
            weights.extend(fixed(w, 2))
        }
    }
    let mut append = |bytes: Vec<u8>, kind: &str, count: usize, ty: u32| {
        let index = doc["bufferViews"].as_array().unwrap().len();
        doc["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":bytes.len()}));
        bin.extend(bytes);
        let acc = doc["accessors"].as_array_mut().unwrap();
        acc.push(json!({"bufferView":index,"componentType":ty,"type":kind,"count":count}));
        acc.len() - 1
    };
    let joints = append([0, 1, 0, 0].repeat(8), "VEC4", 8, 5121);
    let w = append(weights, "VEC4", 8, 0x4d51);
    let mut matrices = vec![];
    for j in 0..32 {
        matrices.extend(if j == 28 {
            fixed(-15, 1000)
        } else {
            fixed(i64::from(j % 16 % 5 == 0), 1)
        })
    }
    let ibm = append(matrices, "MAT4", 2, 0x4d51);
    let times = append([fixed(0, 1), fixed(1, 1)].concat(), "SCALAR", 2, 0x4d51);
    let slide = append(
        [0, 0, 0, 4, 0, 0]
            .into_iter()
            .flat_map(|v| fixed(v, 1000))
            .collect(),
        "VEC3",
        2,
        0x4d51,
    );
    // Unit quaternion for a quarter turn, with equal z and w.
    let mut half = (num_bigint::BigUint::from(1u8) << 255usize)
        .sqrt()
        .to_bytes_le();
    half.resize(32, 0);
    let rotation = append(
        [
            fixed(0, 1),
            fixed(0, 1),
            fixed(0, 1),
            fixed(1, 1),
            fixed(0, 1),
            fixed(0, 1),
            half.clone(),
            half,
        ]
        .concat(),
        "VEC4",
        2,
        0x4d51,
    );
    let attrs = &mut doc["meshes"][0]["primitives"][0]["attributes"];
    attrs["JOINTS_0"] = json!(joints);
    attrs["WEIGHTS_0"] = json!(w);
    let pivot = num_bigint::BigInt::from_signed_bytes_le(&fixed(15, 1000)).to_string();
    doc["nodes"][0]["skin"] = json!(0);
    doc["nodes"].as_array_mut().unwrap().extend([
        json!({"name":"root","children":[2]}),
        json!({"name":"hinge","translation":[{"$q128":pivot},0,0]}),
    ]);
    doc["skins"] = json!([{"joints":[1,2],"skeleton":1,"inverseBindMatrices":ibm}]);
    doc["scenes"][0]["nodes"] = json!([0, 1]);
    doc["animations"] = json!([{"samplers":[{"input":times,"output":slide},{"input":times,"output":rotation}],"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}},{"sampler":1,"target":{"node":2,"path":"rotation"}}]}]);
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let mut header = serde_json::to_vec(&doc).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut file = b"MGB\0".to_vec();
    for n in [1, 28 + header.len() + bin.len(), header.len(), 0x4e4f534a] {
        file.extend((n as u32).to_le_bytes())
    }
    file.extend(header);
    file.extend((bin.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(bin);
    fs::write(dir.join("animated.mgb"), file).unwrap();
}
#[cfg(feature = "hardware-tests")]
#[test]
fn hardware_skeletal_pose() {
    let dir = draw("skin-proof", |x, y| {
        (800..1760).contains(&x) && (720..1200).contains(&y)
    });
    rigged_plate(&dir);
    let mut start = vec![json!({"op":"open","path":"animated.mgb"})];
    start.extend_from_slice(&example()[..2]);
    let mut job = start.clone();
    for (i, points) in [
        json!([[100, 90], [220, 90], [220, 150], [100, 150]]),
        json!([[108, 90], [198, 90], [228, 120], [108, 150]]),
    ]
    .into_iter()
    .enumerate()
    {
        if i != 0 {
            job.extend_from_slice(&example()[..2])
        }
        let mut red = base()[2].clone();
        red["points_px"] = points;
        job.extend([
            red,
            base()[3].clone(),
            json!({"op":"redline_query","overlay":format!("red-{i}.png")}),
        ]);
        let pose = json!({"animation":0,"time_s":i});
        for source in ["geometry", "clay"] {
            let stem = format!("{source}-{i}");
            let mut command = json!({"op":"redline_reverse","reference":"front","source":source,"pose":pose,"path":format!("{stem}.json"),"overlay":format!("{stem}.png")});
            if source == "clay" {
                command["adapter"] = json!("hardware");
                command["supersample"] = json!(4);
                command["tile_px"] = json!(512);
                command["clay"] = json!(format!("clean-{i}.png"));
            }
            job.extend([command,json!({"op":"redline_compare","reference":"front","model_lines":format!("{stem}.json"),"pose":pose,"limit_px":example()[7]["limit_px"],"report":format!("diff-{stem}.json"),"overlay":format!("compare-{stem}.png"),"heatmap":format!("heat-{stem}.png")})]);
        }
    }
    let mut mid=serde_json::from_str::<Value>(r#"{"op":"redline_reverse","source":"clay","reference":"front","pose":{"animation":0,"time_s":0.5},"supersample":4,"adapter":"hardware","path":"mid.json","clay":"clean-mid.png"}"#).unwrap();
    job.push(mid.clone());
    mid["path"] = json!("repeat.json");
    mid["tile_px"] = json!(512);
    mid["clay"] = json!("repeat.png");
    job.push(mid);
    job.push(json!({"op":"save","path":"reload.mgb"}));
    fs::write(
        dir.join("poses.json"),
        serde_json::to_vec_pretty(&job).unwrap(),
    )
    .unwrap();
    run(&dir, &job, true);
    for i in 0..2 {
        let clay = data(&dir, &format!("clay-{i}.json"));
        assert_eq!(clay["render"]["adapter"]["actual"], "hardware");
        let g = data(&dir, &format!("diff-geometry-{i}.json"));
        let c = data(&dir, &format!("diff-clay-{i}.json"));
        assert_eq!(g["status"], "pass");
        assert!(g["max_upper_px"].scaled(100) <= 1);
        assert_eq!(c["status"], "pass");
        assert!(c["max_upper_px"].scaled(2) <= 1);
        assert_eq!(c["verified"], false);
    }
    let mid = data(&dir, "mid.json");
    assert_eq!(mid["automatic"], data(&dir, "repeat.json")["automatic"]);
    assert_ne!(mid["model"], data(&dir, "clay-0.json")["model"]);
    assert_ne!(mid["model"], data(&dir, "clay-1.json")["model"]);
    start.push(json!({"op":"redline_compare","reference":"front","model_lines":"clay-0.json","pose":{"animation":0,"time_s":1},"limit_px":1}));
    let error = run(&dir, &start, false);
    assert_eq!(error["code"], "stale_model_lines");
    fs::write(
        dir.join("stale.json"),
        serde_json::to_vec_pretty(&error).unwrap(),
    )
    .unwrap();
    start[0]["path"] = json!("reload.mgb");
    start[3] = json!({"op":"redline_reverse","reference":"front","source":"clay","pose":{"animation":0,"time_s":1},"path":"reload.json","supersample":4,"adapter":"hardware"});
    run(&dir, &start, true);
    assert_eq!(
        data(&dir, "reload.json")["automatic"],
        data(&dir, "clay-1.json")["automatic"]
    );
}
