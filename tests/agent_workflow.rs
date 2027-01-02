mod alignment_support;
use alignment_support::{fixture, run};
#[path = "exact/compare.rs"]
mod compare;
mod exact;
use compare::Measure;
use exact::decimal;
fn example() -> Vec<Value> {
    let mut job = alignment_support::example();
    job[4]["encoding"] = json!("mgb");
    job[12]["path"] = json!("verified.mgb");
    job
}
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
};

#[test]
fn rms_policy_and_bounds() {
    let dir = fixture("rms");
    let mut commands = example();
    commands[2]["points_px"] = json!([[70, 50], [220, 50], [220, 180], [70, 180]]);
    commands[6]["motion"]["delta_mm"] = json!([decimal(1875, 4), 0, 0]);
    let mut job = commands[..8].to_vec();
    let mut solve = commands[9].clone();
    job.push(solve.clone());
    solve["spec"]["optimize_rms"] = json!(true);
    solve["spec"]["max_iterations"] = json!(0);
    job.push(solve.clone());
    solve["spec"]["max_iterations"] = json!(20);
    job.push(solve.clone());
    let r = run(&dir, &job, true);
    assert_eq!(r[8]["iterations"], json!([]));
    assert_eq!(r[8]["rms_status"], "unmet");
    assert_eq!(r[9]["stop"], "budget");
    assert_eq!(r[9]["after"], r[8]["after"]);
    assert_eq!(r[10]["stop"], "target_met");
    assert!(r[10]["before"]["rms_px"].scaled(5) > 1);
    assert!(r[10]["after"]["max_upper_px"].scaled(10000) < 1);
    assert_eq!(r[10]["iterations"].as_array().unwrap().len(), 1);
    for value in [json!(decimal(-1, 2)), Value::Null] {
        solve["spec"]["target_rms_px"] = value;
        let mut bad = job[..7].to_vec();
        let mut freeze = commands[7].clone();
        freeze["path"] = json!("bad.json");
        bad.extend([freeze, solve.clone()]);
        assert_eq!(run(&dir, &bad, false)["code"], "invalid_studio");
        assert!(!dir.join("bad.json").exists());
    }
}
fn rgba(path: &Path, w: u32, h: u32, bits: u8, hidden: u8) {
    let mut pixels = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let a = if (w / 4..3 * w / 4).contains(&x) && (h / 4..3 * h / 4).contains(&y) {
                if x == w / 4 { 128 } else { 255 }
            } else {
                0
            };
            for v in if a == 0 {
                [hidden, 0, hidden, 0]
            } else {
                [126, 191, 34, a]
            } {
                pixels.push(v);
                if bits == 16 {
                    pixels.push(v);
                }
            }
        }
    }
    let mut enc = png::Encoder::new(fs::File::create(path).unwrap(), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(if bits == 16 {
        png::BitDepth::Sixteen
    } else {
        png::BitDepth::Eight
    });
    enc.write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}
