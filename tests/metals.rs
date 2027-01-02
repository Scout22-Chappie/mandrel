//! All probes are authored here and baked on D3D11 hardware.
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
};

// Direction components have denominator 65535. Compare squared lengths
// after clearing denominators, preserving strict open endpoints.
const SCALE: i128 = 65535;
fn flow_sample(px: &[u8; 6]) -> (i128, i128, i128) {
    let word = |i: usize| i128::from(u16::from_be_bytes([px[i], px[i + 1]]));
    (2 * word(0) - SCALE, 2 * word(2) - SCALE, word(4))
}

fn dir(name: &str) -> PathBuf {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/metals")
        .join(std::process::id().to_string())
        .join(name);
    fs::create_dir_all(&p).unwrap();
    p
}
fn run(d: &Path, args: &[&str], success: bool) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(d)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        o.status.success(),
        success,
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(if success { &o.stdout } else { &o.stderr }).unwrap()
}
fn write(d: &Path, v: &Value) {
    fs::write(d.join("ramp.json"), serde_json::to_vec(v).unwrap()).unwrap()
}
fn fixture() -> Value {
    json!({"bake":{"seed":43,"resolution":256,"ao_samples":1,"ao_radius":decimal(1,2),"edge_width":decimal(1,3)},"studio_yaw_deg":13,"materials":[{"id":"copper","color":[203,124,91],"roughness":decimal(18,2),"metallic":1,"edge_tint":[246,201,165],"anisotropy":{"flow":"linear","strength":decimal(72,2)},"graph":{"nodes":{"p":{"op":"local_mm"},"x":{"op":"component","input":"p","axis":"x"},"h":{"op":"wave","input":"x","period":108},"v":{"op":"scalar","value":decimal(1,1)},"m":{"op":"multiply","a":"h","b":"v"}},"outputs":{"height_mm":"m"}}}],"parts":[{"part_id":"ramp","material":"copper","shape":{"type":"box","size":[decimal(8,2),decimal(8,2),decimal(1,2)],"bevel":{"radius":decimal(3,3),"segments":5}}}]})
}
fn png(b: &[u8]) -> (png::OutputInfo, Vec<u8>) {
    let mut r = png::Decoder::new(Cursor::new(b)).read_info().unwrap();
    let mut bytes = vec![0; r.output_buffer_size().unwrap()];
    let i = r.next_frame(&mut bytes).unwrap();
    (i, bytes)
}
fn bake(d: &Path, v: &Value) -> Value {
    write(d, v);
    run(d, &["bake", "ramp.json", "--adapter", "hardware"], true)
}
fn render(d: &Path, pass: &str) -> Vec<u8> {
    let mut args = vec![
        "render",
        "ramp.json",
        "--size",
        "144",
        "--adapter",
        "hardware",
        "--pass",
        pass,
        "-o",
        "view.png",
    ];
    if pass == "shaded" {
        // The projection of the eye onto a head-on planar coupon is zero.
        // Use the same oblique view for both test renders.
        args.extend([
            "--view",
            "macro",
            "--camera",
            "0,0,0,-26,22",
            "--span",
            "0.114",
            "--lens-mm",
            "75",
        ]);
    } else {
        args.extend(["--view", "front"]);
    }
    let r = run(d, &args, true);
    assert_eq!(r["adapter"]["actual"], "hardware");
    let (i, px) = png(&fs::read(d.join("view.png")).unwrap());
    px.chunks_exact(i.color_type.samples())
        .flat_map(|q| [q[0], q[1], q[2]])
        .collect()
}
#[test]
fn bit_depth_and_flow_reject_invalid_input() {
    let d = dir("boundary");
    for bad in [
        json!(7),
        json!(12),
        json!(32),
        json!(-1),
        json!(null),
        json!("16"),
        json!(decimal(81, 1)),
    ] {
        let mut v = fixture();
        v["bake"]["bit_depth"] = bad;
        write(&d, &v);
        assert_eq!(
            run(&d, &["inspect", "ramp.json"], false)["error"]["code"],
            "invalid_bake"
        );
    }
    let mut bad = fixture();
    bad["materials"][0]["anisotropy"]["strength"] = json!(decimal(101, 2));
    write(&d, &bad);
    assert_eq!(
        run(&d, &["inspect", "ramp.json"], false)["error"]["code"],
        "invalid_material"
    );
    bad["materials"][0]
        .as_object_mut()
        .unwrap()
        .remove("anisotropy");
    bad["materials"][0]["graph"]["outputs"]["anisotropy_rotation"] = json!("v");
    write(&d, &bad);
    assert_eq!(
        run(&d, &["inspect", "ramp.json"], false)["error"]["code"],
        "invalid_graph"
    );
}
#[test]
fn native_png_precision_glb_and_tangent_rotation() {
    let d = dir("ramp");
    let mut v = fixture();
    v["materials"][0]["graph"]["nodes"]["angle"] = json!({"op":"scalar","value":0});
    v["materials"][0]["graph"]["outputs"]["anisotropy_rotation"] = json!("angle");
    v["materials"][0]["graph"]["nodes"]["power"] = json!({"op":"scalar","value":decimal(72,2)});
    v["materials"][0]["graph"]["outputs"]["anisotropy"] = json!("power");
    let mut keys = Vec::new();
    let mut first = Vec::new();
    let mut axis = Vec::new();
    v["materials"][0]["emissive"] = json!([12, 32, 49]);
    for depth in [16, 8] {
        if depth == 8 {
            v["bake"]["bit_depth"] = json!(8);
        }
        let report = bake(&d, &v);
        assert_eq!(report["bit_depth"], depth);
        keys.push(report["key"].clone());
        let file = |n: &str| fs::read(d.join("ramp.maps").join(format!("{n}.png"))).unwrap();
        for name in [
            "base_color",
            "orm",
            "normal",
            "geometry",
            "anisotropy",
            "emissive",
            "ao",
            "roughness",
        ] {
            assert_eq!(file(name)[24], depth);
        }
        let (info, raw) = png(&file("normal"));
        assert_eq!(info.color_type, png::ColorType::Rgb);
        let mut red = BTreeSet::new();
        for p in raw.chunks_exact(3 * depth as usize / 8) {
            let x = if depth == 8 {
                u16::from(p[0]) * 257
            } else {
                u16::from_be_bytes([p[0], p[1]])
            };
            if x.abs_diff(32768) < 256 {
                red.insert(x);
            }
        }
        if depth == 16 {
            assert!(red.len() > 50, "{}", red.len());
            let (_, flow) = png(&file("anisotropy"));
            axis = flow.clone();
            let mut active = 0;
            for p in flow.as_chunks::<6>().0 {
                let (x, y, strength) = flow_sample(p);
                if strength * 10 > 7 * SCALE {
                    // |strength - 18/25| < 1/50000
                    assert!((25 * strength - 18 * SCALE).abs() * 2000 < SCALE);
                    let squared = (x * x + y * y) * 20000i128.pow(2);
                    if (19999 * SCALE).pow(2) < squared && squared < (20001 * SCALE).pow(2) {
                        active += 1;
                    }
                }
            }
            assert!(active > 5000);
        } else {
            assert_eq!(red.len(), 2)
        }
        let c = render(&d, "base_color");
        for (actual, expected) in c[3 * (72 * 144 + 72)..].iter().zip([203u8, 124, 91]) {
            assert!(actual.abs_diff(expected) <= 1);
        }
        let glow = render(&d, "emissive");
        for (actual, expected) in glow[3 * (72 * 144 + 72)..].iter().zip([12u8, 32, 49]) {
            assert!(actual.abs_diff(expected) <= 1);
        }
        run(&d, &["export", "ramp.json", "-o", "ramp.mgb"], true);
        let bytes = fs::read(d.join("ramp.mgb")).unwrap();
        let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
        let ext = &doc["materials"][0]["extensions"]["KHR_materials_anisotropy"];
        assert_eq!(ext["anisotropyStrength"], json!(1));
        assert!(
            doc["extensionsUsed"]
                .as_array()
                .unwrap()
                .contains(&json!("KHR_materials_anisotropy"))
        );
        let slot = ext["anisotropyTexture"]["index"].as_u64().unwrap() as usize;
        assert_eq!(doc["images"][slot]["name"], "anisotropy");
        for image in doc["images"].as_array().unwrap() {
            let view = &doc["bufferViews"][image["bufferView"].as_u64().unwrap() as usize];
            let i = n + 28 + view["byteOffset"].as_u64().unwrap() as usize;
            let len = view["byteLength"].as_u64().unwrap() as usize;
            assert_eq!(file(image["name"].as_str().unwrap()), bytes[i..i + len]);
        }
        if depth == 16 {
            first = render(&d, "shaded");
        }
    }
    assert_ne!(keys[0], keys[1]);
    v["bake"]["bit_depth"] = json!(16);
    v["materials"][0]["graph"]["nodes"]["angle"]["value"] =
        json!(decimal(157079632679489661923132169163975144210, 38));
    bake(&d, &v);
    let (_, rotated) = png(&fs::read(d.join("ramp.maps/anisotropy.png")).unwrap());
    let mut orthogonal = 0;
    for (a, b) in axis
        .as_chunks::<6>()
        .0
        .iter()
        .zip(rotated.as_chunks::<6>().0)
    {
        let (x, y, strength) = flow_sample(a);
        if strength * 10 > 7 * SCALE && (x * x + y * y) * 10000i128.pow(2) > (9999 * SCALE).pow(2) {
            let (rx, ry, r) = flow_sample(b);
            assert_eq!(strength, r);
            assert!((rx + y).abs() * 20000 < SCALE && (ry - x).abs() * 20000 < SCALE);
            orthogonal += 1;
        }
    }
    assert!(orthogonal > 5000);
    let second = render(&d, "shaded");
    let diff = first
        .iter()
        .zip(second)
        .filter(|(a, b)| a.abs_diff(*b) > 4)
        .count();
    assert!(
        diff > 144 * 144 / 4,
        "rotated highlight changed only {diff} channels"
    );
    let path = d.join("ramp.maps/manifest.json");
    let mut m: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    m["bit_depth"] = json!(8);
    fs::write(&path, m.to_string()).unwrap();
    assert_eq!(
        run(&d, &["export", "ramp.json", "-o", "bad.mgb"], false)["error"]["code"],
        "stale_bake"
    );
}

