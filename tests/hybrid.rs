//! Dynamic hybrid fixtures. No installed models or external programs.
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/hybrid")
        .join(std::process::id().to_string())
        .join(name);
    fs::create_dir_all(&d).unwrap();
    d
}
fn cli(d: &Path, args: &[&str], ok: bool) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(d)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        o.status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(if ok { &o.stdout } else { &o.stderr }).unwrap()
}
fn scene(shape: Value) -> Value {
    json!({"materials":[{"id":"m","color":[123,89,67]}],"parts":[{"part_id":"body","material":"m","shape":shape}]})
}
fn cube() -> Value {
    scene(json!({"type":"box","size":[1,1,1]}))
}
fn inspect(d: &Path, v: Value, ok: bool) -> Value {
    fs::write(d.join("test.json"), v.to_string()).unwrap();
    cli(d, &["inspect", "test.json"], ok)
}
#[test]
fn import_mesh_boundaries() {
    let d = dir("import");
    let a = inspect(&d, cube(), true);
    cli(&d, &["export", "test.json", "-o", "base.mgb"], true);
    let b = inspect(
        &d,
        scene(json!({"type":"import","path":"base.mgb","uv":"preserve"})),
        true,
    );
    assert_eq!(a["total"], b["total"]);
    let bytes = fs::read(d.join("base.mgb")).unwrap();
    fs::write(d.join("bad.mgb"), &bytes[..bytes.len() - 1]).unwrap();
    assert_eq!(
        inspect(&d, scene(json!({"type":"import","path":"bad.mgb"})), false)["error"]["code"],
        "invalid_import"
    );
    let tetra = "v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nf 1 3 2\nf 1 2 4\nf 1 4 3\n";
    let spec = scene(json!({"type":"import","path":"tetra.obj"}));
    fs::write(d.join("tetra.obj"), tetra).unwrap();
    assert_eq!(
        inspect(&d, spec.clone(), false)["error"]["code"],
        "invalid_edge"
    );
    fs::write(d.join("tetra.obj"), format!("{tetra}f 2 3 4")).unwrap();
    assert_eq!(inspect(&d, spec, true)["total"]["triangles"], 4);
}
#[test]
fn sandbox_and_embedded_ops() {
    let d = dir("script");
    let src = r#"part(#{part_id:"body",material:"m",shape:#{type:"box",size:[1,1,1]}});
    op(#{part_id:"body",type:"topo_edit",operator:"inset_faces",select:#{faces:[0]},factor:0.3});
    #{materials:[#{id:"m",color:[123,89,67]}]}"#;
    fs::write(d.join("a.rhai"), src).unwrap();
    let a = cli(&d, &["inspect", "a.rhai"], true);
    assert_eq!(a["total"]["triangles"], 18);
    let b = inspect(&d, json!({"parts":[{"type":"script","code":src}]}), true);
    assert_eq!(a, b);
    for code in [
        "loop {}",
        "timestamp()",
        "print(42);",
        "[1][5]",
        "let a = ;",
        "eval(\"42\")",
    ] {
        let err = inspect(&d, json!({"parts":[{"type":"script","code":code}]}), false);
        assert_eq!(err["error"]["code"], "invalid_script", "{code}: {err}")
    }
}
#[test]
fn cages_forks_and_fields() {
    let d = dir("fields");
    let c = json!({"type":"control_cage","positions":[[-1,-1,1],[1,-1,1],[1,1,1],[-1,1,1],[-1,-1,-1],[1,-1,-1],[1,1,-1],[-1,1,-1]],
    "faces":[[0,[0,1,2,3]],[1,[7,6,5,4]],[2,[1,5,6,2]],[3,[4,5,1,0]],[4,[3,2,6,7]],[5,[0,3,7,4]]],"levels":2,"crease":[[0,1,decimal(7,1)]],"vertex_crease":[[3,decimal(6,1)]]});
    assert_eq!(inspect(&d, scene(c.clone()), true)["total"]["vertices"], 98);
    let mut huge = c;
    huge["positions"] = json!(vec![[0; 3]; 10000]);
    fs::write(d.join("huge.json"), scene(huge).to_string()).unwrap();
    assert_eq!(
        cli(&d, &["check", "huge.json"], false)["error"]["code"],
        "perfunctory_geometry"
    );
    let fork = json!({"type":"bmesh_skeleton","levels":2,"nodes":[{"position":[0,-2,0],"radius":decimal(4,1)},{"parent":0,"position":[0,0,0],"radius":decimal(4,1)},{"parent":1,"position":[-2,1,0],"radius":decimal(25,2)},{"parent":1,"position":[2,1,0],"radius":decimal(25,2)}]});
    assert_eq!(
        inspect(&d, scene(fork), true)["total"]["euler_characteristic"],
        2
    );
    let mut h = json!({"type":"heightfield","size":[1,1],"thickness":decimal(1,1),"amplitude":decimal(3,2),"bend_radius":2,"samples":[[0,0,0],[0,1,0],[0,0,0]]});
    assert_eq!(
        inspect(&d, scene(h.clone()), true)["total"]["triangles"],
        32
    );
    h["samples"][1] = json!([0]);
    assert_eq!(
        inspect(&d, scene(h), false)["error"]["code"],
        "invalid_field"
    );
    let samples: Vec<_> = (-12i32..=12)
        .map(|z| {
            (-12i32..=12)
                .map(|y| {
                    (-12i32..=12)
                        .map(|x| {
                            // Distance to the same sphere on the original grid. Nearest 10^-17.
                            let n = (x * x + y * y + z * z) as i128 * 10i128.pow(34);
                            let r = n.isqrt();
                            decimal(r + i128::from(n - r * r > r) - 94 * 10i128.pow(16), 17)
                        })
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(
        inspect(
            &d,
            scene(
                json!({"type":"voxel_field","origin_mm":[-12,-12,-12],"cell_mm":1,"edge_mm":decimal(13,1),"samples":samples})
            ),
            true
        )["total"]["euler_characteristic"],
        2
    );
}
#[test]
fn half_edges_and_brush_validation() {
    let d = dir("edits");
    for tool in [
        json!({"operator":"loop_cut","normal":[0,1,0],"offset":decimal(12,2)}),
        json!({"operator":"bevel_edges","edges":[[0,1]],"width":decimal(1,1)}),
        json!({"operator":"set_crease","edges":[[0,1]],"weight":decimal(7,1),"levels":1}),
    ] {
        let mut spec = cube();
        spec["ops"] = json!([tool]);
        spec["ops"][0]["type"] = json!("topo_edit");
        spec["ops"][0]["part_id"] = json!("body");
        let r = inspect(&d, spec, true);
        assert!(r["total"]["triangles"].as_u64().unwrap() > 12)
    }
    for brush in [
        "grab", "clay", "draw", "smooth", "inflate", "carve", "crease",
    ] {
        let mut s = scene(json!({"type":"sphere","radius":1,"segments":24,"rings":12}));
        s["ops"] = json!([{"part_id":"body","type":"sculpt_stroke","path":[[0,0,1],[decimal(4,1),0,1]],"brush":brush,"strength":decimal(1,2),"radius":decimal(4,1),"refine":true}]);
        if brush == "grab" {
            s["ops"][0]["delta"] = json!([decimal(1, 1), 0, 0])
        }
        inspect(&d, s, true);
    }
}
struct Rpc(Child, BufReader<std::process::ChildStdout>);
impl Rpc {
    fn request(&mut self, method: &str, p: Value) -> Value {
        writeln!(
            self.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","id":9,"method":method,"params":p})
        )
        .unwrap();
        let mut line = String::new();
        self.1.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], 9);
        v["result"].clone()
    }
    fn call(&mut self, name: &str, a: Value, ok: bool) -> Value {
        let v = self.request("tools/call", json!({"name":name,"arguments":a}));
        assert_eq!(v["isError"], !ok, "{name}: {}", v["structuredContent"]);
        v["structuredContent"].clone()
    }
}
#[test]
fn stdio_transaction_and_replay() {
    let d = dir("stdio");
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&d)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let mut rpc = Rpc(child, BufReader::new(out));
    assert_eq!(
        rpc.request("initialize", json!({}))["serverInfo"]["name"],
        "mandrel"
    );
    writeln!(
        rpc.0.stdin.as_mut().unwrap(),
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    assert!(
        rpc.request("tools/list", json!({}))["tools"]
            .as_array()
            .unwrap()
            .len()
            >= 12
    );
    let mut spec = cube();
    let mut b = spec["parts"][0].clone();
    b["part_id"] = json!("other");
    b["translate"] = json!([0, 0, -3]);
    spec["parts"].as_array_mut().unwrap().push(b);
    rpc.call("new", json!({"path":"session.json","project":spec}), true);
    rpc.call("render",json!({"args":["-o","real.png","--view","front","--size","128","--adapter","hardware","--pass","normal"]}),true);
    let hit = rpc.call(
        "pick_pixel",
        json!({"args":["--view","front","--size","128"],"pixels":[[61,64],[0,0]]}),
        true,
    );
    assert_eq!(hit["hits"][0]["part_id"], "body");
    assert_eq!(hit["hits"][1]["status"], "miss");
    assert_eq!(
        rpc.call(
            "query_surface",
            json!({"kind":"closest","a":"body","b":"other"}),
            true
        )["distance"],
        2
    );
    assert_eq!(
        rpc.call(
            "query_surface",
            json!({"kind":"section","part_id":"body","plane":[0,1,0,0]}),
            true
        )["loops"],
        1
    );
    let tag = &hit["hits"][0]["tag"];
    let selected=rpc.call("query_surface",json!({"kind":"select","part_id":"body","select":{"tag":tag,"sphere":[[0,0,0],1],"bounds":[[-1,-1,-1],[1,1,1]],"cone":[[0,0,1],5]}}),true);
    assert!(
        selected["faces"]
            .as_array()
            .unwrap()
            .contains(&hit["hits"][0]["triangle_index"])
    );
    assert_eq!(selected["loops"].as_array().unwrap().len(), 1);
    assert_eq!(selected["loops"][0].as_array().unwrap().len(), 4);
    let ray = rpc.call(
        "query_surface",
        json!({"kind":"ray","origin":[0,0,2],"direction":[0,0,-1]}),
        true,
    );
    assert_eq!(ray["world_pos"][2], decimal(5, 1));
    let base = rpc.call("inspect", json!({}), true);
    rpc.call("checkpoint", json!({"name":"start"}), true);
    let face = &hit["hits"][0]["triangle_index"];
    rpc.call(
        "topo_edit",
        json!({"part_id":"body","operator":"inset_faces","select":{"faces":[face]},"factor":decimal(25,2)}),
        true,
    );
    let after=rpc.call("topo_edit",json!({"part_id":"body","operator":"extrude_faces","select":{"faces":[face]},"distance":decimal(3,2)}),true);
    rpc.call("topo_edit",json!({"part_id":"body","operator":"extrude_faces","select":{"faces":[face]},"distance":-2}),false);
    assert_eq!(rpc.call("inspect", json!({}), true), after);
    rpc.call("save", json!({}), true);
    rpc.call("export", json!({"args":["-o","session.mgb"]}), true);
    assert_eq!(rpc.call("undo", json!({"name":"start"}), true), base);
    drop(rpc.0.stdin.take());
    assert!(rpc.0.wait().unwrap().success());
    assert_eq!(cli(&d, &["inspect", "session.json"], true), after);
    cli(&d, &["export", "session.json", "-o", "offline.mgb"], true);
    assert_eq!(
        fs::read(d.join("session.mgb")).unwrap(),
        fs::read(d.join("offline.mgb")).unwrap()
    )
}

#[test]
fn import_anchor_and_two_disjoint_loop_caps() {
    let d = dir("bridge");
    let mut obj = String::new();
    for (index, z) in [0, 2].into_iter().enumerate() {
        for height in [z, z + 1] {
            for (x, y) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                obj += &format!("v {x} {y} {height}\n");
            }
        }
        for f in [
            [4, 3, 2, 1],
            [5, 6, 7, 8],
            [1, 2, 6, 5],
            [2, 3, 7, 6],
            [3, 4, 8, 7],
            [4, 1, 5, 8],
        ] {
            let [a, b, c, e] = f.map(|v| v + 8 * index);
            obj += &format!("f {a} {b} {c} {e}\n");
        }
    }
    fs::write(d.join("pair.obj"), obj).unwrap();
    let mut s = scene(json!({"type":"import","path":"pair.obj"}));
    s["parts"][0]["anchors"] = json!({"socket":{"triangle_index":0,"barycentric":[decimal(25,2),decimal(25,2),decimal(5,1)]}});
    s["ops"] = json!([{"type":"topo_edit","part_id":"body","operator":"bridge_loops","loops":[[4,5,6,7],[8,9,10,11]]}]);
    let report = inspect(&d, s.clone(), true);
    assert_eq!(report["total"]["signed_volume"], 3);
    assert_eq!(report["parts"][0]["anchors"]["socket"]["origin"][2], 0);
    s["ops"][0]["loops"][1][3] = json!(22);
    assert_eq!(inspect(&d, s, false)["error"]["code"], "invalid_edit");
}
#[test]
fn preserved_uv_overlap_and_height_png() {
    let d = dir("image");
    fs::write(d.join("overlap.obj"),"v 0 0 0\nv 1 0 0\nv 0 1 0\nv 0 0 1\nvt 0 0\nvt 1 0\nvt 0 1\nf 1/1 3/2 2/3\nf 1/1 2/2 4/3\nf 1/1 4/2 3/3\nf 2/1 3/2 4/3").unwrap();
    assert_eq!(
        inspect(
            &d,
            scene(json!({"type":"import","path":"overlap.obj","uv":"preserve"})),
            false
        )["error"]["code"],
        "uv_overlap"
    );
    for depth in [png::BitDepth::Eight, png::BitDepth::Sixteen] {
        let mut enc = png::Encoder::new(fs::File::create(d.join("gray.png")).unwrap(), 3, 3);
        enc.set_color(png::ColorType::Grayscale);
        enc.set_depth(depth);
        let mut data = vec![0; 9 * depth as usize / 8];
        let i = data.len() / 2;
        data[i] = 255;
        enc.write_header().unwrap().write_image_data(&data).unwrap();
        let a = inspect(
            &d,
            scene(
                json!({"type":"heightfield","size":[1,1],"thickness":decimal(1,1),"amplitude":decimal(5,2),"image":"gray.png"}),
            ),
            true,
        );
        let token = a["total"]["signed_volume"].as_number().unwrap().to_string();
        let (n, f) = token.split_once('.').unwrap_or((&token, ""));
        let digits = format!("{n}{f}").parse::<num_bigint::BigInt>().unwrap();
        assert!(digits * 10 > num_bigint::BigInt::from(10).pow(f.len() as u32))
    }
}

#[test]
fn integer_scene_geometry_exchange_reloads_and_rejects_loss() {
    let d = dir("integer-scene");
    let mut spec = cube();
    spec["parts"][0]["translate"] = json!([3, -7, 1]);
    let original = inspect(&d, spec, true);
    let save = |path: &str, limit: &str, ok| {
        cli(
            &d,
            &[
                "export",
                "test.json",
                "-o",
                path,
                "--without-maps",
                "--max-error-pm",
                limit,
            ],
            ok,
        )
    };
    let result = save("body.nm.json", "0", true);
    assert_eq!(result["reloaded"], true);
    assert_eq!(
        result["measurements"][0]["signed_volume_times_six_nm3"],
        "6000000000000000000000000000"
    );
    let bytes = fs::read(d.join("body.nm.json")).unwrap();
    let asset: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(asset["format"], "mandrel-nm-1");
    let body = &asset["parts"][0];
    assert_eq!(body["id"], "body");
    assert_eq!(body["rgb"], json!([123, 89, 67]));
    let vertices = body["vertices_nm"].as_array().unwrap();
    assert_eq!(vertices.len(), 8);
    let mut corners = std::collections::BTreeSet::new();
    for v in vertices {
        let v: [i64; 3] = serde_json::from_value(v.clone()).unwrap();
        for (x, origin) in v.into_iter().zip([3, -7, 1]) {
            assert_eq!(x.abs_diff(origin * 1_000_000_000), 500_000_000);
        }
        assert!(corners.insert(v));
    }
    assert_eq!(body["faces"].as_array().unwrap().len(), 12);
    save("body.nm.json", "0", false);
    assert_eq!(fs::read(d.join("body.nm.json")).unwrap(), bytes);
    fs::rename(d.join("body.nm.json"), d.join("renamed.nm.json")).unwrap();
    let source = scene(json!({"type":"import","path":"renamed.nm.json","node":0}));
    let reloaded = inspect(&d, source.clone(), true);
    assert_eq!(reloaded["total"], original["total"]);
    save("second.nm.json", "0", true);
    let second: Value =
        serde_json::from_slice(&fs::read(d.join("second.nm.json")).unwrap()).unwrap();
    assert_eq!(asset, second);
    let mut invalid = source;
    invalid["parts"][0]["shape"]["node"] = json!(1);
    assert_eq!(
        inspect(&d, invalid, false)["error"]["code"],
        "invalid_import"
    );
    inspect(
        &d,
        scene(json!({"type":"sphere","radius":1,"segments":7,"rings":5})),
        true,
    );
    assert_eq!(
        save("failed.nm.json", "0", false)["error"]["code"],
        "invalid_integer_asset"
    );
    assert!(!d.join("failed.nm.json").exists());
    save("sphere.nm.json", "867", true);
}

#[test]
fn native_binary_has_only_integer_streams_and_reopens_without_rounding() {
    let dir = dir("fixed-binary");
    let mut doc = cube();
    doc["materials"][0]["roughness"] = json!(1);
    let before = inspect(&dir, doc, true);
    cli(&dir, &["export", "test.json", "-o", "cube.mgb"], true);
    let bytes = fs::read(dir.join("cube.mgb")).unwrap();
    let word =
        |offset: usize| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
    assert_eq!(&bytes[..4], b"MGB\0");
    assert_eq!(word(4), 1);
    assert_eq!(word(8), bytes.len());
    let json_end = 20 + word(12);
    let h: Value = serde_json::from_slice(&bytes[20..json_end]).unwrap();
    fn check_numbers(v: &Value) {
        match v {
            Value::Array(a) => a.iter().for_each(check_numbers),
            Value::Object(m) => m.values().for_each(check_numbers),
            Value::Number(n) => assert!(n.is_i64() || n.is_u64()),
            _ => {}
        }
    }
    check_numbers(&h);
    assert_eq!(h["asset"]["format"], "mandrel-binary-1");
    assert_eq!(word(json_end) + json_end + 8, bytes.len());
    let mut count = 0;
    let mut corners = std::collections::BTreeSet::new();
    for a in h["accessors"].as_array().unwrap() {
        let k = a["componentType"].as_u64().unwrap();
        assert!(matches!(k, 0x4d51 | 5121 | 5123 | 5125));
    }
    let index = h["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .unwrap() as usize;
    let a = &h["accessors"][index];
    let v = &h["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
    assert_eq!(a["componentType"], 0x4d51);
    let data = &bytes[json_end + 8 + v["byteOffset"].as_u64().unwrap() as usize..];
    for row in data
        .chunks(v["byteStride"].as_u64().unwrap() as usize)
        .take(a["count"].as_u64().unwrap() as usize)
    {
        let p = [0, 32, 64].map(|k| num_bigint::BigInt::from_signed_bytes_le(&row[k..k + 32]));
        for x in &p {
            assert_eq!(x.magnitude(), &(num_bigint::BigUint::from(1u8) << 127usize));
        }
        corners.insert(p);
        count += 1;
    }
    assert_eq!(corners.len(), 8);
    assert_eq!(count, a["count"].as_u64().unwrap() as usize);
    let after = inspect(
        &dir,
        scene(json!({"type":"import","path":"cube.mgb","uv":"preserve"})),
        true,
    );
    assert_eq!(before["total"], after["total"]);
    let studio = |job: Value, success| {
        fs::write(dir.join("job.json"), job.to_string()).unwrap();
        cli(&dir, &["studio", "job.json"], success)
    };
    let key = json!({"node":0,"primitive":0});
    studio(
        json!([{"op":"open","path":"cube.mgb"},{"op":"save","path":"same.mgb"}]),
        true,
    );
    assert_eq!(fs::read(dir.join("same.mgb")).unwrap(), bytes);
    studio(
        json!([{"op":"open","path":"cube.mgb"},{"op":"region","key":key,"vertices":[0],"lock_boundary":false},{"op":"move","motion":{"kind":"translate","delta_mm":[1,0,0]},"weights":{"0":1}},{"op":"save","path":"edit.mgb"}]),
        true,
    );
    let edited = studio(
        json!([{"op":"open","path":"edit.mgb"},{"op":"query","key":key,"vertices":[0]}]),
        true,
    );
    assert_eq!(edited["results"][1]["count"], count);
    let out = fs::read(dir.join("edit.mgb")).unwrap();
    let end = 20 + u32::from_le_bytes(out[12..16].try_into().unwrap()) as usize;
    let new: Value = serde_json::from_slice(&out[20..end]).unwrap();
    check_numbers(&new);
    let mesh = new["nodes"][0]["mesh"].as_u64().unwrap() as usize;
    let stream = new["meshes"][mesh]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .unwrap() as usize;
    let acc = &new["accessors"][stream];
    let view = &new["bufferViews"][acc["bufferView"].as_u64().unwrap() as usize];
    let start = end
        + 8
        + view["byteOffset"].as_u64().unwrap() as usize
        + acc["byteOffset"].as_u64().unwrap_or(0) as usize;
    assert_eq!(acc["componentType"], 0x4d51);
    assert_eq!(acc["count"], count);
    let meter = num_bigint::BigInt::from(1) << 128usize;
    for i in 0..count {
        for k in 0..3 {
            let old = i * v["byteStride"].as_u64().unwrap() as usize + k * 32;
            let next = start + i * view["byteStride"].as_u64().unwrap_or(96) as usize + k * 32;
            let read =
                |b: &[u8], at: usize| num_bigint::BigInt::from_signed_bytes_le(&b[at..at + 32]);
            let original = read(data, old);
            let delta = if i == 0 && k == 0 {
                (&meter + 500) / 1000
            } else {
                num_bigint::BigInt::from(0)
            };
            assert_eq!(read(&out, next), &original + delta);
            if i == 0 {
                // Require the reported decimal to round back to the exact
                // on-disk lattice value after the metres-to-mm conversion.
                let token = edited["results"][1]["vertices"][0]["local_mm"][k]
                    .as_number()
                    .unwrap()
                    .to_string();
                let (major, minor) = token.split_once('.').unwrap_or((&token, ""));
                let numerator = format!("{major}{minor}")
                    .parse::<num_bigint::BigInt>()
                    .unwrap();
                let denominator = num_bigint::BigInt::from(10).pow(minor.len() as u32);
                let error = numerator * &meter - read(&out, next) * 1000i32 * &denominator;
                assert!(error.magnitude() * 2u32 <= *denominator.magnitude());
            }
        }
    }
    for (i, mut bad) in [
        bytes[..bytes.len() - 1].to_vec(),
        bytes.clone(),
        bytes.clone(),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 1 {
            bad[0] = 0;
        }
        if i == 2 {
            let k = json_end + 8 + v["byteOffset"].as_u64().unwrap() as usize;
            bad[k..k + 32].fill(0);
            bad[k + 31] = 128;
        }
        fs::write(dir.join("bad.mgb"), bad).unwrap();
        assert_eq!(
            inspect(
                &dir,
                scene(json!({"type":"import","path":"bad.mgb"})),
                false
            )["error"]["code"],
            "invalid_import"
        );
    }
}

#[test]
fn integer_text_mesh_roundtrip_and_refusals() {
    use num_bigint::BigInt;
    let d = dir("text");
    let mut job = cube();
    job["parts"][0]["translate"] = json!([decimal(-125, 3), decimal(25, 2), 0]);
    job["materials"][0]["roughness"] = decimal(375, 3);
    let before = inspect(&d, job, true);
    let result = cli(&d, &["export", "test.json", "-o", "shape.mobj"], true);
    assert_eq!(result["format"], "mandrel-text-1");
    let obj = fs::read_to_string(d.join("shape.mobj")).unwrap();
    let material = fs::read_to_string(d.join("shape.mmtl")).unwrap();
    assert!(obj.starts_with("MOBJ 1 128\nmtllib shape.mmtl\n"));
    assert!(material.starts_with("MMTL 1 128\n"));
    let scale = BigInt::from(1) << 128usize;
    let mut corners = std::collections::BTreeSet::new();
    let mut normal_count = 0;
    let mut uv_count = 0;
    let mut roughness_count = 0;
    let mut faces = 0;
    for line in obj.lines().chain(material.lines()) {
        let mut fields = line.split_whitespace();
        let Some(name) = fields.next() else { continue };
        if name == "f" {
            faces += 1;
        }
        if matches!(name, "v" | "vn" | "vt" | "Pr" | "Pm" | "Kd" | "Ke" | "d") {
            let words = fields
                .map(|s| {
                    let v = s.parse::<BigInt>().unwrap();
                    assert_eq!(s, v.to_string());
                    v
                })
                .collect::<Vec<_>>();
            match name {
                "v" => assert!(corners.insert(words)),
                "vn" => {
                    normal_count += 1;
                    assert_eq!(words.iter().map(|v| v * v).sum::<BigInt>(), &scale * &scale);
                }
                "vt" => {
                    uv_count += 1;
                    assert_eq!(words.len(), 2);
                    assert!(words.iter().all(|v| v >= &BigInt::from(0) && v <= &scale));
                }
                "Pr" => {
                    roughness_count += 1;
                    assert_eq!(words, [&scale * 3u8 / 8u8]);
                }
                _ => {}
            }
        }
    }
    assert_eq!((faces, normal_count, corners.len()), (12, 6, 8));
    assert!(uv_count >= 4);
    assert_eq!(roughness_count, 1);
    for x in [-5, 3] {
        for y in [-2, 6] {
            for z in [-4, 4] {
                assert!(corners.contains([x, y, z].map(|v: i32| &scale * v / 8).as_slice()));
            }
        }
    }
    // Standard exchange now supports both formats. Check that neither
    // export disturbs the exact master or loses the submitted triangles.
    for ext in ["glb", "obj"] {
        let path = format!("output.{ext}");
        cli(&d, &["export", "test.json", "-o", &path], true);
        let budget = cli(&d, &["inspect-runtime-budget", &path], true);
        assert_eq!(budget["metrics"]["triangles"], faces);
    }
    assert_eq!(fs::read_to_string(d.join("shape.mobj")).unwrap(), obj);
    assert_eq!(fs::read_to_string(d.join("shape.mmtl")).unwrap(), material);
    for ext in ["fbx", "usd"] {
        let path = format!("output.{ext}");
        assert_eq!(
            cli(&d, &["export", "test.json", "-o", &path], false)["error"]["code"],
            "invalid_output"
        );
        assert!(!d.join(&path).exists());
    }
    let spec = scene(json!({"type":"import","path":"shape.mobj","uv":"preserve"}));
    let reloaded = inspect(&d, spec.clone(), true);
    assert_eq!(before["total"], reloaded["total"]);
    let x = obj
        .split_once("\nv ")
        .unwrap()
        .1
        .split_whitespace()
        .next()
        .unwrap();
    let limit = BigInt::from(1) << 255usize;
    let invalid = [
        "1.25",
        "1e2",
        "+1",
        "-0",
        "01",
        &limit.to_string(),
        &(-limit).to_string(),
    ]
    .map(|word| obj.replacen(&format!("\nv {x} "), &format!("\nv {word} "), 1));
    for corrupted in invalid
        .into_iter()
        .chain([obj.replacen("MOBJ 1 128", "MOBJ 1 127", 1)])
    {
        assert_ne!(obj, corrupted);
        fs::write(d.join("shape.mobj"), corrupted).unwrap();
        assert_eq!(
            inspect(&d, spec.clone(), false)["error"]["code"],
            "invalid_import"
        );
    }
}
