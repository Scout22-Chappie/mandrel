#[path = "exact/compare.rs"]
mod compare;
mod exact;
use compare::{Amount, Measure};
fn square(x: Amount) -> Amount {
    x.clone() * x
}
fn native_job() -> Vec<Value> {
    let mut job = example();
    job[4]["encoding"] = json!("mgb");
    job[12]["path"] = json!("verified.mgb");
    job
}
mod alignment_support;
use alignment_support::*;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};
#[test]
fn single_view_history_and_selection() {
    let dir = fixture("history");
    let job = native_job();
    let key = &job[5]["key"];
    let mut a = job[..5].to_vec();
    let query = json!({"op":"query","key":key,"vertices":[0,1,4]});
    let region = json!({"op":"modify_region","spec":{"key":key,"mode":"box","points_px":[[40,40],[50,50]],"name":"corner"}});
    a.extend([
        region,
        json!({"op":"checkpoint","name":"A"}),
        json!({"op":"preview","command":job[6]}),
        query.clone(),
        job[6].clone(),
        query.clone(),
        json!({"op":"undo"}),
        query.clone(),
        json!({"op":"session_save","path":"history.json"}),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[5]["selected"], json!([0]));
    assert_eq!(r[7]["diff"]["bindings"][0]["changed_elements"], json!([0]));
    assert_eq!(r[8], r[12]);
    let v = |i: usize, j: usize| &r[i]["vertices"][j]["world_mm"];
    assert!(square(v(10, 0)[0].scaled(100000) - v(8, 0)[0].scaled(100000) - 200000.into()) < 1);
    assert_eq!(v(8, 1), v(10, 1));
    assert_eq!(v(8, 2), v(10, 2));
    let load = json!({"op":"session_load","path":"history.json"});
    let mut b = vec![
        load,
        json!({"op":"redo"}),
        query.clone(),
        json!({"op":"undo","name":"A"}),
        query,
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[-1,0,0]}}),
    ];
    let reread = run(&dir, &b, true);
    assert_eq!(reread[2], r[10]);
    assert_eq!(reread[4], r[8]);
    b.push(json!({"op":"redo"}));
    assert_eq!(run(&dir, &b, false)["code"], "invalid_studio");
}
#[test]
fn single_view_mcp_rollback() {
    let dir = fixture("mcp");
    let job = native_job();
    let batches = [
        json!(&job[..8]),
        json!([job[9],{"op":"redline_edit","id":"body.outer","edit":{"kind":"reverse"}}]),
        json!([{"op":"compare","reference":"front"}]),
        json!(&job[9..10]),
        json!([{"op":"undo"},{"op":"compare","reference":"front"},{"op":"redo"},{"op":"compare","reference":"front"}]),
    ];
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&dir)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (i, b) in batches.iter().enumerate() {
        writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":i,"method":"tools/call","params":{"name":"studio","arguments":{"commands":b}}})).unwrap()
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let responses: Vec<Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap()["result"].clone())
        .collect();
    assert_eq!(responses.len(), 5);
    for (i, r) in responses.iter().enumerate() {
        assert_eq!(r["isError"], i == 1, "{r}")
    }
    let body = |i: usize| &responses[i]["structuredContent"];
    assert_eq!(body(1)["error"]["part_id"], "body.outer");
    assert_eq!(body(1)["error"]["code"], "invalid_studio");
    assert_eq!(body(2)["results"][0]["status"], "fail");
    assert_eq!(body(2)["results"][0], body(4)["results"][1]);
    assert_eq!(body(4)["results"][3]["status"], "pass");
}
#[test]
fn single_view_adaptive_chord() {
    let dir = draw("chord", |x, y| {
        (40 * 8..240 * 8).contains(&x) && y < 190 * 8 && 400 * (y - 314) >= 3 * (x - 140 * 8).abs()
    });
    let job = native_job();
    let mut a = job[..6].to_vec();
    a[2]["points_px"] = json!([[40, 40], [240, 40], [240, 190], [40, 190]]);
    a[5]["fixed"] = json!([0, 1, 2, 3, 4, 5, 6, 7]);
    a.extend([json!({"op":"redline_unlock","ids":["body.outer"]}),json!({"op":"redline_edit","id":"body.outer","edit":{"kind":"insert","index":1,"point":[140,exact::decimal(3925,2)]}}),job[3].clone(),json!({"op":"bind_curve","id":"body.outer","key":job[5]["key"],"vertices":[0,1,2,3],"back":[4,5,6,7],"thickness_mm":12}),job[7].clone(),job[9].clone()]);
    a.last_mut().unwrap()["spec"]["adaptive_refine"] = json!(false);
    assert_eq!(run(&dir, &a, false)["code"], "insufficient_topology");
    assert!(!dir.join("expected.json").exists());
    a.last_mut().unwrap()["spec"]["adaptive_refine"] = json!(true);
    a.push(json!({"op":"query","key":job[5]["key"],"vertices":[8,9]}));
    a.push(json!({"op":"save","path":"refined.mgb"}));
    let r = run(&dir, &a, true);
    assert!(r[11]["before"]["max_lower_px"].scaled(100) > 74);
    assert_eq!(r[11]["after"]["status"], "pass");
    assert_eq!(r[12]["count"], 10);
    assert_eq!(r[12]["triangles"], 16);
    let r2 = run(
        &dir,
        &[json!({"op":"open","path":"refined.mgb"}), a[12].clone()],
        true,
    );
    assert_eq!(
        r[12]["vertices"][0]["world_mm"],
        r2[1]["vertices"][0]["world_mm"]
    );
    assert!(square(r2[1]["vertices"][0]["world_mm"][1].scaled(100000) - 4037500.into()) < 1);
    let check = run(
        &dir,
        &[json!({"op":"verify_artifact","path":"refined.mgb","contract":"expected.json"})],
        true,
    );
    assert_eq!(check[0]["status"], "pass");
    assert_eq!(check[0]["prism"]["sections"][0]["wall_count"], 5);
}

