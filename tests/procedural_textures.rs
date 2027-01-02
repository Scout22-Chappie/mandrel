//! Flat, metre-scale coupons. All measurements come from D3D11 hardware.
#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
};

fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/procedural")
        .join(std::process::id().to_string())
        .join(name);
    fs::create_dir_all(&d).unwrap();
    d
}
fn run(d: &Path, doc: &Value, op: &str, ok: bool) -> Value {
    fs::write(d.join("probe.json"), doc.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_mandrel"));
    cmd.current_dir(d).args([op, "probe.json"]);
    if op == "bake" {
        cmd.args(["--adapter", "hardware"]);
    }
    let out = cmd.output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: Value = serde_json::from_slice(if ok { &out.stdout } else { &out.stderr }).unwrap();
    if op == "bake" {
        assert_eq!(result["adapter"]["actual"], "hardware");
    }
    result
}
fn coupon(nodes: Value, outputs: Value) -> Value {
    json!({"bake":{"resolution":512,"bit_depth":16,"seed":13,"ao_samples":1,"ao_radius":decimal(3,2),"edge_width":decimal(2,3)},
      "materials":[{"id":"skin","color":[0,0,0],"self_ao_only":true,"graph":{"nodes":nodes,"outputs":outputs}}],
      "parts":[{"part_id":"sheet","material":"skin","shape":{"type":"box","size":[decimal(24,1),decimal(24,1),decimal(8,2)]}}]})
}
fn pixels(d: &Path, name: &str) -> Vec<[u16; 3]> {
    let file = fs::read(d.join(format!("probe.maps/{name}.png"))).unwrap();
    let mut r = png::Decoder::new(Cursor::new(file)).read_info().unwrap();
    let mut b = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut b).unwrap();
    assert_eq!(info.bit_depth, png::BitDepth::Sixteen);
    b.chunks_exact(info.color_type.samples() * 2)
        .map(|p| std::array::from_fn(|i| u16::from_be_bytes([p[2 * i], p[2 * i + 1]])))
        .collect()
}
#[test]
fn metric_relief_and_translation() {
    let d = dir("relief");
    let mut v = coupon(
        json!({
          "p":{"op":"world_mm"},
          "plate":{"op":"panel_grid","coord":"p","size":[610,527],"groove":17,"chamfer":12,"miter":26,"notch":12,"subdiv":1,"seed":23},
          "ramp":{"op":"component","input":"plate","axis":"y"},
          "depth":{"op":"scalar","value":12},"h":{"op":"multiply","a":"ramp","b":"depth"},
          "rim":{"op":"relief_curvature"},"cavity":{"op":"relief_ao"}
        }),
        json!({"height_mm":"h","metallic":"rim","roughness":"cavity"}),
    );
    let s = run(&d, &v, "inspect", true);
    assert_eq!(s["sampling"]["translation_independent"], false);
    assert_eq!(
        s["sampling"]["parts"]["sheet"]["bands"]["plate"]["feature_mm"],
        decimal(12, 0)
    );
    let a = run(&d, &v, "bake", true);
    let orm = pixels(&d, "orm");
    // Substantial positive and negative second differences in the interior,
    // even with a 12 mm linear ramp (a 0.075 mm probe misses the corners).
    let bright = orm.iter().filter(|p| p[2] > 6000 && p[0] > 60000).count();
    let dark = orm.iter().filter(|p| p[0] < 52000 && p[1] < 52000).count();
    assert!(
        bright > 2000 && dark > 2000,
        "{bright} convex, {dark} recessed"
    );
    let n = pixels(&d, "normal");
    let slopes = n
        .iter()
        .filter(|p| {
            p[2] > 48000
                && p[2] < 64000
                && (p[0].abs_diff(32768) > 7000 || p[1].abs_diff(32768) > 7000)
        })
        .count();
    assert!(slopes > 5000, "sloped samples {slopes}");
    v["parts"][0]["translate"] = json!([decimal(97, 3), decimal(5, 2), 0]);
    let b = run(&d, &v, "bake", true);
    assert_ne!(a["key"], b["key"]);
    assert!(b.get("reused_atlases").is_none() && b.get("resources").is_none());
    let moved = pixels(&d, "orm");
    assert!(
        orm.iter()
            .zip(moved)
            .filter(|(p, q)| p[2].abs_diff(q[2]) > 6000)
            .count()
            > 2000
    );
    v["templates"] = json!({"tile":v.as_object_mut().unwrap().remove("parts").unwrap()});
    v["parts"] = json!([]);
    v["instances"] = json!([
        {"id":"a","template":"tile","share_mesh":true},
        {"id":"b","template":"tile","share_mesh":true,"translate":[3,0,0]}
    ]);
    assert_eq!(
        run(&d, &v, "inspect", false)["error"]["code"],
        "invalid_instance"
    );
}
#[test]
fn cellular_fields_and_print() {
    let d = dir("print");
    let v = coupon(
        json!({
          "p":{"op":"local_mm"},
          "field":{"op":"voronoi","coord":"p","period":213,"dimensions":2,"jitter":decimal(82,2),"seed":112},
          "grain":{"op":"component","input":"field","axis":"z"},
          "noise":{"op":"fbm","coord":"p","period":270,"octaves":4,"gain":decimal(51,2),"lacunarity":2,"ridge":true,"seed":61},
          "hex":{"op":"hex_grid","coord":"p","pitch":160,"wall":26,"seed":43},
          "edge":{"op":"component","input":"hex","axis":"y"},
          "fill":{"op":"smooth","input":"edge","range":[-5,5]},
          "ink":{"op":"stencil","coord":"p","text":"SEC-04 // A:+.","height":175,"stroke":32,"spacing":10},
          "white":{"op":"color","srgb":[255,255,255]},
          "letters":{"op":"multiply","a":"white","b":"ink"},
          "u":{"op":"component","input":"p","axis":"x"},
          "v":{"op":"component","input":"p","axis":"y"},
          "zero":{"op":"scalar","value":0},
          "xy":{"op":"combine","x":"u","y":"v","z":"zero"},
          "angle":{"op":"scalar","value":decimal(78539816339744830961566084581987572105,38)},
          "rotated":{"op":"rotate2d","coord":"xy","angle":"angle","center":[5,10]},
          "cells":{"op":"repeat","coord":"rotated","pitch":[400,400],"stagger":decimal(5,1),"count":[4,4],"seed":8},
          "cell":{"op":"cell_id","input":"cells"},
          "grey":{"op":"multiply","a":"white","b":"cell"},
          "bore":{"op":"sdf2d","coord":"cells","shape":"ring","radius":97,"stroke":37},
          "mask":{"op":"smooth","input":"bore","range":[-6,6]},
          "dark":{"op":"invert","input":"mask"},"rings":{"op":"multiply","a":"grey","b":"dark"}
        }),
        json!({"roughness":"noise","metallic":"grain","ao":"fill","emissive":"letters","base_color":"rings"}),
    );
    let audit = run(&d, &v, "inspect", true);
    let bands = &audit["sampling"]["parts"]["sheet"]["bands"];
    assert_eq!(bands["bore"]["feature_mm"], decimal(37, 0));
    assert_eq!(bands["noise"]["feature_mm"], decimal(3375, 2));
    assert_eq!(bands["ink"]["feature_mm"], decimal(32, 0));
    run(&d, &v, "bake", true);
    let orm = pixels(&d, "orm");
    for (i, lo, hi) in [(0, 5000, 60000), (1, 12000, 48000), (2, 9000, 56000)] {
        let low = orm.iter().filter(|p| p[i] < lo).count();
        let high = orm.iter().filter(|p| p[i] > hi).count();
        assert!(
            low > 3000 && high > 3000,
            "channel {i}: {low} low, {high} high"
        );
    }
    for name in ["base_color", "emissive"] {
        let ink = pixels(&d, name).iter().filter(|p| p[0] > 44000).count();
        assert!((800..30000).contains(&ink), "{name} {ink}");
    }
}
#[test]
fn invalid_domains_and_height_feedback() {
    let d = dir("invalid");
    for node in [
        json!({"op":"fbm","coord":"p","period":30,"octaves":9,"gain":decimal(5,1),"lacunarity":2,"ridge":false,"seed":2}),
        json!({"op":"stencil","coord":"p","text":"?","height":20,"stroke":2,"spacing":1}),
        json!({"op":"sdf2d","coord":"p","shape":"rounded_rect","size":[10,10],"radius":6}),
        json!({"op":"streak","coord":"p","direction":[0,0,0],"period":20,"stretch":6,"seed":1}),
    ] {
        let v = coupon(
            json!({"p":{"op":"local_mm"},"bad":node}),
            json!({"height_mm":"bad"}),
        );
        assert_eq!(
            run(&d, &v, "inspect", false)["error"]["code"],
            "invalid_graph"
        );
    }
    let v = coupon(
        json!({"bad":{"op":"relief_ao"}}),
        json!({"height_mm":"bad"}),
    );
    assert_eq!(
        run(&d, &v, "inspect", false)["error"]["code"],
        "graph_cycle"
    );
}