#[test]
fn white_furnace_restores_rough_conductor_energy() {
    let d = dir("furnace");
    let rough = [
        decimal(3, 2),
        decimal(30, 2),
        decimal(45, 2),
        decimal(65, 2),
        decimal(94, 2),
    ];
    let mut v = json!({"studio_yaw_deg":0,"parts":[],"materials":[]});
    for (i, r) in rough.iter().enumerate() {
        let id = format!("m{i}");
        v["materials"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":id,"color":[255,255,255],"metallic":1,"roughness":r}));
        v["parts"].as_array_mut().unwrap().push(json!({"part_id":id,"material":id,"translate":[decimal(i as i128 - 2,1),0,0],"shape":{"type":"box","size":[decimal(98,3),decimal(12,2),decimal(2,2)]}}));
    }
    write(&d, &v);
    let pixels = render(&d, "furnace");
    let mut last = 255;
    for x in [22, 47, 72, 97, 122] {
        let i = 3 * (72 * 144 + x);
        let (single, multi, e) = (pixels[i], pixels[i + 1], pixels[i + 2]);
        assert!(
            single <= last && single.abs_diff(e) <= 1 && multi >= 253 && multi >= single,
            "{x}: {single}/{multi}/{e}"
        );
        last = single;
    }
    assert!(last < 150);
}