#[test]
fn single_view_transforms_and_constraints() {
    let job = native_job();
    let dir = fixture("constraint");
    let key = &job[5]["key"];
    let mut a = job[..5].to_vec();
    let query = json!({"op":"query","key":key,"vertices":[0,4]});
    let rule = json!({"op":"constrain","id":"depth","rule":{"key":key,"vertices":[0,4],"condition":{"kind":"length","mm":12},"tolerance":exact::decimal(1,5)}});
    a.extend([rule.clone(),json!({"op":"move","motion":{"kind":"rotate","axis":[0,0,1],"degrees":10,"center_mm":[1,2,3],"space":"world"}}),query.clone(),json!({"op":"undo"}),json!({"op":"move","motion":{"kind":"screen","delta_px":[-1,2]}}),query.clone(),json!({"op":"undo"}),json!({"op":"move","motion":{"kind":"scale","factors":[exact::decimal(11,1),exact::decimal(9,1),1],"center_mm":[0,0,0],"space":"local"}}),query]);
    let r = run(&dir, &a, true);
    // Sine and cosine of 10 degrees to 18 fractional decimal places.
    let unit = 10i128.pow(18);
    let (sin, cos) = (173648177666930349i128, 984807753012208059i128);
    let scale = 10000 * unit;
    for (i, x, y) in [
        (
            7,
            scale - 568750 * cos - 347500 * sin,
            2 * scale - 568750 * sin + 347500 * cos,
        ),
        (10, -563750 * unit, 357500 * unit),
        (13, -55875 * 11 * unit, 36750 * 9 * unit),
    ] {
        for j in 0..2 {
            let p = &r[i]["vertices"][j]["world_mm"];
            let dx = p[0].scaled(scale) - Amount::from(x);
            let dy = p[1].scaled(scale) - Amount::from(y);
            assert!(square(dx) + square(dy) < (scale / 100000).pow(2));
            let z = if j == 0 { 6 } else { -6 };
            assert!(square(p[2].scaled(100000) - Amount::from(z * 100000)) < 1);
        }
    }
    let mut b = a[..6].to_vec();
    b.push(json!({"op":"move","motion":{"kind":"scale","center_mm":[0,0,0],"factors":[1,1,exact::decimal(5,1)]}}));
    let e = run(&dir, &b, false);
    assert_eq!(e["code"], "constraint_conflict");
    assert_eq!(e["part_id"], "depth");
    b.insert(6, json!({"op":"release_constraint","id":"depth"}));
    b.push(a[7].clone());
    let p = run(&dir, &b, true);
    assert!(square(p[8]["vertices"][0]["world_mm"][2].scaled(100000) - 300000.into()) < 1);
}
#[test]
fn single_view_locked_curve_edits() {
    let job = native_job();
    let dir = fixture("curves");
    let mut a = job[..3].to_vec();
    a.push(json!({"op":"redline_draw","reference":"front","id":"edge","part":"body","role":"seam","required":false,"closed":false,"anchors":[0,2],"points_px":[[2,4],[5,3],[11,8]]}));
    let edit = |e: Value| json!({"op":"redline_edit","id":"edge","edit":e});
    a.extend([
        edit(json!({"kind":"reverse"})),
        edit(json!({"kind":"split","index":1,"new_id":"tail"})),
        edit(json!({"kind":"merge","other":"tail"})),
        edit(json!({"kind":"insert","index":1,"point":[7,4]})),
        edit(json!({"kind":"remove","index":1})),
        json!({"op":"redline_query"}),
    ]);
    let r = run(&dir, &a, true);
    assert_eq!(r[9]["lines"]["body.outer"], r[2]["line"]);
    assert_eq!(r[9]["lines"]["edge"]["anchors"], json!([0, 2]));
    assert_eq!(
        r[9]["lines"]["edge"]["points_px"],
        json!([[11, 8], [5, 3], [2, 4]])
    );
    a.push(json!({"op":"redline_lock","ids":["edge"]}));
    a.push(edit(json!({"kind":"reverse"})));
    let err = run(&dir, &a, false);
    assert_eq!(err["part_id"], "edge");
    assert!(err["message"].as_str().unwrap().contains("locked line"));
}