fn invoke(d: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(d)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn rgb8(d: &Path, file: &str) -> Vec<u8> {
    let mut png = png::Decoder::new(Cursor::new(fs::read(d.join(file)).unwrap()))
        .read_info()
        .unwrap();
    let mut buf = vec![0; png.output_buffer_size().unwrap()];
    let info = png.next_frame(&mut buf).unwrap();
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    buf.chunks_exact(info.color_type.samples())
        .map(|px| px[0])
        .collect()
}

#[test]
fn layered_clearcoat_maps_shader_and_glb() {
    let d = dir("varnish");
    let mut doc = coupon(
        json!({
            "p":{"op":"local_mm"},"x":{"op":"component","input":"p","axis":"x"},
            "mask":{"op":"smooth","input":"x","range":[-60,60]},
            "low":{"op":"scalar","value":decimal(125,3)},"high":{"op":"scalar","value":decimal(875,3)}
        }),
        json!({"clearcoat":"low","clearcoat_roughness":"high"}),
    );
    doc["materials"][0]["graph"]["layers"] = json!([{"id":"finish","mask":"mask","blend":"mix","channels":{"clearcoat":"high","clearcoat_roughness":"low"}}]);
    doc["materials"].as_array_mut().unwrap().push(json!({"id":"primer","color":[50,60,70],"atlas":"trim","clearcoat":{"factor":decimal(4,1),"roughness":decimal(3,1)}}));
    doc["parts"].as_array_mut().unwrap().push(json!({"part_id":"edge","material":"primer","translate":[decimal(15,1),0,0],"shape":{"type":"box","size":[decimal(2,1),1,decimal(1,1)]}}));
    doc["bake"]["resolution"] = json!(256);
    for depth in [8, 16] {
        doc["bake"]["bit_depth"] = json!(depth);
        let report = run(&d, &doc, "bake", true);
        assert_eq!(
            report["atlases"]["trim"]["maps"]["clearcoat"]["color_space"],
            "linear"
        );
        let data = fs::read(d.join("probe.maps/clearcoat.png")).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(&data)).read_info().unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!(info.bit_depth as i32, depth);
        assert_eq!(info.color_type, png::ColorType::Rgb);
        let stride = depth as usize / 8;
        let mut counts = [0usize; 2];
        for p in bytes.chunks_exact(3 * stride) {
            counts[0] += usize::from(p[0] < 34 && p[stride] > 220);
            counts[1] += usize::from(p[0] > 220 && p[stride] < 34);
        }
        assert!(counts.iter().all(|&n| n > 3000), "{counts:?}");
        invoke(&d, &["export", "probe.json", "-o", "coat.mgb"]);
        let glb = fs::read(d.join("coat.mgb")).unwrap();
        let end = 20 + u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
        let gltf: Value = serde_json::from_slice(&glb[20..end]).unwrap();
        assert_eq!(gltf["extensionsUsed"], json!(["KHR_materials_clearcoat"]));
        for m in gltf["materials"].as_array().unwrap() {
            let ext = &m["extensions"]["KHR_materials_clearcoat"];
            let index = ext["clearcoatTexture"]["index"].as_u64().unwrap();
            assert_eq!(ext["clearcoatRoughnessTexture"]["index"], index);
            assert_eq!(ext["clearcoatFactor"], decimal(1, 0));
            assert_eq!(ext["clearcoatRoughnessFactor"], decimal(1, 0));
            let image = gltf["textures"][index as usize]["source"].as_u64().unwrap();
            let vi = gltf["images"][image as usize]["bufferView"]
                .as_u64()
                .unwrap();
            let view = &gltf["bufferViews"][vi as usize];
            let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
            let len = view["byteLength"].as_u64().unwrap() as usize;
            let file = if m["name"].as_str().unwrap().starts_with("skin") {
                "clearcoat.png"
            } else {
                "trim.clearcoat.png"
            };
            assert_eq!(
                &glb[start..start + len],
                fs::read(d.join("probe.maps").join(file)).unwrap()
            );
        }
    }
    for (pass, left, right) in [("clearcoat", 32, 223), ("clearcoat_roughness", 223, 32)] {
        invoke(
            &d,
            &[
                "render",
                "probe.json",
                "--adapter",
                "hardware",
                "--pass",
                pass,
                "--view",
                "front",
                "--only",
                "sheet",
                "--size",
                "128",
                "-o",
                "coat.png",
            ],
        );
        let px = rgb8(&d, "coat.png");
        assert!(px[64 * 128 + 43].abs_diff(left) <= 2 && px[64 * 128 + 81].abs_diff(right) <= 2);
    }
    doc["materials"][0]["graph"]["nodes"]["high"]["value"] = json!(decimal(12, 1));
    assert_eq!(
        run(&d, &doc, "inspect", false)["error"]["code"],
        "invalid_graph"
    );
}