#[test]
fn hidden_rgb_does_not_move_trace() {
    let dir = fixture("alpha");
    let mut job = example()[..3].to_vec();
    job[2]["op"] = json!("redline_trace");
    job[2]["search_px"] = json!(5);
    job[2]["points_px"] = json!([[80, 60], [240, 60], [240, 180], [80, 180]]);
    let mut results = vec![];
    for (bits, hidden) in [(8, 0), (8, 255), (16, 17), (16, 243)] {
        let name = format!("input-{bits}-{hidden}.png");
        rgba(&dir.join(&name), 320, 240, bits, hidden);
        job[0]["image"] = json!(name);
        results.push(run(&dir, &job, true));
    }
    for pair in results.windows(2) {
        assert_ne!(
            pair[0][0]["reference"]["fingerprint"],
            pair[1][0]["reference"]["fingerprint"]
        );
        assert_eq!(pair[0][2], pair[1][2]);
    }
    let p = &results[0][2]["line"]["points_px"];
    assert!(p[0][0].scaled(100) > 8049 && p[0][0].scaled(100) < 8051);
    assert!(p[1][0].scaled(100) > 23999 && p[1][0].scaled(100) < 24001);
}
#[test]
fn original_pixel_tiles_and_budget() {
    for (w, h) in [(4095, 123), (4096, 123), (4097, 123), (6000, 2000)] {
        let dir = fixture("large");
        rgba(&dir.join("fixture.png"), w, h, 8, 0);
        let mut j = example();
        j[1]["camera"]["principal_px"] = json!([w / 2, h / 2]);
        j[2]["points_px"] = json!([[10, 13], [w - 10, 13], [w - 10, h - 11], [10, h - 11]]);
        let mut commands = j[..5].to_vec();
        commands.extend([j[7].clone(), j[11].clone(), j[12].clone()]);
        let r = run(&dir, &commands, true);
        let frame = &r[7]["reload"]["render"];
        assert_eq!(frame["raster"]["samples"], w * h);
        assert_eq!(frame["coverage"], (w - 20) * (h - 24));
        assert_eq!(frame["raster"]["mismatches"], 0);
        assert_eq!(frame["iou"], 1);
        assert_eq!(
            frame["plane_fingerprints"],
            r[6]["render"]["plane_fingerprints"]
        );
        assert!(frame["overlap_samples"].as_u64().unwrap() > 0);
        if w * h * 8 * 8 > 67_108_864 {
            j[7]["path"] = json!("reject.json");
            j[10]["supersample"] = json!(8);
            let mut too_big = j[..5].to_vec();
            too_big.extend([j[7].clone(), j[10].clone()]);
            let e = run(&dir, &too_big, false);
            assert_eq!(e["code"], "alignment_budget_exhausted");
            assert_eq!(e["details"]["samples"], w * h * 64);
            assert!(!dir.join("after.png").exists());
        }
    }
}
#[test]
fn negotiated_feedback_and_replay() {
    let dir = fixture("negotiation");
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut call = |name: &str, a: Value, opts: Value, fail: bool| {
        writeln!(input,"{}",json!({"jsonrpc":"2.0","method":"tools/call","id":7,"params":{"name":name,"arguments":a,"_meta":{"mandrel":opts}}})).unwrap();
        let mut line = String::new();
        output.read_line(&mut line).unwrap();
        let r: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(r["result"]["isError"], fail, "{r}");
        r["result"]["structuredContent"].clone()
    };
    let config = call(
        "configure",
        json!({"transport":"structured"}),
        json!({}),
        false,
    );
    assert_eq!(config["rev"], 0);
    let scene = json!({"materials":[{"id":"gray","color":[111,122,133]}],"parts":[{"part_id":"body","material":"gray","shape":{"type":"box","size":[1,2,3]}}]});
    let opened = call(
        "new",
        json!({"path":"fresh.json","project":scene}),
        json!({}),
        false,
    );
    let ref_id = &opened["details"];
    let page = call(
        "details",
        json!({"reference":ref_id,"pointer":"/parts","part_id":"body","fields":["part_id","triangles"],"top_k":1}),
        json!({}),
        false,
    );
    assert_eq!(page["items"], json!([{"part_id":"body","triangles":12}]));
    let command =
        json!({"scope":"part","id":"body","field":"translate","value":[decimal(75,2),0,0]});
    let edited = call(
        "scene_edit",
        command.clone(),
        json!({"sequence":1,"since_rev":1}),
        false,
    );
    assert_eq!(edited["rev"], 2);
    assert_eq!(
        call("scene_edit", command, json!({"sequence":1}), true)["error"]["code"],
        "duplicate_submission"
    );
    assert_eq!(
        call("details", json!({"reference":ref_id}), json!({}), true)["error"]["message"],
        "different_revision"
    );
    let before = call("inspect", json!({}), json!({"mode":"full"}), false);
    let failure = call(
        "scene_edit",
        json!({"scope":"part","id":"body","field":"shape","value":{}}),
        json!({}),
        true,
    );
    assert_eq!(failure["rolled_back"], true);
    assert_eq!(
        call("inspect", json!({}), json!({"mode":"full"}), false),
        before
    );
    let after = call("inspect", json!({}), json!({"mode":"detail"}), false);
    assert_eq!(after["total"], edited["total"]);
    assert_eq!(
        call(
            "details",
            json!({"reference":after["details"]}),
            json!({}),
            false
        ),
        before
    );
    let saved = call("save", json!({}), json!({"sequence":2}), false);
    assert!(saved["path"].is_string());
    assert_eq!(
        call("save", json!({}), json!({"sequence":2}), true)["error"]["code"],
        "duplicate_submission"
    );
    call("undo", json!({}), json!({}), false);
    assert_eq!(
        call(
            "load",
            json!({"path":"fresh.json"}),
            json!({"mode":"full"}),
            false
        ),
        before
    );
    let commands = example();
    let selected = call(
        "studio",
        json!({"commands":commands}),
        json!({"last":true}),
        false,
    );
    let last = &selected["results"][0]["result"];
    assert_eq!(last["reload_status"], "pass");
    assert_eq!(last["model_to_image"], "unverified");
    assert_eq!(last["verified"], true);
    drop(input);
    assert!(child.wait().unwrap().success());
}

