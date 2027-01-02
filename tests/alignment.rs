mod alignment_support;
mod exact;
use alignment_support::*;
use serde_json::json;
use std::{fs, path::Path};
#[path = "exact/compare.rs"]
mod compare;
use compare::{Amount, Measure};
use num_bigint::BigInt;
use serde_json::Value;

fn native_job() -> Vec<Value> {
    let mut job = example();
    job[4]["encoding"] = json!("mgb");
    job[12]["path"] = json!("verified.mgb");
    job
}
fn square(x: Amount) -> Amount {
    x.clone() * x
}
fn squared(x: Amount, y: Amount) -> Amount {
    square(x) + square(y)
}
fn near_root(radius: Amount, squared: Amount, epsilon: Amount) {
    assert!(radius > epsilon);
    assert!(
        square(radius.clone() - epsilon.clone()) < squared && squared < square(radius + epsilon)
    );
}
// Reconstruct active streams without importing the writer or the Studio reader.
// Positions are signed numerators in metres. Keep squared pixel errors exact.
fn oracle(path: &Path, offset: [i128; 2]) -> Amount {
    let data = fs::read(path).unwrap();
    let word = |at| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(&data[..4], b"MGB\0");
    assert_eq!(word(4), 1);
    assert_eq!(word(8), data.len());
    assert_eq!(&data[16..20], b"JSON");
    let end = 20 + word(12);
    let h: Value = serde_json::from_slice(&data[20..end]).unwrap();
    assert_eq!(h["asset"]["format"], "mandrel-binary-1");
    assert_eq!(end + 8 + word(end), data.len());
    assert_eq!(&data[end + 4..end + 8], b"BIN\0");
    let number = |n: &Value| usize::try_from(n.as_u64().unwrap()).unwrap();
    let scene = &h["scenes"][number(&h["scene"])];
    assert_eq!(scene["nodes"].as_array().unwrap().len(), 1);
    let node = &h["nodes"][number(&scene["nodes"][0])];
    for field in ["matrix", "translation", "rotation", "scale"] {
        assert!(node.get(field).is_none());
    }
    let list = h["meshes"][number(&node["mesh"])]["primitives"]
        .as_array()
        .unwrap();
    assert_eq!(list.len(), 1);
    let primitive = &list[0];
    let rows = |binding: &Value, kind: u32, shape: &str, width: usize| {
        let a = &h["accessors"][number(binding)];
        assert_eq!(a["componentType"], kind);
        assert_eq!(a["type"], shape);
        let view = &h["bufferViews"][number(&a["bufferView"])];
        assert_eq!(view["buffer"], 0);
        let at = end + 8 + view.get("byteOffset").map_or(0, number);
        let bytes = &data[at..at + number(&view["byteLength"])];
        let stride = view.get("byteStride").map_or(width, number);
        assert!(stride >= width);
        (0..number(&a["count"]))
            .map(|i| {
                let start = a.get("byteOffset").map_or(0, number) + i * stride;
                &bytes[start..start + width]
            })
            .collect::<Vec<_>>()
    };
    let pos = rows(&primitive["attributes"]["POSITION"], 0x4d51, "VEC3", 96);
    let indices: Vec<_> = rows(&primitive["indices"], 5125, "SCALAR", 4)
        .into_iter()
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .collect();
    assert_eq!((pos.len(), indices.len()), (8, 36));
    let mut rim = std::collections::BTreeSet::new();
    for tri in indices.as_chunks::<3>().0 {
        for i in 0..3 {
            assert!(tri[i] < pos.len() && rim.insert((tri[i], tri[(i + 1) % 3])));
        }
    }
    assert!(rim.iter().all(|&(a, b)| rim.contains(&(b, a))));
    let known = &baseline()["known"];
    let mut worst = Amount::from(0);
    for i in 0..4 {
        let reference = &known["outer_px"][i];
        for j in [i, i + 4] {
            let scaled = |k: usize, factor: i32| {
                let raw = BigInt::from_signed_bytes_le(&pos[j][32 * k..32 * k + 32]);
                assert!(raw.magnitude() < &(num_bigint::BigUint::from(1u8) << 255usize));
                Amount::from((raw * factor, BigInt::from(1) << 128usize))
            };
            let dx = scaled(0, 2000) + Amount::from(160) - reference[0].scaled(1);
            let dy = Amount::from(120) - scaled(1, 2000) - reference[1].scaled(1);
            let err = squared(dx.clone() - offset[0].into(), dy.clone() - offset[1].into());
            assert!(err < square(exact::decimal(2, 5).scaled(1)));
            assert!(
                square(scaled(2, 1000) - Amount::from(if j < 4 { 6 } else { -6 }))
                    < square(exact::decimal(1, 5).scaled(1))
            );
            assert!(rim.contains(&(j, (i + 1) % 4 + j / 4 * 4)));
            let distance = squared(dx, dy);
            if distance > worst {
                worst = distance;
            }
        }
    }
    worst
}
#[test]
fn single_view_t05() {
    let dir = fixture("t05");
    let job = native_job();
    let mut before = job[..7].to_vec();
    before.push(json!({"op":"save","path":"initial.mgb"}));
    run(&dir, &before, true);
    let d = oracle(&dir.join("initial.mgb"), [4, 2]);
    // |sqrt(d)-sqrt(20)| < eps iff d+20-eps^2 < 2*sqrt(20*d).
    let left = d.clone() + Amount::from(20) - square(exact::decimal(2, 5).scaled(1));
    assert!(left < 0 || square(left) < Amount::from(80) * d.clone());
    let r = run(&dir, &job, true);
    fs::write(
        dir.join("results.json"),
        serde_json::to_vec_pretty(&r).unwrap(),
    )
    .unwrap();
    assert_eq!(r[8]["status"], "fail");
    near_root(
        r[8]["max_lower_px"].scaled(1),
        d,
        exact::decimal(3, 5).scaled(1),
    );
    assert!(!r[9]["iterations"].as_array().unwrap().is_empty());
    assert_eq!(r[10]["render"]["adapter"]["actual"], "hardware");
    assert_eq!(r[11]["verified"], false);
    assert_eq!(r[12]["verified"], true);
    assert!(r[12]["reload"]["max_upper_px"].scaled(2) <= 1);
    assert!(oracle(&dir.join("verified.mgb"), [0, 0]) < square(exact::decimal(2, 5).scaled(1)));
}