#[test]
fn assembly_ao_respects_atlas_distance_and_ignores_glass() {
    let d = dir("zones");
    let mut doc = json!({"bake":{"resolution":256,"seed":113,"ao_samples":8,"ao_radius":decimal(8,2),"edge_width":decimal(2,3),
    "atlas_ao_radius":{"hull":decimal(9,1)}},
    "materials":[{"id":"plate","color":[110,132,143]},{"id":"window","opacity":decimal(1,1),"color":[120,160,190]}],
    "parts":[
     {"part_id":"cabin","material":"plate","atlas":"cabin","translate":[decimal(-11,1),0,0],"shape":{"type":"box","size":[decimal(18,1),decimal(5,2),decimal(18,1)]}},
     {"part_id":"hull","material":"plate","atlas":"hull","translate":[decimal(11,1),0,0],"shape":{"type":"box","size":[decimal(18,1),decimal(5,2),decimal(18,1)]}},
     {"part_id":"canopy","material":"window","atlas":"cover","translate":[0,decimal(6,2),0],"shape":{"type":"box","size":[decimal(42,1),decimal(2,2),2]}},
     {"part_id":"roof","material":"plate","atlas":"cover","translate":[0,decimal(25,2),0],"shape":{"type":"box","size":[decimal(42,1),decimal(5,2),2]}}
    ]});
    // The glass is just 25 mm above both panels. Only the hull radius
    // reaches the opaque baffle 200 mm beyond the receivers.
    let result = run(&d, &doc, "bake", true);
    let min_ao =
        |atlas: &str| result["atlases"][atlas]["statistics"]["ranges"]["orm"]["min"][0].scaled(100);
    assert!(min_ao("hull") < 50);
    assert!(min_ao("cabin") > 99);
    for bad in [decimal(0, 0), decimal(-2, 1)] {
        doc["bake"]["atlas_ao_radius"]["unknown"] = json!(bad);
        assert_eq!(
            run(&d, &doc, "inspect", false)["error"]["code"],
            "invalid_bake"
        );
    }
    doc["bake"]["atlas_ao_radius"]["unknown"] = json!(decimal(4, 1));
    assert_eq!(
        run(&d, &doc, "inspect", false)["error"]["code"],
        "missing_atlas"
    );
}