#[test]
fn grouped_tasks_replay_and_refusal() {
    let dir = fixture("tasks");
    rgba(&dir.join("reference.png"), 320, 240, 16, 212);
    let j = example();
    let mut commands = vec![
        json!({"op":"analyze_reference","id":"front","image":"reference.png","camera":j[1]["camera"]}),
        json!({"op":"material_from_reference","region_px":[100,70,70,100],"roughness":decimal(57,2)}),
        j[2].clone(),
        json!({"op":"redline_lock","ids":[{"$step":2,"pointer":"/id"}]}),
        json!({"op":"build_from_reference","encoding":"mgb","outer":"body.outer","thickness_mm":4}),
        json!({"op":"modify_region","spec":{"mode":"part","key":{"$step":4,"pointer":"/key"},"name":"surface"}}),
        j[6].clone(),
        j[7].clone(),
        json!({"op":"refine_region","name":"surface","budget":20,"max_step_px":2}),
        json!({"op":"fit_auto","budget":3,"target_rms_px":decimal(2,1)}),
        json!({"op":"review_auto","directory":".","size":128,"adapter":"hardware","focus":{"node":0,"primitive":0}}),
        json!({"op":"preflight"}),
        json!({"op":"session_save","path":"replay.json"}),
    ];
    let result = run(&dir, &commands, true);
    assert_eq!(result[0]["analysis"]["foreground_pixels"], 160 * 120);
    assert_eq!(result[0]["analysis"]["loops"][0]["role"], "outer");
    assert_eq!(result[0]["analysis"]["loops"][0]["area_px2"], 19200);
    assert_eq!(
        result[1]["graph"]["nodes"]["fill"]["srgb"],
        json!([126, 191, 34])
    );
    assert_eq!(result[4]["back"], "inferred");
    assert_eq!(result[8]["after"]["status"], "pass");
    assert_eq!(result[9]["rms_status"], "met");
    assert_eq!(result[10]["views"].as_array().unwrap().len(), 4);
    for view in result[10]["views"].as_array().unwrap() {
        assert!(view["coverage"].as_u64().unwrap() > 0);
        assert!(dir.join(view["sheet"].as_str().unwrap()).is_file());
    }
    assert_eq!(result[11]["blockers"], json!([]));
    let resume = json!({"op":"session_load","path":"replay.json"});
    let mut finish = json!({"op":"finish_asset","path":"draft.mgb","require_textures":true});
    assert_eq!(
        run(&dir, &[resume.clone(), finish.clone()], false)["code"],
        "textures_required"
    );
    assert!(!dir.join("draft.mgb").exists());
    finish["require_textures"] = json!(false);
    let draft = run(&dir, &[resume.clone(), finish], true);
    assert_eq!(draft[1]["verified"], false);
    let verified = run(
        &dir,
        &[
            resume,
            json!({"op":"finish_asset","path":"final.mgb","contract":"expected.json","report":"proof.json"}),
        ],
        true,
    );
    assert_eq!(verified[1]["reload_status"], "pass");
    assert_eq!(
        fs::read(dir.join("draft.mgb")).unwrap(),
        fs::read(dir.join("final.mgb")).unwrap()
    );
    commands.truncate(5);
    commands[4].as_object_mut().unwrap().remove("thickness_mm");
    assert_eq!(run(&dir, &commands, false)["code"], "shape_prior_required");
    commands[1]["region_px"] = json!([318, 1, 3, 2]);
    assert_eq!(run(&dir, &commands, false)["code"], "invalid_studio");
}
#[test]
fn repair_auto_checks_action_and_ambiguity() {
    let dir = fixture("trial");
    let mut a = example()[..5].to_vec();
    a[4]["bind"] = json!(false);
    a.extend([
        json!({"op":"query","key":{"node":0,"primitive":0},"faces":[0]}),
        json!({"op":"mesh_edit","action":{"kind":"delete_faces","faces":[0]}}),
        json!({"op":"repair_auto","defect":"boundary","candidates":[{"kind":"fill","ring":{"$step":5,"pointer":"/faces/0"}}]}),
        json!({"op":"inspect_defects","key":{"node":0,"primitive":0}})
    ]);
    let result = run(&dir, &a, true);
    assert_eq!(result[7]["remaining"], 0);
    assert_eq!(result[8]["boundary"], json!([]));
    let ring = result[5]["faces"]["0"].clone();
    a[7]["candidates"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"add_face","vertices":ring}));
    assert_eq!(run(&dir, &a, false)["code"], "ambiguous_repair");
    a[7]["candidates"] = json!([{"kind":"fill","ring":[999,1000,1001]}]);
    assert_eq!(run(&dir, &a, false)["code"], "repair_failed");
}
#[test]
fn small_tiles_and_odd_seams() {
    let dir = fixture("partition");
    let j = example();
    let mut commands = j[..5].to_vec();
    commands.extend([j[7].clone(), j[10].clone()]);
    for side in [32, 73, 137] {
        let mut op = j[10].clone();
        for field in ["sheet", "overlay", "heatmap"] {
            op[field] = json!(format!("{side}-{field}.png"));
        }
        op["tile_px"] = json!(side);
        commands.push(op);
    }
    let r = run(&dir, &commands, true);
    for i in 7..10 {
        for k in ["coverage", "iou", "raster", "plane_fingerprints"] {
            assert_eq!(r[6]["render"][k], r[i]["render"][k], "{k}");
        }
    }
}