#[test]
fn single_view_curve_handles_and_svg() {
    let dir = fixture("handles");
    let job = native_job();
    let mut a = job[..1].to_vec();
    let mut draw = json!({"op":"redline_draw","id":"edge","reference":"front","role":"seam","part":"body","closed":false,"required":false,"curve":{"kind":"cubic","controls":[[30,40],[50,30],[80,100],[130,90]]}});
    a.push(draw.clone());
    a.push(
        json!({"op":"redline_edit","id":"edge","edit":{"kind":"handle","index":1,"point":[55,24]}}),
    );
    a.push(json!({"op":"redline_query","svg":"edge.svg","path":"edge.json"}));
    let r = run(&dir, &a, true);
    let l = &r[3]["lines"]["edge"];
    assert_eq!(l["curve"]["controls"][1], json!([55, 24]));
    let p = l["points_px"].as_array().unwrap();
    assert!(p.len() > 1);
    let n = (p.len() - 1) as i128;
    for (i, point) in p.iter().enumerate() {
        let t = i as i128;
        let s = n - t;
        let numerators = [
            30 * s * s * s + 165 * s * s * t + 240 * s * t * t + 130 * t * t * t,
            40 * s * s * s + 72 * s * s * t + 300 * s * t * t + 90 * t * t * t,
        ];
        for (axis, num) in numerators.into_iter().enumerate() {
            let diff =
                point[axis].scaled(n.pow(3) * 1_000_000_000) - Amount::from(num * 1_000_000_000);
            assert!(square(diff) < square(Amount::from(n.pow(3))));
        }
    }
    draw.as_object_mut().unwrap().remove("curve");
    draw["svg"] = json!("edge.svg");
    let second = run(&dir, &[job[0].clone(), draw.clone()], true);
    let poly = second[1]["line"]["points_px"].as_array().unwrap();
    assert_eq!(poly.len(), p.len());
    for (v, u) in poly.iter().zip(p) {
        let delta = |i: usize| v[i].scaled(10_000_000_000) - u[i].scaled(10_000_000_000);
        assert!(square(delta(0)) + square(delta(1)) < 1);
    }
    std::fs::write(
        dir.join("edge.svg"),
        "<svg><script/><path d='M0 0 L2 2' id='edge'/></svg>",
    )
    .unwrap();
    assert_eq!(
        run(&dir, &[job[0].clone(), draw], false)["code"],
        "invalid_studio"
    );
}