#[test]
fn deep_luminaire_does_not_shadow_itself() {
    let d = dir("luminaire");
    let mut doc = json!({"studio_yaw_deg":6,
        "materials":[{"id":"panel","color":[145,134,112]},{"id":"light","color":[255,220,188],"emissive":[255,223,191]}],
        "parts":[{"part_id":"deck","material":"panel","translate":[0,decimal(-5,2),0],"shape":{"type":"box","size":[6,decimal(1,1),6]}},
        {"part_id":"fixture","material":"light","translate":[0,2,0],"shape":{"type":"box","size":[1,decimal(3,2),decimal(43,2)]}}]});
    let frame = |v: &Value| {
        fs::write(d.join("room.json"), v.to_string()).unwrap();
        invoke(
            &d,
            &[
                "render",
                "room.json",
                "--view",
                "macro",
                "--camera",
                "0,1,1,0,45",
                "--fov",
                "64",
                "--size",
                "128",
                "--adapter",
                "hardware",
                "--downlights",
                "light",
                "-o",
                "room.png",
            ],
        );
        rgb8(&d, "room.png")[64 * 128 + 64]
    };
    let thin = frame(&doc);
    doc["parts"][1]["shape"]["size"][1] = json!(decimal(24, 2));
    let thick = frame(&doc);
    assert!(thin.abs_diff(thick) <= 1, "thin {thin}, thick {thick}");
    // A return flange below the centre has an upward-facing surface.
    // Unlike a solid box its self-shadow cannot disappear via backface culling.
    doc["parts"][1]["shape"] = json!({"type":"extrude","height":decimal(43,2),
        "points":[[decimal(-5,1),decimal(-12,2)],[decimal(5,1),decimal(-12,2)],[decimal(5,1),decimal(-8,2)],[decimal(-45,2),decimal(-8,2)],[decimal(-45,2),decimal(8,2)],[decimal(5,1),decimal(8,2)],[decimal(5,1),decimal(12,2)],[decimal(-5,1),decimal(12,2)]]});
    doc["parts"][1]["rotate_deg"] = json!([90, 0, 0]);
    let channel = frame(&doc);
    assert!(
        channel.abs_diff(thin) <= 1,
        "thin {thin}, channel {channel}"
    );
    doc["parts"].as_array_mut().unwrap().push(json!({"part_id":"shade","material":"panel","translate":[0,decimal(15,1),0],"shape":{"type":"box","size":[1,decimal(8,2),1]}}));
    assert!(frame(&doc) + 12 < thick);
}