fn write_mgb(dir: &Path, file: &str, mut doc: Value, mut bin: Vec<u8>) {
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    bin.resize(bin.len().next_multiple_of(4), 0);
    let mut json = serde_json::to_vec(&doc).unwrap();
    json.resize(json.len().next_multiple_of(4), b' ');
    let mut out = b"MGB\0".to_vec();
    for n in [1, 28 + json.len() + bin.len(), json.len(), 0x4e4f534a] {
        out.extend((n as u32).to_le_bytes());
    }
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    fs::write(dir.join(file), out).unwrap();
}
#[test]
fn opaque_embedded_reload_and_reject_transparency() {
    let dir = fixture("embedded");
    let j = example();
    let mut make = j[..5].to_vec();
    make.push(json!({"op":"save","path":"original.mgb"}));
    let base = run(&dir, &make, true);
    let bytes = fs::read(dir.join("original.mgb")).unwrap();
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    assert_eq!(doc["asset"]["generator"], "Mandrel");
    doc["asset"]["generator"] = json!("Original author");
    let mut bin = bytes[28 + n..].to_vec();
    let views = doc["bufferViews"].as_array_mut().unwrap();
    let uv = views.len();
    views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":8*2*32}));
    for k in 0..8 {
        for raw in [
            num_bigint::BigInt::from(k) << 125usize,
            num_bigint::BigInt::from(k * k) << 122usize,
        ] {
            let mut bytes = raw.to_signed_bytes_le();
            bytes.resize(32, 0);
            bin.extend(bytes);
        }
    }
    let png = fs::read(dir.join("fixture.png")).unwrap();
    views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}));
    bin.extend(png);
    let a = doc["accessors"].as_array().unwrap().len();
    doc["accessors"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bufferView":uv,"componentType":0x4d51,"type":"VEC2","count":8}));
    doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(a);
    doc["meshes"][0]["primitives"][0]["material"] = json!(0);
    doc["images"] = json!([{"bufferView":uv+1,"mimeType":"image/png"}]);
    doc["textures"] = json!([{"source":0}]);
    doc["materials"] = json!([{"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}]);
    write_mgb(&dir, "opaque.mgb", doc.clone(), bin.clone());
    let binding = &base[4]["mapping"]["body.outer"];
    let mut job = vec![json!({"op":"open","path":"opaque.mgb"})];
    job.extend_from_slice(&j[..4]);
    job.extend([json!({"op":"bind_curve","id":"body.outer","key":binding["key"],"vertices":binding["vertices"],"back":binding["back"],"thickness_mm":12}),
        j[5].clone(),j[6].clone(),j[7].clone(),j[9].clone(),
        json!({"op":"finish_asset","path":"output.mgb","contract":"expected.json","report":"proof.json","require_textures":true})]);
    let r = run(&dir, &job, true);
    assert_eq!(r[10]["verified"], true);
    let out = fs::read(dir.join("output.mgb")).unwrap();
    let header = u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
    let actual: Value = serde_json::from_slice(&out[20..20 + header]).unwrap();
    assert_eq!(actual["asset"], doc["asset"]);
    assert_eq!(&out[28 + header..28 + header + bin.len()], &bin);
    let mut changed = actual;
    changed["materials"][0]["pbrMetallicRoughness"]["metallicFactor"] =
        json!({"$q128":(((num_bigint::BigInt::from(17)<<128usize)+50i32)/100i32).to_string()});
    write_mgb(&dir, "swapped.mgb", changed, out[28 + header..].to_vec());
    let tamper = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .args(["check-alignment", "expected.json", "swapped.mgb"])
        .output()
        .unwrap();
    assert!(!tamper.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&tamper.stderr).unwrap()["error"]["code"],
        "post_save_mismatch"
    );
    doc["materials"][0]["alphaMode"] = json!("BLEND");
    write_mgb(&dir, "blend.mgb", doc, bin);
    job[0]["path"] = json!("blend.mgb");
    job[8]["path"] = json!("blend.json");
    job[10]["contract"] = json!("blend.json");
    let error = run(&dir, &job, false);
    assert_eq!(error["code"], "precision_unverified");
    assert!(
        error["details"]["blockers"][0]
            .as_str()
            .unwrap()
            .contains("/materials/0")
    );
    job.truncate(8);
    job.push(json!({"op":"save","path":"ordinary.mgb"}));
    assert_eq!(run(&dir, &job, true)[8]["verified"], false);
}
#[test]
fn randomized_long_edit_replay() {
    let dir = fixture("long");
    let mut commands = example()[..6].to_vec();
    let mut seed = 51749u32;
    for i in 0..96 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let max = i128::from(u32::MAX);
        let numerator = (2 * i128::from(seed) - max) * 10i128.pow(26);
        let dx = (numerator + numerator.signum() * 40 * max) / (80 * max);
        commands.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[decimal(dx,26),decimal(-dx,26),0]}}));
        if i % 9 == 0 {
            commands.extend([json!({"op":"undo"}), json!({"op":"redo"})]);
        }
    }
    let query = json!({"op":"query","key":{"node":0,"primitive":0},"vertices":[0,1,2,3,4,5,6,7]});
    commands.extend([
        query.clone(),
        json!({"op":"session_save","path":"history.json"}),
    ]);
    let old = run(&dir, &commands, true);
    let new = run(
        &dir,
        &[json!({"op":"session_load","path":"history.json"}), query],
        true,
    );
    assert_eq!(new[1], old[commands.len() - 2]);
}