#[test]
fn single_view_concave_hole() {
    let dir = draw("hole", |x, y| {
        (40 * 8..280 * 8).contains(&x)
            && (40 * 8..200 * 8).contains(&y)
            && (x < 200 * 8 || y < 120 * 8)
            && !((75 * 8..99 * 8).contains(&x) && (70 * 8..90 * 8).contains(&y))
    });
    let mut job = native_job();
    job[2]["points_px"] = json!([
        [40, 40],
        [280, 40],
        [280, 120],
        [200, 120],
        [200, 200],
        [40, 200]
    ]);
    job[3]["ids"] = json!(["body.outer", "inner"]);
    job[4]["holes"] = json!(["inner"]);
    job[5]["vertices"] = json!((0..20).collect::<Vec<_>>());
    job[10]["supersample"] = json!(4);
    job.insert(3,json!({"op":"redline_draw","id":"inner","reference":"front","role":"hole","part":"body","closed":true,"required":true,"points_px":[[75,70],[99,70],[99,90],[75,90]]}));
    let r = run(&dir, &job, true);
    assert_eq!(r[11]["render"]["raster"]["samples"], 320 * 240 * 16);
    assert_eq!(r[11]["render"]["raster"]["mismatches"], 0);
    assert_eq!(r[13]["reload"]["curves"].as_array().unwrap().len(), 2);
    assert_eq!(r[13]["verified"], true);
    let volume = r[13]["reload"]["prism"]["sections"][0]["volume_mm3"].scaled(10);
    assert!(square(volume - Amount::from((240 * 160 - 80 * 80 - 24 * 20) * 30)) < 1);
}
#[test]
fn single_view_perspective() {
    let dir = fixture("perspective");
    let mut job = native_job();
    job[1]["camera"]["principal_px"] = json!([exact::decimal(14325, 2), exact::decimal(113125, 3)]);
    job[1]["camera"]["lens"] = json!({"kind":"perspective","distance_mm":320,"focal_px":640});
    job[9]["spec"]["max_step_px"] = json!(1);
    let r = run(&dir, &job, true);
    let steps = r[9]["iterations"].as_array().unwrap();
    assert!(steps.len() >= 4);
    for step in steps {
        assert!(step["step_upper_px"].scaled(1) <= 1);
        for p in step["stored"].as_object().unwrap().values() {
            assert_eq!(p["depth_delta_mm"], 0);
            let delta = |i: usize| p["to_px"][i].scaled(1) - p["from_px"][i].scaled(1);
            assert!(squared(delta(0), delta(1)) <= 1);
        }
    }
    assert!(
        steps
            .iter()
            .all(|s| s["before_px"].scaled(1) > s["after_px"].scaled(1))
    );
    assert!(r[12]["reload"]["max_upper_px"].scaled(2) <= 1);
}
#[test]
fn single_view_fresh_local() {
    let dir = fixture("blind");
    let job = native_job();
    let mut a = job[..6].to_vec();
    a.extend([json!({"op":"set_positions","world_mm":{"0":[exact::decimal(-57875,3),exact::decimal(3675,2),6],"4":[exact::decimal(-57875,3),exact::decimal(3675,2),-6],"2":[exact::decimal(62125,3),exact::decimal(-17125,3),6],"6":[exact::decimal(62125,3),exact::decimal(-17125,3),-6]}}),json!({"op":"save","path":"offset.mgb"})]);
    run(&dir, &a, true);
    let mut b = vec![json!({"op":"open","path":"offset.mgb"})];
    b.extend_from_slice(&job[..4]);
    b.push(json!({"op":"bind_curve","id":"body.outer","key":{"node":0,"primitive":0},"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}));
    b.push(json!({"op":"region","key":{"node":0,"primitive":0},"vertices":[0,2,4,6],"lock_boundary":false}));
    b.extend_from_slice(&job[7..]);
    let r = run(&dir, &b, true);
    assert!(r[8]["max_lower_px"].scaled(1) > 3);
    assert_eq!(
        r[9]["iterations"][0]["world_mm"].as_object().unwrap().len(),
        4
    );
    assert!(oracle(&dir.join("verified.mgb"), [0, 0]) < square(exact::decimal(2, 5).scaled(1)));
}
#[test]
fn single_view_trace_pixels() {
    let dir = fixture("trace");
    for (i, x) in [95usize, 102].into_iter().enumerate() {
        let mut rgb = vec![];
        for y in 0..149 {
            for col in 0..221 {
                let color = if (x..161).contains(&col) && (32..121).contains(&y) {
                    240
                } else {
                    15
                };
                rgb.extend([color; 3]);
            }
        }
        let mut enc =
            png::Encoder::new(fs::File::create(dir.join("fixture.png")).unwrap(), 221, 149);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header().unwrap().write_image_data(&rgb).unwrap();
        let mut job = native_job()[..1].to_vec();
        job.push(json!({"op":"redline_trace","reference":"front","part":"body","role":"outer","id":"rim","required":true,"closed":true,"points_px":[[99,30],[160,30],[160,120],[99,120]],"search_px":7}));
        job.push(json!({"op":"redline_lock","ids":["rim"]}));
        job.push(json!({"op":"redline_query","path":format!("lines{i}.json"),"svg":format!("lines{i}.svg"),"overlay":format!("trace{i}.png")}));
        let res = run(&dir, &job, true);
        let l = &res[1]["line"];
        let actual = l["points_px"].as_array().unwrap();
        assert_eq!(actual.len(), 4);
        for (point, [u, v]) in actual
            .iter()
            .zip([[x, 32], [161, 32], [161, 121], [x, 121]])
        {
            assert!(
                squared(
                    point[0].scaled(100) - Amount::from(100 * u as i128),
                    point[1].scaled(100) - Amount::from(100 * v as i128)
                ) < 1
            );
        }
        let r = run(
            &dir,
            &[
                job[0].clone(),
                json!({"op":"redline_load","path":format!("lines{i}.json")}),
            ],
            true,
        );
        assert_eq!(r[1]["lines"], res[3]["lines"]);
    }
}

#[test]
fn single_view_structure_and_extra_part() {
    let dir = fixture("seam");
    let job = native_job();
    let mut a = job[..5].to_vec();
    a.extend([json!({"op":"redline_draw","reference":"front","id":"seam","role":"seam","part":"body","closed":false,"required":true,"points_px":[[exact::decimal(25875,2),exact::decimal(465,1)],[exact::decimal(6425,2),exact::decimal(1885,1)]]}),
 json!({"op":"redline_lock","ids":["seam"]}),json!({"op":"bind_curve","id":"seam","key":job[5]["key"],"vertices":[1,3]}),job[7].clone(),job[11].clone()]);
    let r = run(&dir, &a, true);
    assert_eq!(r[9]["status"], "pass");
    assert_eq!(r[9]["curves"][1]["role"], "seam");
    let mut b = job[..5].to_vec();
    b.extend([json!({"op":"redline_draw","reference":"front","id":"other","role":"outer","part":"island","closed":true,"required":false,"points_px":[[exact::decimal(81,1),exact::decimal(81,1)],[exact::decimal(82,1),exact::decimal(81,1)],[exact::decimal(82,1),exact::decimal(82,1)],[exact::decimal(81,1),exact::decimal(82,1)]]}),json!({"op":"redline_lock","ids":["other"]}),json!({"op":"blockout","method":"extrude","part":"island","outer":"other","bind":true,"thickness_mm":2}),json!({"op":"freeze_contract","scope":"full_scene","reference":"front","path":"island.json"}),json!({"op":"compare","reference":"front"})]);
    let r = run(&dir, &b, true);
    assert_eq!(r[9]["status"], "fail");
    assert_eq!(r[9]["extra"][0]["key"]["node"], 1);
}

#[test]
fn single_view_seeded_assembly() {
    for seed in [9173_u32, 11699, 44267] {
        let t = i64::from(seed.wrapping_mul(1664525).wrapping_add(1013904223) >> 16);
        let scale = 65536;
        let right_units = 252 * scale + 24 * t;
        let dir = draw(&format!("assembly-{seed}"), |x, y| {
            ((20 * 8..100 * 8).contains(&x) && (50 * 8..190 * 8).contains(&y))
                || (x >= 145 * 8 && x * scale < 8 * right_units && (30 * 8..201 * 8).contains(&y))
        });
        let dyadic = |n: i64| exact::decimal(i128::from(n) * 5i128.pow(17), 17);
        let right = dyadic(right_units * 2);
        let h = dyadic(14 * scale + 24 * t);
        let mut job = native_job();
        job[2]["points_px"] = json!([[20, 50], [100, 50], [100, 190], [20, 190]]);
        job[5]["key"]["node"] = json!(1);
        job[6]["motion"]["delta_mm"] = json!([dyadic(5 * t + 2 * scale), dyadic(-4 * t), 0]);
        job.splice(5..5,[
 json!({"op":"redline_draw","id":"tab.edge","part":"tab","role":"outer","closed":true,"required":true,"reference":"front","points_px":[[145,30],[right,30],[right,201],[145,201]]}),
 json!({"op":"redline_lock","ids":["tab.edge"]}),
 json!({"op":"blockout","method":"extrude","part":"tab","outer":"tab.edge","thickness_mm":h,"bind":true}),
 json!({"op":"constrain","id":"clearance","rule":{"key":{"node":0,"primitive":0},"vertices":[],"tolerance":exact::decimal(1,5),"condition":{"kind":"gap","other":{"node":1,"primitive":0},"min_mm":22}}})
 ]);
        let r = run(&dir, &job, true);
        fs::write(
            dir.join("assembly.json"),
            serde_json::to_vec_pretty(&job).unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("assembly.results.json"),
            serde_json::to_vec_pretty(&r).unwrap(),
        )
        .unwrap();
        assert_eq!(r[12]["worst_id"], "tab.edge");
        assert_eq!(r[12]["status"], "fail");
        let after = &r[16]["reload"];
        assert_eq!(after["status"], "pass");
        assert_eq!(after["render"]["parts"].as_array().unwrap().len(), 2);
        assert_eq!(after["curves"][0], r[12]["curves"][0]);
        assert!(after["curves"][1]["upper_px"].scaled(10000) < 1);
        assert_eq!(after["prism"]["sections"][1]["thickness_mm"], h);
        let mut bad = job[..11].to_vec();
        bad.push(json!({"op":"move","motion":{"kind":"translate","delta_mm":[-10,0,0]}}));
        let err = run(&dir, &bad, false);
        assert_eq!(err["code"], "constraint_conflict");
        assert_eq!(err["part_id"], "clearance");
    }
}
