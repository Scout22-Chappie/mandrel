//! Procedural technical fixtures only. No dependency on the local asset library.
mod exact;
#[path = "exact/lattice.rs"]
mod lattice;
use lattice::{D, Measurement, ONE, PI, ZERO};
use serde_json::{Value, json};
fn identity() -> [D; 16] {
    std::array::from_fn(|i| if i % 5 == 0 { ONE } else { ZERO })
}

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
const CLI: &str = env!("CARGO_BIN_EXE_mandrel");
fn directory(name: &str) -> PathBuf {
    let d = PathBuf::from(format!("target/studio-{name}-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    d
}
fn run(dir: &Path, commands: Value) -> Value {
    let path = dir.join("job.json");
    fs::write(&path, commands.to_string()).unwrap();
    let out = Command::new(CLI).arg("studio").arg(path).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["results"].take()
}
fn png(w: u32, h: u32, data: &[u8]) -> Vec<u8> {
    let mut buf = vec![];
    let mut enc = png::Encoder::new(&mut buf, w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header().unwrap().write_image_data(data).unwrap();
    buf
}
fn components(buf: &mut Vec<u8>, v: &[D]) {
    for x in v {
        buf.extend(x.bytes())
    }
}
fn fixture(path: &Path, w: usize, h: usize) {
    let n = w * h;
    let mut views = vec![];
    let mut bin = vec![];
    let mut add = |bytes: &[u8], mut v: Value| {
        v["buffer"] = json!(0);
        v["byteOffset"] = json!(bin.len());
        v["byteLength"] = json!(bytes.len());
        bin.extend(bytes);
        bin.resize(bin.len().next_multiple_of(4), 0);
        views.push(v)
    };
    let mut data = vec![];
    let mut lo = [lattice::d(1, 0); 3];
    let mut hi = [-lattice::d(1, 0); 3];
    // The section is constant along rows. Evaluate the same analytical
    // sinusoid once for each station at twenty decimal places.
    let arc: Vec<_> = (0..w)
        .map(|i| {
            let x = lattice::d(i as i128, 0) / lattice::d((w - 1) as i128, 0);
            (
                x,
                (x - lattice::d(5, 1)) * lattice::d(16, 2),
                lattice::d(5, 3) * (x * PI).sin_cos().0,
            )
        })
        .collect();
    for j in 0..h {
        let y = lattice::d(j as i128, 0) / lattice::d((h - 1) as i128, 0);
        for &(x, horizontal, vertical) in &arc {
            let p = [
                horizontal,
                (y - lattice::d(5, 1)) * lattice::d(4, 2),
                vertical,
            ];
            for k in 0..3 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k])
            }
            components(&mut data, &p);
            components(&mut data, &[x, y]);
            data.extend([220, 230, 240, 255]);
            // Pad the mixed row to a whole number of wide components.
            data.extend([0; 28]);
        }
    }
    add(&data, json!({"byteStride":192,"target":34962}));
    data.clear();
    for j in 1..h {
        for i in 1..w {
            let a = (j - 1) * w + i - 1;
            for k in [a, a + 1, a + w, a + 1, a + w + 1, a + w] {
                data.extend((k as u32).to_le_bytes())
            }
        }
    }
    add(&data, json!({"target":34963}));
    add(&vec![0; 4 * n], json!({"target":34962}));
    add(&[255, 0, 0, 0].repeat(n), json!({"target":34962}));
    data.clear();
    components(&mut data, &identity());
    add(&data, json!({}));
    data.clear();
    components(&mut data, &[lattice::d(0, 0), lattice::d(1, 0)]);
    add(&data, json!({}));
    data.clear();
    components(
        &mut data,
        &[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 3),
            lattice::d(0, 0),
        ],
    );
    add(&data, json!({}));
    data.clear();
    components(
        &mut data,
        &[lattice::d(0, 0), lattice::d(0, 0), lattice::d(1, 3)],
    );
    add(&data.repeat(n), json!({"target":34962}));
    add(
        &png(2, 2, &[10, 20, 30, 40, 20, 70, 80, 90, 10, 20, 30, 45]),
        json!({}),
    );
    let glb = json!({
        "asset":{"version":"2.0","generator":"Mandrel test"},"scene":0,"scenes":[{"nodes":[0,1,2,3]}],
        "nodes":[{"mesh":0,"skin":0},{"mesh":0,"skin":0},{"name":"Joint"},{"matrix":identity(),"children":[4]},{"translation":[lattice::d(1,1),lattice::d(2,1),lattice::d(3,1)]}],
        "meshes":[{"weights":[lattice::d(0,1)],"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1,"COLOR_0":2,"JOINTS_0":4,"WEIGHTS_0":5},"indices":3,"material":0,"targets":[{"POSITION":9}]}]}],
        "skins":[{"inverseBindMatrices":6,"joints":[2]}],
        "animations":[{"samplers":[{"input":7,"output":8}],"channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]}],
        "materials":[{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicFactor":lattice::d(25,2)},"extensions":{"KHR_materials_clearcoat":{"clearcoatFactor":lattice::d(6,1)}},"extras":{"privateTag":"keep"}}],
        "extensionsUsed":["KHR_materials_clearcoat"],"images":[{"bufferView":8,"mimeType":"image/png"}],
        "textures":[{"source":0,"sampler":0}],"samplers":[{"wrapS":33071}],
        "accessors":[
        {"bufferView":0,"componentType":0x4d51,"count":n,"type":"VEC3","min":lo,"max":hi},
        {"bufferView":0,"byteOffset":96,"componentType":0x4d51,"count":n,"type":"VEC2"},
        {"bufferView":0,"byteOffset":160,"componentType":5121,"normalized":true,"count":n,"type":"VEC4"},
        {"bufferView":1,"componentType":5125,"count":6*(w-1)*(h-1),"type":"SCALAR"},
        {"bufferView":2,"componentType":5121,"count":n,"type":"VEC4"},
        {"bufferView":3,"componentType":5121,"normalized":true,"count":n,"type":"VEC4"},
        {"bufferView":4,"componentType":0x4d51,"count":1,"type":"MAT4"},
        {"bufferView":5,"componentType":0x4d51,"count":2,"type":"SCALAR","min":[0],"max":[1]},
        {"bufferView":6,"componentType":0x4d51,"count":2,"type":"VEC3"},
        {"bufferView":7,"componentType":0x4d51,"count":n,"type":"VEC3","min":[lattice::d(0,0),lattice::d(0,0),lattice::d(1,3)],"max":[lattice::d(0,0),lattice::d(0,0),lattice::d(1,3)]}
        ],"bufferViews":views,"buffers":[{"byteLength":bin.len()}]
    });
    write_mgb(path, &glb, bin)
}
fn write_mgb(path: &Path, glb: &Value, bin: Vec<u8>) {
    let mut root = glb.clone();
    root["asset"]["format"] = json!("mandrel-binary-1");
    let extras = root["materials"][0]["extras"].as_object_mut().unwrap();
    extras
        .entry("code")
        .or_insert_with(|| serde_json::from_str("12345678901234567890123456789").unwrap());
    lattice::header(&mut root);
    let mut header = serde_json::to_vec(&root).unwrap();
    header.resize(header.len().next_multiple_of(4), b' ');
    let mut file = b"MGB\0".to_vec();
    for x in [1, 28 + header.len() + bin.len(), header.len(), 0x4e4f534a] {
        file.extend((x as u32).to_le_bytes())
    }
    file.extend(header);
    file.extend((bin.len() as u32).to_le_bytes());
    file.extend(b"BIN\0");
    file.extend(bin);
    fs::write(path, file).unwrap();
}
fn unpack(bytes: &[u8]) -> (Value, &[u8]) {
    let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    (
        serde_json::from_slice(&bytes[20..end]).unwrap(),
        &bytes[end + 8..],
    )
}
#[test]
fn preserve_shared_skinned_scene() {
    let dir = directory("large");
    let src = dir.join("input.mgb");
    let dst = dir.join("edit.mgb");
    let copy = dir.join("copy.mgb");
    let w = 389;
    fixture(&src, w, 830);
    run(
        &dir,
        json!([{"op":"open","path":src},{"op":"save","path":copy}]),
    );
    let bytes = fs::read(&src).unwrap();
    assert!(bytes == fs::read(copy).unwrap());
    let vertices = (0..6)
        .flat_map(|j| (0..159).map(move |i| j * w + i))
        .collect::<Vec<_>>();
    let res = run(
        &dir,
        json!([{"op":"open","path":src},{"op":"region","key":{"node":0,"primitive":0},"vertices":vertices},
    {"op":"move","motion":{"kind":"translate","delta_mm":[lattice::d(0,0),lattice::d(0,0),lattice::d(2,2)]}},{"op":"save","path":dst}]),
    );
    assert_eq!(res[1]["editable"], 628);
    assert_eq!(
        res[3]["bindings"][0]["changed_elements"]
            .as_array()
            .unwrap()
            .len(),
        628
    );
    let (original, bin) = unpack(&bytes);
    let edited = fs::read(dst).unwrap();
    assert!(
        edited
            .windows(29)
            .any(|w| w == b"12345678901234567890123456789")
    );
    let (mut doc, new) = unpack(&edited);
    assert!(new.starts_with(bin));
    assert_eq!(doc["nodes"][0]["mesh"], 1);
    doc["nodes"][0]["mesh"] = json!(0);
    let mut mesh = doc["meshes"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(mesh["primitives"][0]["attributes"]["POSITION"], 10);
    mesh["primitives"][0]["attributes"]["POSITION"] = json!(0);
    assert_eq!(mesh, original["meshes"][0]);
    let a = doc["accessors"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(a["count"], 322870);
    let v = doc["bufferViews"].as_array_mut().unwrap().pop().unwrap();
    assert_eq!(v["byteOffset"], bin.len());
    doc["buffers"] = original["buffers"].clone();
    assert_eq!(doc, original);
    for i in 0..322870 {
        let p = &bin[192 * i..192 * i + 96];
        let q = &new[bin.len() + 96 * i..bin.len() + 96 * i + 96];
        assert_eq!(
            p != q,
            (1..5).contains(&(i / w)) && (1..158).contains(&(i % w))
        );
        assert_eq!(p[..64], q[..64]);
    }
}
fn camera(pitch: D, perspective: bool) -> Value {
    let lens = if perspective {
        json!({"kind":"perspective","distance_mm":lattice::d(400,0),"focal_px":lattice::d(400,0)})
    } else {
        json!({"kind":"ortho","px_per_mm":lattice::d(1,0)})
    };
    json!({"target_mm":[0,0,0],"yaw_deg":0,"pitch_deg":pitch,"roll_deg":0,"principal_px":[100,64],"lens":lens,"calibrated":true})
}
fn read_png(path: &Path) -> Vec<u8> {
    let mut dec = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()))
        .read_info()
        .unwrap();
    let mut bytes = vec![0; dec.output_buffer_size().unwrap()];
    dec.next_frame(&mut bytes).unwrap();
    bytes
}
#[test]
fn fit_review_and_holdout() {
    let d = directory("curves");
    let src = d.join("arch.mgb");
    fixture(&src, 17, 5);
    let mut views = vec![];
    let bg = d.join("bg.png");
    fs::write(&bg, png(200, 128, &[238, 240, 244].repeat(200 * 128))).unwrap();
    for (name, angle, holdout) in [
        ("front", lattice::d(0, 0), false),
        ("top", lattice::d(90, 0), false),
        ("oblique", lattice::d(36, 0), true),
    ] {
        let mut svg = String::from("<svg><g transform='translate(100,64)'>");
        let mut curves = vec![];
        for (row, id, dash) in [(1, "lower", ""), (3, "upper", "stroke-dasharray='3 2'")] {
            svg += &format!("<path id='{id}' {dash} d='M");
            for i in 0..17 {
                let t = lattice::d(i as i128, 0) / lattice::d(16, 0);
                let x = t * lattice::d(160, 0) - lattice::d(80, 0);
                let bend = (t * PI).sin_cos().0;
                let y = (lattice::d(row as i128, 0) - lattice::d(2, 0)) * lattice::d(10, 0)
                    + lattice::d(6, 0) * bend;
                let z = lattice::d(9, 0) * bend;
                let (s, c) = (angle * PI / lattice::d(180, 0)).sin_cos();
                let scale = if holdout {
                    lattice::d(400, 0) / (lattice::d(400, 0) - s * y - c * z)
                } else {
                    lattice::d(1, 0)
                };
                svg += &format!("{},{} ", x * scale, (z * s - y * c) * scale);
            }
            svg += "'/>";
            curves.push(json!({"id":id,"vertices":(row*17..row*17+17).collect::<Vec<_>>()}));
        }
        svg += "</g></svg>";
        let path = d.join(format!("{name}.svg"));
        fs::write(&path, svg).unwrap();
        let mut view = json!({"name":name,"camera":camera(angle,holdout),"size":[200,128],"svg":path,"image":bg,"curves":curves,"holdout":holdout,
            "baseline":d.join(format!("{name}-before.png")),"overlay":d.join(format!("{name}.png")),"heatmap":d.join(format!("{name}-heat.png"))});
        if name == "front" {
            view["camera"]["lens"]["px_per_mm"] = json!(lattice::d(25, 1));
            view["calibrate"] = json!([
                [[0, 0, 0], [100, 64]],
                [[40, 0, 0], [140, 64]],
                [[0, 20, 0], [100, 44]]
            ]);
        }
        views.push(view);
    }
    let key = json!({"node":0,"primitive":0});
    let rigid = (1..16)
        .map(|i| vec![17 + i, 34 + i, 51 + i])
        .collect::<Vec<_>>();
    let driver = "hardware";
    let sheet = d.join("sheet.png");
    let mask = d.join("reference.png");
    let mut reference = vec![0; 200 * 128 * 3];
    for y in 44..84 {
        for x in 23..183 {
            let i = 3 * (y * 200 + x);
            reference[i..i + 3].fill(255);
        }
    }
    fs::write(&mask, png(200, 128, &reference)).unwrap();
    let result = run(
        &d,
        json!([
            {"op":"open","path":src},
            {"op":"region","key":key,"vertices":(17..68).collect::<Vec<_>>(),"lock_boundary":false,"fixed":[17,33,34,50,51,67]},
            {"op":"fit","spec":{"views":views,"iterations":14,"tolerance_px":lattice::d(1,0),"require_rms_px":lattice::d(5,1),"rigid":rigid}},
            {"op":"query","key":key,"vertices":[17,25,59]},
            {"op":"review","spec":{"keys":[key],"camera":camera(lattice::d(0,0),false),"size":[200,128],"adapter":driver,"sheet":sheet,
            "mask":{"image":mask,"threshold":lattice::d(5,1),"tolerance_px":lattice::d(1,0),"overlay":d.join("mask.png"),"heatmap":d.join("residual.png")}}},
            {"op":"save","path":d.join("fitted.mgb")}
        ]),
    );
    let fit = &result[2];
    for i in 0..3 {
        let a = fit["before"][i]["rms_px"].measured();
        let b = fit["after"][i]["rms_px"].measured();
        println!("{} {a:.5} to {b:.5} px", fit["after"][i]["view"]);
        assert!(a > lattice::d(1, 0) && b < lattice::d(25, 2));
        assert_eq!(fit["after"][i]["regions"][1]["weight"], lattice::d(15, 2));
    }
    assert!(
        (fit["after"][0]["calibration"]["scale_or_focal"].measured() - lattice::d(1, 0)).abs()
            < lattice::d(1, 12)
    );
    let v = &result[3]["vertices"];
    assert_eq!(v[0]["editable"], false);
    assert!((v[1]["world_mm"][1].measured() + lattice::d(4, 0)).abs() < lattice::d(1, 1));
    assert!((v[2]["world_mm"][1].measured() - lattice::d(16, 0)).abs() < lattice::d(1, 1));
    assert_eq!(result[4]["adapter"]["actual"], driver);
    assert_eq!(result[4]["silhouette"]["max_px"], lattice::d(3, 0));
    assert!(
        (result[4]["silhouette"]["iou"].measured() - lattice::d(157, 0) / lattice::d(163, 0)).abs()
            < lattice::d(1, 8)
    );
    println!("{}", result[4]);
    let rgba = read_png(&sheet);
    let pixel = |x: usize, y: usize| &rgba[4 * (400 * y + x)..4 * (400 * y + x + 1)];
    assert_eq!(pixel(0, 0), [0; 4]);
    assert_eq!(pixel(300, 64), [255; 4]);
    assert_eq!(pixel(300, 192), [1, 0, 0, 255]);
    assert!(pixel(100, 64)[0] > 100 && pixel(100, 192)[0] > 0);
    assert!(
        read_png(&d.join("oblique.png"))
            .as_chunks::<4>()
            .0
            .contains(&[240, 44, 47, 255])
    );
    assert!(
        read_png(&d.join("front-heat.png"))
            .as_chunks::<4>()
            .0
            .iter()
            .any(|p| p[1] > 100)
    );
}
#[test]
fn mcp_topology_and_rollback() {
    let d = directory("mcp");
    let src = d.join("source.mgb");
    fixture(&src, 5, 5);
    let key = json!({"node":0,"primitive":0});
    let cmds = [
        json!([{"op":"open","path":src},{"op":"region","key":key,"vertices":[0,1,5,6],"lock_boundary":false},{"op":"checkpoint","name":"original"}]),
        json!([{"op":"retopology","faces":{"0":[0,1,6],"1":[0,6,5]}},{"op":"diff"},{"op":"save","path":d.join("flip.mgb")}]),
        json!([{"op":"move","motion":{"kind":"ray","camera":camera(lattice::d(0,0),true),"distance_mm":lattice::d(5,1)},"weights":{"1":lattice::d(5,1)}},{"op":"query","key":key,"vertices":[0,1]}]),
        json!([{"op":"undo","name":"original"},{"op":"retopology","faces":{"0":[0,1,7]}}]),
        json!([{"op":"diff"}]),
        json!([{"op":"undo","name":"original"},{"op":"diff"}]),
    ];
    let mut child = Command::new(CLI)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for (id, c) in cmds.iter().enumerate() {
        writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":{"name":"studio","arguments":{"commands":c}}})).unwrap()
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let replies = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["result"].take())
        .collect::<Vec<_>>();
    for (i, r) in replies.iter().enumerate() {
        assert_eq!(r["isError"], i == 3, "{r}")
    }
    let r = |i: usize| &replies[i]["structuredContent"]["results"];
    assert_eq!(r(1)[1]["bindings"][0]["binding"], "/indices");
    assert_eq!(r(4)[0]["bindings"].as_array().unwrap().len(), 2);
    assert_eq!(r(5)[1]["byte_identical"], true);
    let q = &r(2)[1]["vertices"][0]["world_mm"];
    assert!(
        (lattice::d(400, 0) * q[0].measured() / (lattice::d(400, 0) - q[2].measured())
            + lattice::d(80, 0))
        .abs()
            < lattice::d(1, 4)
    );
}
#[test]
fn routed_socket_follows_parent() {
    let d = directory("route");
    let path = d.join("ports.json");
    let socket = json!({"insertion":lattice::d(6,3),"depth":lattice::d(8,3),"bore_radius":lattice::d(21,4),"max_radial_gap":lattice::d(2,4)});
    let mut project = json!({"materials":[{"id":"polymer","color":[80,96,110]}],
    "checks":[{"a":"plug","b":"cable","gap":lattice::d(1,4),"tolerance":lattice::d(25,6)},{"a":"cap","b":"cable","gap":lattice::d(1,4),"tolerance":lattice::d(25,6)}],
    "parts":[
        {"part_id":"base","material":"polymer","shape":{"type":"box","size":[lattice::d(3,2),lattice::d(12,3),lattice::d(3,2)]}},
        {"part_id":"plug","material":"polymer","parent":"base","attach":{"parent_anchor":"top","self_anchor":"bottom"},
        "shape":{"type":"box","size":[lattice::d(15,3),lattice::d(12,3),lattice::d(15,3)]},
        "cuts":[{"id":"seat","datum":"top","at":[0,0],"segments":24,"tool":{"type":"bore","radius":lattice::d(21,4),"depth":lattice::d(8,3)},"min_wall":lattice::d(1,3)}]},
        {"part_id":"cap","material":"polymer","translate":[lattice::d(25,3),lattice::d(15,2),lattice::d(0,1)],"shape":{"type":"box","size":[lattice::d(15,3),lattice::d(12,3),lattice::d(15,3)]},
        "cuts":[{"id":"seat","datum":"bottom","at":[0,0],"segments":24,"tool":{"type":"bore","radius":lattice::d(21,4),"depth":lattice::d(8,3)},"min_wall":lattice::d(1,3)}]},
        {"part_id":"cable","material":"polymer","shape":{"type":"sweep","section":{"type":"circle","radius":lattice::d(2,3),"segments":16},
        "route":{"type":"hermite","from":"@plug:top","to":"@cap:bottom","segments":32,"min_radius":lattice::d(2,2),"sockets":[socket,socket]}}}
    ]});
    let inspect = |p: &Value| {
        fs::write(&path, p.to_string()).unwrap();
        Command::new(CLI)
            .arg("inspect")
            .arg(&path)
            .output()
            .unwrap()
    };
    for x in [lattice::d(0, 0), lattice::d(12, 3)] {
        project["parts"][0]["translate"] = json!([x, 0, 0]);
        let out = inspect(&project);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        let p = &v["parts"][3];
        let route = &p["route"];
        assert!((p["anchors"]["start"]["origin"][0].measured() - x).abs() < lattice::d(1, 7));
        assert!(route["minimum_bend_radius"].measured() >= lattice::d(2, 2));
        for i in 0..2 {
            assert!(route["ends"][i]["origin_error"].measured() < lattice::d(1, 7));
            assert!(route["ends"][i]["normal_error"].measured() < lattice::d(1, 6));
            assert!(
                (route["sockets"][i]["radial_gap"].measured() - lattice::d(1, 4)).abs()
                    < lattice::d(1, 8)
            );
        }
        assert_eq!(v["assembly"]["interferences"], 0);
        println!(
            "x={x} radius={} checks={}",
            route["minimum_bend_radius"], v["assembly"]["assertions"]
        );
    }
    let mut invalid = project.clone();
    invalid["parts"][3]["shape"]["route"]["sockets"][0]["insertion"] = json!(lattice::d(9, 3));
    let out = inspect(&invalid);
    assert!(
        !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("invalid_socket")
    );
    fs::write(&path, project.to_string()).unwrap();
}
#[test]
fn mixed_row_stride_rejection() {
    let d = directory("stride");
    let input = d.join("stride.mgb");
    fixture(&input, 5, 5);
    let bytes = fs::read(&input).unwrap();
    let (mut doc, data) = unpack(&bytes);
    for stride in [163, 164, 191] {
        doc["bufferViews"][0]["byteStride"] = json!(stride);
        write_mgb(&input, &doc, data.to_vec());
        let job = d.join("reject.json");
        fs::write(&job,json!([{"op":"open","path":input},{"op":"region","key":{"node":0,"primitive":0},"vertices":[6,11,16]}]).to_string()).unwrap();
        let out = Command::new(CLI).arg("studio").arg(job).output().unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("accessor 0: invalid bounds, alignment")
        );
    }
}
#[test]
fn reject_conflicts_and_unsafe_references() {
    let d = directory("constraints");
    let path = d.join("input.mgb");
    fixture(&path, 5, 5);
    let key = json!({"node":0,"primitive":0});
    let open = json!({"op":"open","path":path});
    let select = json!({"op":"region","key":key,"vertices":[6,11,16],"lock_boundary":false,"thickness":[{"pair":[6,16],"range_mm":[lattice::d(1999,2),lattice::d(2001,2)]}]});
    let cage = json!({"op":"move","motion":{"kind":"cage","min_mm":[-50,-20,-10],"max_mm":[-30,20,10],"offsets_mm":[[0,0,0],[0,0,0],[0,0,1],[0,0,1],[0,0,0],[0,0,0],[0,0,1],[0,0,1]]}});
    let res = run(
        &d,
        json!([open,select,cage,{"op":"move","motion":{"kind":"sections","axis":[0,1,0],"stations":[[-10,[0,0,0]],[0,[0,0,lattice::d(1,1)]],[10,[0,0,0]]]}},{"op":"query","key":key,"vertices":[6,11,16],"faces":[0]}]),
    );
    let vs = &res[4]["vertices"];
    let z = |i: usize| vs[i]["world_mm"][2].measured();
    assert!(
        (z(2) - z(0) - lattice::d(5, 1)).abs() < lattice::d(1, 5)
            && (z(1) - z(0) - lattice::d(35, 2)).abs() < lattice::d(1, 5)
    );
    assert_eq!(res[4]["faces"]["0"], json!([0, 1, 5]));
    let reject = |command: Value, msg: &str| {
        let job = d.join("reject.json");
        fs::write(&job, json!([open, select, command]).to_string()).unwrap();
        let out = Command::new(CLI).arg("studio").arg(job).output().unwrap();
        assert!(
            !out.status.success() && String::from_utf8_lossy(&out.stderr).contains(msg),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    reject(
        json!({"op":"set_positions","world_mm":{"1":[0,0,0]}}),
        "locked",
    );
    let positions = run(
        &d,
        json!([open,select,{"op":"set_positions","world_mm":{"11":[-40,0,5]}},{"op":"diff"}]),
    );
    assert_eq!(positions[3]["bindings"][0]["changed_elements"], json!([11]));
    reject(
        json!({"op":"move","motion":{"kind":"translate","delta_mm":[0,1,0]},"weights":{"6":lattice::d(0,0)}}),
        "thickness",
    );
    let svg = d.join("trace.svg");
    let fit = json!({"op":"fit","spec":{"iterations":1,"tolerance_px":lattice::d(1,0),"views":[{"name":"one","size":[200,128],"camera":camera(lattice::d(0,0),false),"svg":svg,"curves":[{"id":"rail","vertices":[6,11,16]}]}]}});
    fs::write(&svg, "<svg><script/><path id='rail' d='M60 74 V54'/></svg>").unwrap();
    reject(fit.clone(), "scripts");
    fs::write(
        &svg,
        "<svg><g id='rail'><path d='M60 74 q1 -5 0 -10 v-10'/></g></svg>",
    )
    .unwrap();
    reject(fit, "underdetermined");
}

// Two instances of the same curved sheet. One is driven by a translating
// root, a rotating joint with an offset bind pivot and a variable morph.
// The other is held 12 mm higher by a separate skeleton.
fn animated_fixture(d: &Path) -> PathBuf {
    let base = d.join("base.mgb");
    fixture(&base, 5, 5);
    let base = fs::read(base).unwrap();
    let (mut doc, data) = unpack(&base);
    let mut bin = data.to_vec();
    let start = |view: usize| doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
    for i in 0..25 {
        bin[start(2) + 4 * i] = u8::from(i % 5 >= 2);
        let at = start(7) + 96 * i + 64;
        bin[at..at + 32].copy_from_slice(&lattice::d(10 + 5 * (i % 5) as i128, 4).bytes());
    }
    let end = start(6) + 192;
    bin[end - 64..end - 32].copy_from_slice(&ZERO.bytes());
    bin[end - 32..end].copy_from_slice(&lattice::d(1, 2).bytes());
    doc["accessors"][9]["max"] = json!([0, 0, lattice::d(3, 3)]);
    doc["nodes"] = json!([{"mesh":0,"skin":0},{"mesh":0,"skin":1},{"children":[3]},{"translation":[lattice::d(1,2),0,0]},{"translation":[0,0,lattice::d(12,3)],"children":[5]},{}]);
    doc["scenes"][0]["nodes"] = json!([0, 1, 2, 4]);
    let mut append = |samples: &[D], count: usize, kind: &str| {
        let view = doc["bufferViews"].as_array().unwrap().len();
        doc["bufferViews"]
            .as_array_mut()
            .unwrap()
            .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":samples.len()*32}));
        components(&mut bin, samples);
        let a = doc["accessors"].as_array_mut().unwrap();
        a.push(json!({"bufferView":view,"type":kind,"componentType":0x4d51,"count":count}));
        a.len() - 1
    };
    let mut matrices = identity().to_vec();
    let mut inverse = identity();
    inverse[12] = lattice::d(-1, 2);
    matrices.extend(inverse);
    let binds = append(&matrices, 2, "MAT4");
    let mut rotations = vec![ZERO, ZERO, ZERO, ONE];
    let (s, c) = lattice::d(25, 2).sin_cos();
    rotations.extend([ZERO, ZERO, s, c]);
    let rotation = append(&rotations, 2, "VEC4");
    let morph = append(
        &[
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(0, 0),
            lattice::d(1, 0),
            lattice::d(0, 0),
        ],
        6,
        "SCALAR",
    );
    doc["skins"] = json!([{"joints":[2,3],"inverseBindMatrices":binds},{"joints":[4,5]}]);
    doc["animations"][0]["samplers"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"input":7,"output":rotation}),
            json!({"input":7,"output":morph,"interpolation":"CUBICSPLINE"}),
        ]);
    doc["animations"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .extend([
            json!({"sampler":1,"target":{"node":3,"path":"rotation"}}),
            json!({"sampler":2,"target":{"node":0,"path":"weights"}}),
        ]);
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let path = d.join("animated.mgb");
    write_mgb(&path, &doc, bin);
    path
}
fn row<'a>(
    doc: &Value,
    bin: &'a [u8],
    mesh: usize,
    path: &str,
    i: usize,
    width: usize,
) -> &'a [u8] {
    let id = doc["meshes"][mesh]["primitives"][0]
        .pointer(path)
        .unwrap()
        .as_u64()
        .unwrap() as usize;
    let a = &doc["accessors"][id];
    assert!(i < a["count"].as_u64().unwrap() as usize);
    let v = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    let at = v["byteOffset"].as_u64().unwrap() as usize
        + a["byteOffset"].as_u64().unwrap_or(0) as usize
        + i * v["byteStride"].as_u64().unwrap_or(width as u64) as usize;
    &bin[at..at + width]
}
fn verify_rows(src: &Path, dst: &Path, mapping: &[(usize, usize)]) {
    let a = fs::read(src).unwrap();
    let b = fs::read(dst).unwrap();
    let (original, old) = unpack(&a);
    let (doc, new) = unpack(&b);
    assert!(new.starts_with(old));
    for key in [
        "skins",
        "animations",
        "materials",
        "images",
        "textures",
        "samplers",
        "scenes",
    ] {
        assert_eq!(doc[key], original[key])
    }
    assert_eq!(doc["meshes"][0], original["meshes"][0]);
    assert_eq!(
        doc["nodes"].as_array().unwrap()[1..],
        original["nodes"].as_array().unwrap()[1..]
    );
    for (ptr, width) in [
        ("/attributes/POSITION", 96),
        ("/attributes/COLOR_0", 4),
        ("/attributes/TEXCOORD_0", 64),
        ("/attributes/JOINTS_0", 4),
        ("/attributes/WEIGHTS_0", 4),
        ("/targets/0/POSITION", 96),
    ] {
        for &(from, to) in mapping {
            assert_eq!(
                row(&original, old, 0, ptr, from, width),
                row(&doc, new, 1, ptr, to, width),
                "{ptr} {from} -> {to}"
            );
        }
    }
}
fn split() -> Value {
    json!({"op":"rebuild","spec":{"faces":[10],"insert":[{"face":10,"barycentric":[lattice::d(2,1),lattice::d(3,1),lattice::d(5,1)]}]}})
}
#[test]
fn rebuild_pose_review_and_collision() {
    let d = directory("motion");
    let src = animated_fixture(&d);
    let dst = d.join("split.mgb");
    let key = json!({"node":0,"primitive":0});
    let poses = [
        lattice::d(0, 0),
        lattice::d(25, 2),
        lattice::d(5, 1),
        lattice::d(1, 0),
    ]
    .map(|t| json!({"animation":0,"time_s":t}));
    let driver = "hardware";
    let view = |name: &str, t: usize| json!({"op":"review","spec":{"keys":[key],"pose":poses[t],"camera":camera(lattice::d(0,0),false),"size":[200,128],"adapter":driver,"sheet":d.join(name)}});
    let query = |i: usize| json!({"op":"query","key":key,"vertices":[25],"pose":poses[i]});
    let collision = json!({"op":"collision","spec":{"keys":[key,{"node":1,"primitive":0}],"poses":poses,"clearance_mm":lattice::d(1,1)}});
    let region = json!({"op":"region","key":key,"vertices":[6,7,11]});
    let r = run(
        &d,
        json!([{"op":"open","path":src},region,split(),query(1),query(2),view("bind.png",0),view("pose.png",3),collision,{"op":"save","path":dst}]),
    );
    assert_eq!(r[2]["inserted"], json!([25]));
    assert_eq!(r[2]["triangles"], 34);
    verify_rows(&src, &dst, &(0..25).map(|i| (i, i)).collect::<Vec<_>>());
    let file = fs::read(&dst).unwrap();
    let (doc, bin) = unpack(&file);
    let data = |name, w| row(&doc, bin, 1, name, 25, w);
    let weights = data("/attributes/WEIGHTS_0", 4);
    assert_eq!(weights, [179, 76, 0, 0]);
    assert_eq!(data("/attributes/JOINTS_0", 4), [0, 1, 0, 0]);
    let delta = D::read(&data("/targets/0/POSITION", 96)[64..]);
    assert!((delta - lattice::d(165, 5)).abs() < lattice::d(1, 8));
    let uv = data("/attributes/TEXCOORD_0", 64);
    assert!((D::read(&uv[..32]) - lattice::d(325, 3)).abs() < lattice::d(1, 6));
    for i in 0..32 * 3 {
        if !(30..33).contains(&i) {
            assert_eq!(
                row(&doc, bin, 0, "/indices", i, 4),
                row(&doc, bin, 1, "/indices", i, 4)
            )
        }
    }
    let z = lattice::d(5, 0) * (lattice::d(7, 1) * lattice::d(5, 1).sqrt() + lattice::d(3, 1));
    for (i, t) in [(3, lattice::d(25, 2)), (4, lattice::d(5, 1))] {
        let v = &r[i]["vertices"][0]["world_mm"];
        let (s, c) = (t * lattice::d(5, 1)).sin_cos();
        let expected = [
            lattice::d(-28, 0)
                + lattice::d(76, 0) / lattice::d(255, 0)
                    * (lattice::d(38, 0) * (lattice::d(1, 0) - c) + lattice::d(5, 0) * s),
            lattice::d(-5, 0)
                + lattice::d(76, 0) / lattice::d(255, 0)
                    * (lattice::d(-38, 0) * s + lattice::d(5, 0) * (lattice::d(1, 0) - c)),
            z + lattice::d(10, 0) * t
                + lattice::d(165, 2) * t * t * (lattice::d(3, 0) - lattice::d(2, 0) * t),
        ];
        for k in 0..3 {
            assert!(
                (v[k].measured() - expected[k]).abs() < lattice::d(1, 5),
                "{v} expected {expected:?}"
            )
        }
    }
    let a = read_png(&d.join("bind.png"));
    let b = read_png(&d.join("pose.png"));
    let changed = (0..128)
        .flat_map(|y| (200..400).map(move |x| 4 * (400 * y + x) + 3))
        .filter(|&i| a[i] != b[i])
        .count();
    assert!(changed > 200);
    assert_eq!(r[6]["adapter"]["actual"], driver);
    let frames = &r[7]["frames"];
    assert_eq!(r[7]["clear"], false);
    assert_eq!(frames[0]["pairs"][0]["violation"], false);
    assert!(frames[0]["pairs"][0]["distance_mm"].measured() > lattice::d(69, 1));
    assert_eq!(frames[3]["pairs"][0]["penetration"], true);
    let reread = run(&d, json!([{"op":"open","path":dst},query(2),collision]));
    assert_eq!(
        reread[1]["vertices"][0]["world_mm"],
        r[4]["vertices"][0]["world_mm"]
    );
    assert_eq!(reread[2], r[7]);
    println!(
        "{} mask pixels changed, adapter={}, distances={:?}, output={}",
        changed,
        r[6]["adapter"]["name"],
        [0, 1, 2, 3].map(|i| &frames[i]["pairs"][0]["distance_mm"]),
        dst.display()
    );
    let mut enforce = collision;
    enforce["spec"]["enforce"] = json!(true);
    let refused = d.join("blocked.mgb");
    let path = d.join("blocked.json");
    fs::write(
        &path,
        json!([{"op":"open","path":src},region,split(),enforce,{"op":"save","path":refused}])
            .to_string(),
    )
    .unwrap();
    let out = Command::new(CLI).arg("studio").arg(path).output().unwrap();
    assert!(
        !out.status.success()
            && !refused.exists()
            && String::from_utf8_lossy(&out.stderr).contains("pose_collision")
    );
}
#[test]
fn remove_interior_preserves_survivors() {
    let d = directory("delete");
    let src = animated_fixture(&d);
    let dst = d.join("removed.mgb");
    let key = json!({"node":0,"primitive":0});
    let commands = json!([{"op":"open","path":src},{"op":"region","key":key,"vertices":[7,8,11,12,13,16,17]},
        {"op":"rebuild","spec":{"faces":[11,12,13,18,19,20],"remove":[12]}},
        {"op":"query","key":key,"vertices":[24]},{"op":"save","path":dst}]);
    let result = run(&d, commands);
    assert_eq!(result[2]["triangles"], 30);
    assert_eq!(result[3]["count"], 24);
    assert_eq!(result[4]["layouts"][0]["vertex_remap"], json!({"24":12}));
    let file = fs::read(&dst).unwrap();
    let (doc, bin) = unpack(&file);
    let triangle = |mesh, id: usize| {
        [0, 1, 2].map(|k| {
            u32::from_le_bytes(
                row(&doc, bin, mesh, "/indices", 3 * id + k, 4)
                    .try_into()
                    .unwrap(),
            )
        })
    };
    for i in 0..32 {
        if [11, 12, 13, 18, 19, 20].contains(&i) {
            continue;
        }
        let slot = result[2]["moved_faces"][i.to_string()]
            .as_u64()
            .map_or(i, |j| j as usize);
        assert_eq!(
            triangle(0, i).map(|v| if v == 24 { 12 } else { v }),
            triangle(1, slot)
        );
    }
    verify_rows(
        &src,
        &dst,
        &(0..25)
            .filter(|&i| i != 12)
            .map(|i| (i, if i == 24 { 12 } else { i }))
            .collect::<Vec<_>>(),
    );
    let reopened = run(
        &d,
        json!([{"op":"open","path":dst},{"op":"query","key":key,"vertices":[12],"pose":{"animation":0,"time_s":lattice::d(0,0)}}]),
    );
    assert_eq!(reopened[1]["triangles"], 30);
    assert_eq!(
        reopened[1]["vertices"][0]["local_mm"],
        result[3]["vertices"][0]["local_mm"]
    );
}
#[test]
fn rebuild_transaction_and_lock_guards() {
    let d = directory("locks");
    let src = animated_fixture(&d);
    let key = json!({"node":0,"primitive":0});
    let open = json!({"op":"open","path":src});
    let region = json!({"op":"region","key":key,"vertices":[6,7,11,12]});
    let mid = json!({"op":"rebuild","spec":{"faces":[10,11],"insert":[{"face":10,"barycentric":[lattice::d(0,0),lattice::d(5,1),lattice::d(5,1)]}]}});
    let r = run(
        &d,
        json!([open,region,{"op":"checkpoint","name":"before"},mid,
        {"op":"rebuild","spec":{"faces":[10,11,32,33],"remove":[25]}},
        {"op":"query","key":key},{"op":"undo"},{"op":"query","key":key,"vertices":[25]},
        {"op":"undo","name":"before"},{"op":"diff"}]),
    );
    assert_eq!(r[3]["transfer"][0]["discarded_weight"], lattice::d(0, 0));
    assert_eq!(r[5]["count"], 25);
    assert_eq!(r[7]["count"], 26);
    assert_eq!(r[9]["byte_identical"], true);
    for (command, why) in [
        (
            json!({"op":"rebuild","spec":{"faces":[10],"remove":[6]}}),
            "cannot delete",
        ),
        (
            json!({"op":"rebuild","spec":{"faces":[10,12]}}),
            "outside selected",
        ),
        (
            json!({"op":"rebuild","spec":{"faces":[10],"insert":[{"face":10,"barycentric":[lattice::d(5,1),lattice::d(0,0),lattice::d(5,1)]}]}}),
            "boundary edge",
        ),
        (
            json!({"op":"query","key":key,"vertices":[6],"pose":{"animation":0,"time_s":lattice::d(11,1)}}),
            "time_s",
        ),
    ] {
        let path = d.join("invalid.json");
        let save = d.join("refused.mgb");
        fs::write(
            &path,
            json!([open,region,command,{"op":"save","path":save}]).to_string(),
        )
        .unwrap();
        let out = Command::new(CLI).arg("studio").arg(path).output().unwrap();
        assert!(
            !save.exists()
                && !out.status.success()
                && String::from_utf8_lossy(&out.stderr).contains(why),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
#[test]
fn folding_morph_self_collision() {
    let d = directory("fold");
    let path = d.join("fold.mgb");
    fixture(&path, 5, 5);
    let raw = fs::read(&path).unwrap();
    let (mut doc, bin) = unpack(&raw);
    let mut data = bin.to_vec();
    let start = doc["bufferViews"][7]["byteOffset"].as_u64().unwrap() as usize;
    for i in 0..25 {
        data[192 * i + 64..192 * i + 96].fill(0);
        let at = start + 96 * i;
        let delta = if i % 5 >= 3 {
            lattice::d(-12, 2)
        } else {
            lattice::d(0, 0)
        };
        data[at..at + 32].copy_from_slice(&delta.bytes());
    }
    doc["accessors"][0]["min"][2] = json!(lattice::d(0, 0));
    doc["accessors"][0]["max"][2] = json!(lattice::d(0, 0));
    doc["accessors"][9]["min"][0] = json!(lattice::d(-12, 2));
    doc["animations"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(json!({"sampler":1,"target":{"node":0,"path":"weights"}}));
    // Times and weights happen to have the same values but are distinct streams.
    doc["bufferViews"]
        .as_array_mut()
        .unwrap()
        .push(json!({"buffer":0,"byteOffset":data.len(),"byteLength":64}));
    components(&mut data, &[lattice::d(0, 0), lattice::d(1, 0)]);
    doc["buffers"][0]["byteLength"] = json!(data.len());
    doc["accessors"]
        .as_array_mut()
        .unwrap()
        .push(json!({"bufferView":9,"type":"SCALAR","componentType":0x4d51,"count":2}));
    doc["animations"][0]["samplers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"input":7,"output":10,"interpolation":"STEP"}));
    write_mgb(&path, &doc, data);
    let r = run(
        &d,
        json!([{"op":"open","path":path},{"op":"collision","spec":{
            "keys":[{"node":0,"primitive":0}],"self_check":true,"poses":[{"animation":0,"time_s":lattice::d(8,1)},{"animation":0,"time_s":lattice::d(1,0)}],"clearance_mm":lattice::d(0,0)
        }}]),
    );
    let frames = &r[1]["frames"];
    assert_eq!(frames[0]["self_hits"], json!([]));
    assert_eq!(
        frames[1]["self_hits"][0]["faces"].as_array().unwrap().len(),
        2
    );
    assert_eq!(r[1]["clear"], false);
}
#[test]
fn rebuild_large_shared_skin() {
    let d = directory("large-split");
    let src = d.join("input.mgb");
    let dst = d.join("refined.mgb");
    fixture(&src, 389, 830);
    let key = json!({"node":0,"primitive":0});
    let r = run(
        &d,
        json!([{"op":"open","path":src},{"op":"region","key":key,"vertices":[0,1,389]},
        {"op":"rebuild","spec":{"faces":[0],"insert":[{"face":0,"barycentric":[lattice::d(25,2),lattice::d(25,2),lattice::d(5,1)]}]}},
        {"op":"save","path":dst}]),
    );
    assert_eq!(r[2]["inserted"], json!([322870]));
    assert_eq!(r[2]["triangles"], 643306);
    let input = fs::read(&src).unwrap();
    let output = fs::read(&dst).unwrap();
    let (_, a) = unpack(&input);
    let (doc, b) = unpack(&output);
    assert!(b.starts_with(a));
    for (ptr, width) in [
        ("/attributes/POSITION", 96),
        ("/attributes/TEXCOORD_0", 64),
        ("/attributes/COLOR_0", 4),
        ("/attributes/JOINTS_0", 4),
        ("/attributes/WEIGHTS_0", 4),
        ("/targets/0/POSITION", 96),
    ] {
        let layout = |mesh: usize| {
            let acc = &doc["accessors"][doc["meshes"][mesh]["primitives"][0]
                .pointer(ptr)
                .unwrap()
                .as_u64()
                .unwrap() as usize];
            let view = &doc["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
            let start = view["byteOffset"].as_u64().unwrap() as usize
                + acc["byteOffset"].as_u64().unwrap_or(0) as usize;
            let stride = view["byteStride"].as_u64().unwrap_or(width as u64) as usize;
            (start, stride)
        };
        let (from, step) = layout(0);
        let (to, pitch) = layout(1);
        for i in 0..322870 {
            let (x, y) = (from + step * i, to + pitch * i);
            assert_eq!(a[x..x + width], b[y..y + width], "{ptr} vertex {i}");
        }
    }
    let first = row(&doc, b, 0, "/indices", 0, 4);
    let second = row(&doc, b, 1, "/indices", 0, 4);
    let start = |s: &[u8]| s.as_ptr() as usize - b.as_ptr() as usize;
    assert!(
        b[start(first) + 12..start(first) + 643304 * 12]
            == b[start(second) + 12..start(second) + 643304 * 12]
    );
    println!(
        "all 322870 original rows and 643303 unselected faces identical: {}",
        dst.display()
    );
}