#[test]
fn replay_requires_original_start_and_each_revision() {
    let dir = fixture("resume");
    let j = example();
    let mut commands = j[..8].to_vec();
    commands.push(json!({"op":"fit_auto","budget":2,"max_step_px":decimal(7,1)}));
    let e = run(&dir, &commands, false);
    assert_eq!(e["code"], "alignment_budget_exhausted");
    let resume = &e["details"]["recovery"]["resume"];
    assert_eq!(resume["revisions"].as_array().unwrap().len(), 2);
    commands[8] = resume.clone();
    commands[8]["revisions"][1] = json!("wrong");
    assert_eq!(run(&dir, &commands, false)["code"], "revision_mismatch");
    assert!(!dir.join("expected.json").exists());
    commands[8] = resume.clone();
    commands[6]["motion"]["delta_mm"][0] = json!(3);
    assert_eq!(run(&dir, &commands, false)["code"], "revision_mismatch");
    commands[6] = j[6].clone();
    let r = run(&dir, &commands, true);
    assert_eq!(r[8]["rounds"], 2);
    assert_eq!(r[8]["after"], e["details"]["after"]);
}

#[test]
fn native_finish_respects_explicit_maps_and_quality() {
    let dir = fixture("finish");
    let spec = json!({"materials":[{"id":"matte","color":[140,117,98]}],"parts":[{"part_id":"plate","material":"matte","shape":{"type":"box","size":[1,1,1]}}],
    "bake":{"resolution":256,"seed":741,"ao_samples":1,"ao_radius":decimal(2,2),"edge_width":decimal(1,3)}});
    fs::write(dir.join("plate.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
    let mut a = vec![
        json!({"op":"native_open","path":"plate.json"}),
        json!({"op":"finish_asset","path":"out.mgb","require_textures":true}),
    ];
    assert_eq!(run(&dir, &a, false)["code"], "textures_required");
    assert!(!dir.join("out.mgb").exists());
    a[1]["bake"] = json!("hardware");
    let r = run(&dir, &a, true);
    assert_eq!(r[1]["textures"], "baked");
    assert_eq!(r[1]["quality_status"], "not_checked");
    let images = |path: &str| {
        let bytes = fs::read(dir.join(path)).unwrap();
        assert_eq!(&bytes[..4], b"MGB\0");
        let word = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
        assert_eq!(word(4), 1);
        assert_eq!(word(8), bytes.len());
        let end = 20 + word(12);
        let header: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
        assert_eq!(header["asset"]["format"], "mandrel-binary-1");
        assert_eq!(header["asset"]["generator"], "Mandrel");
        assert_eq!(end + 8 + word(end), bytes.len());
        let images = header["images"].as_array();
        if let Some(entries) = images {
            for item in entries {
                let view = &header["bufferViews"][item["bufferView"].as_u64().unwrap() as usize];
                let at = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
                let data = &bytes[at..at + view["byteLength"].as_u64().unwrap() as usize];
                assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n");
            }
        } else {
            assert!(header.get("images").is_none());
        }
        images.map_or(0, Vec::len)
    };
    assert!(images("out.mgb") >= 3);
    a[1] = json!({"op":"finish_asset","path":"plain.mgb","without_maps":true});
    assert_eq!(run(&dir, &a, true)[1]["textures"], "excluded");
    assert_eq!(images("plain.mgb"), 0);
    a[1] = json!({"op":"finish_asset","path":"audit.mgb","check_quality":true});
    assert!(run(&dir, &a, false)["code"].is_string());
    assert!(!dir.join("audit.mgb").exists());
}
