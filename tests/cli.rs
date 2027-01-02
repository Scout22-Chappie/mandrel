use compare::{Amount, Measure};
use exact::decimal;
#[path = "exact/angles.rs"]
mod angles;
use num_bigint::BigInt;
use serde_json::{Value, json};
#[path = "cli/cloth.rs"]
mod cloth;
#[path = "exact/compare.rs"]
mod compare;
mod exact;
#[path = "exact/frozen.rs"]
mod frozen;
#[path = "cli/motion.rs"]
mod motion;
#[path = "cli/rebuild.rs"]
mod rebuild;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{BufReader, Cursor},
    path::PathBuf,
    process::{Command, Output},
};

const LAMP: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/models/01_desk_lamp/lamp.json");

fn work(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/cli-tests")
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        })
        .join(name);
    fs::create_dir_all(&path).unwrap();
    path
}

fn cli(test: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(work(test))
        .args(args)
        .output()
        .unwrap()
}

fn run(test: &str, args: &[&str]) -> Value {
    let out = cli(test, args);
    assert!(
        out.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn read_png(test: &str, name: &str, width: usize) -> Vec<u8> {
    let bytes = fs::read(work(test).join(name)).unwrap();
    let mut decoder = png::Decoder::new(BufReader::new(Cursor::new(bytes)))
        .read_info()
        .unwrap();
    let mut pixels = vec![0u8; decoder.output_buffer_size().unwrap()];
    let info = decoder.next_frame(&mut pixels).unwrap();
    assert_eq!((info.width, info.height), (width as u32, width as u32));
    assert_eq!(info.color_type, png::ColorType::Rgb);
    assert_eq!(info.bit_depth, png::BitDepth::Eight);
    pixels
}

fn lamp_render(test: &str, adapter: &str, pass: &str) -> (Value, Vec<u8>) {
    // Odd tile size exercises padded staging RowPitch.
    let report = run(
        test,
        &[
            "render",
            LAMP,
            "-o",
            "sheet.png",
            "--view",
            "multiview",
            "--pass",
            pass,
            "--adapter",
            adapter,
            "--size",
            "321",
        ],
    );
    assert_eq!(report["adapter"]["requested"], adapter);
    assert_eq!(report["adapter"]["debug_layer"], cfg!(debug_assertions));
    assert!(!report["adapter"]["name"].as_str().unwrap().is_empty());
    assert_eq!(report["pass"], pass);
    assert_eq!(report["width"], 642);
    assert_eq!(report["height"], 642);
    let pixels = read_png(test, "sheet.png", 642);
    (report, pixels)
}

fn count_visible(report: &Value, pixels: &[u8]) {
    let spec: Value = serde_json::from_slice(&fs::read(LAMP).unwrap()).unwrap();
    let parts = report["parts"].as_object().unwrap();
    assert_eq!(parts.len(), spec["parts"].as_array().unwrap().len());
    let mut hist = BTreeMap::<[u8; 3], [usize; 4]>::new();
    for (i, &rgb) in pixels.as_chunks::<3>().0.iter().enumerate() {
        if rgb == [0; 3] {
            continue;
        }
        let tile = (i % 642) / 321 + 2 * ((i / 642) / 321);
        hist.entry(rgb).or_default()[tile] += 1;
    }
    assert_eq!(hist.len(), parts.len());
    let mut expected = 0;
    let mut colors = BTreeSet::new();
    for p in spec["parts"].as_array().unwrap() {
        let id = p["part_id"].as_str().unwrap();
        let part = &parts[id];
        let color: [u8; 3] = serde_json::from_value(part["color_rgb8"].clone()).unwrap();
        assert!(colors.insert(color), "{id} shares an ID color");
        let counts = hist
            .get(&color)
            .unwrap_or_else(|| panic!("{id} is missing from the PNG"));
        for (name, n) in ["front", "right", "top", "iso"].into_iter().zip(counts) {
            assert_eq!(part["pixels_by_view"][name], *n, "{name}/{id}");
        }
        let total: usize = counts.iter().sum();
        assert_eq!(part["visible_pixels"], total);
        assert!(total > 0, "{id} is invisible");
        let foreground = i128::from(report["foreground_pixels"].as_u64().unwrap());
        for (name, den) in [
            ("frame_fraction", 642 * 642),
            ("foreground_fraction", foreground),
        ] {
            let scale = 10i128.pow(12);
            let residual = part[name].scaled(den * scale) - Amount::from(total as i128 * scale);
            assert!(residual > -den && residual < den);
        }
        expected += total;
    }
    assert_eq!(report["foreground_pixels"], expected);
}

#[test]
fn warp_all_passes_have_real_foreground_in_each_view_and_exact_id_coverage() {
    let mut outputs = BTreeSet::new();
    for pass in ["shaded", "normal", "wireframe", "depth", "part_id"] {
        let (report, pixels) = lamp_render("warp", "warp", pass);
        assert_eq!(report["adapter"]["actual"], "warp");
        let mut hits = [0usize; 4];
        let background = &pixels[..3];
        for (i, rgb) in pixels.as_chunks::<3>().0.iter().enumerate() {
            if rgb != background && rgb != &[0, 0, 0] {
                hits[(i % 642) / 321 + 2 * ((i / 642) / 321)] += 1;
                if pass == "depth" {
                    assert!(rgb[0] == rgb[1] && rgb[1] == rgb[2]);
                }
            }
        }
        for (tile, name) in ["front", "right", "top", "iso"].into_iter().enumerate() {
            let view = &report["views"][tile];
            assert_eq!(view["camera"]["name"], *name);
            assert!(
                hits[tile] > 1500 && hits[tile] < 321 * 321 / 2,
                "{pass}/{name} {}",
                hits[tile]
            );
            assert!(view["nonblack_foreground_pixels"].as_u64().unwrap() > 1500);
        }
        if pass == "part_id" {
            count_visible(&report, &pixels);
            let (again, other) = lamp_render("warp", "warp", pass);
            assert_eq!(report, again);
            assert!(pixels == other);
        }
        assert!(outputs.insert(pixels), "identical result from two passes");
    }
}

#[test]
fn auto_selects_hardware_when_present_and_explicit_hardware_never_falls_back() {
    let (auto, pixels) = lamp_render("auto", "auto", "part_id");
    count_visible(&auto, &pixels);
    if auto["adapter"]["actual"] == "warp" {
        let failure = cli(
            "auto",
            &[
                "render",
                LAMP,
                "-o",
                "explicit.png",
                "--adapter",
                "hardware",
            ],
        );
        assert!(!failure.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&failure.stderr).unwrap()["error"]["code"],
            "no_hardware"
        );
    } else {
        let (hw, pixels) = lamp_render("auto", "hardware", "part_id");
        assert_eq!(hw["adapter"]["actual"], "hardware");
        assert_eq!(hw["adapter"]["name"], auto["adapter"]["name"]);
        count_visible(&hw, &pixels);
    }
}

const BOXES: &str = r#"{"materials":[{"id":"white","color":[255,255,255]}],"parts":[
    {"part_id":"outer","shape":{"type":"box","size":[2,2,2]},"material":"white"},
    {"part_id":"hidden","shape":{"type":"box","size":[1,1,1]},"material":"white"}
]}"#;

#[test]
fn occluded_parts_are_counted_as_zero_and_six_axis_normals_point_outward() {
    let dir = work("views");
    fs::write(dir.join("boxes.json"), BOXES).unwrap();
    let render = |pass, view| {
        run(
            "views",
            &[
                "render",
                "boxes.json",
                "-o",
                "view.png",
                "--pass",
                pass,
                "--adapter",
                "hardware",
                "--size",
                "65",
                "--view",
                view,
            ],
        )
    };
    let report = render("part_id", "orbit");
    assert_eq!(report["views"].as_array().unwrap().len(), 4);
    assert_eq!(report["parts"]["hidden"]["visible_pixels"], 0);
    assert_eq!(
        report["parts"]["outer"]["visible_pixels"],
        report["foreground_pixels"]
    );
    let internal = run(
        "views",
        &[
            "render",
            "boxes.json",
            "--adapter",
            "hardware",
            "--pass",
            "part_id",
            "--only",
            "hidden",
            "--view",
            "front",
            "--size",
            "65",
            "-o",
            "inside.png",
        ],
    );
    assert_eq!(internal["only"], json!(["hidden"]));
    assert_eq!(internal["parts"]["outer"]["visible_pixels"], 0);
    assert_eq!(
        internal["parts"]["hidden"]["visible_pixels"],
        internal["foreground_pixels"]
    );
    assert_eq!(
        internal["parts"]["hidden"]["color_rgb8"],
        report["parts"]["hidden"]["color_rgb8"]
    );
    rejection(
        "views",
        &[
            "render",
            "boxes.json",
            "--only",
            "absent",
            "-o",
            "unused.png",
        ],
        "missing_part",
    );
    for (name, axis, sign) in [
        ("front", 2, 255),
        ("back", 2, 0),
        ("top", 1, 255),
        ("bottom", 1, 0),
        ("right", 0, 255),
        ("left", 0, 0),
    ] {
        render("normal", name);
        let rgb = read_png("views", "view.png", 65);
        let pixel = rgb.as_chunks::<3>().0[32 * 65 + 32];
        for (i, value) in pixel.into_iter().enumerate() {
            if i == axis {
                assert_eq!(value, sign, "{name}");
            } else {
                assert!(value.abs_diff(128) <= 1, "{name}");
            }
        }
    }
}

#[test]
fn inspect_export_and_machine_readable_failures() {
    let test = "assets";
    let dir = work(test);
    let metrics = run(test, &["inspect", LAMP]);
    assert!(metrics.get("adapter").is_none());
    assert_eq!(metrics["total"]["watertight"], true);
    assert_eq!(metrics["total"]["invalid_normals"], 0);
    assert_eq!(metrics["total"]["non_watertight_edges"], 0);
    assert_eq!(metrics["total"]["degenerate_triangles"], 0);
    let parts = metrics["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 35);
    assert_eq!(metrics["total"]["vertices"], 9304);
    assert_eq!(metrics["total"]["triangles"], 18508);
    assert_eq!(metrics["uv"]["islands"], 292);
    let ids: BTreeSet<_> = parts
        .iter()
        .map(|p| p["part_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), parts.len());
    for required in [
        "base",
        "weight_ring",
        "lower_arm",
        "upper_arm",
        "shoulder",
        "elbow",
        "shade",
        "bulb",
    ] {
        assert!(ids.contains(required));
    }
    let triangles = metrics["total"]["triangles"].as_u64().unwrap() as usize;
    assert_eq!(metrics, run(test, &["inspect", LAMP]));
    run(test, &["export", LAMP, "-o", "lamp.mobj"]);
    let obj = fs::read_to_string(dir.join("lamp.mobj")).unwrap();
    assert_eq!(
        obj.lines().filter(|s| s.starts_with("f ")).count(),
        triangles
    );
    assert_eq!(
        obj.lines()
            .filter_map(|s| s.strip_prefix("o "))
            .collect::<BTreeSet<_>>(),
        ids
    );
    assert_eq!(
        obj.lines().filter(|s| s.starts_with("v ")).count() as u64,
        metrics["total"]["vertices"].as_u64().unwrap()
    );
    let mtl = fs::read_to_string(dir.join("lamp.mmtl")).unwrap();
    assert!(mtl.contains("map_Kd lamp.maps/base_color.png"));
    assert!(mtl.contains("map_Bump lamp.maps/normal.png"));
    assert!(obj.lines().any(|line| line.starts_with("vt ")));
    for name in [
        "ao",
        "roughness",
        "metallic",
        "emissive",
        "normal",
        "base_color",
    ] {
        let png = fs::read(dir.join(format!("lamp.maps/{name}.png"))).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }
    for m in metrics["materials"].as_array().unwrap() {
        assert!(mtl.contains(&format!("newmtl {}\n", m["id"].as_str().unwrap())));
    }
    run(test, &["export", LAMP, "-o", "lamp.mgb"]);
    let data = fs::read(dir.join("lamp.mgb")).unwrap();
    run(test, &["export", LAMP, "-o", "repeat.mgb"]);
    assert!(data == fs::read(dir.join("repeat.mgb")).unwrap());
    let u32at = |i| u32::from_le_bytes(data[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(&data[..4], b"MGB\0");
    assert_eq!(u32at(4), 1);
    assert_eq!(u32at(8), data.len());
    assert_eq!(&data[16..20], b"JSON");
    let end = 20 + u32at(12);
    let gltf: Value = serde_json::from_slice(&data[20..end]).unwrap();
    assert_eq!(&data[end + 4..end + 8], b"BIN\0");
    assert_eq!(u32at(end) + end + 8, data.len());
    assert_eq!(gltf["buffers"][0]["byteLength"], u32at(end));
    assert_eq!(gltf["nodes"].as_array().unwrap().len(), parts.len());
    let binary = &data[end + 8..];
    let view = |i: usize| {
        let v = &gltf["bufferViews"][i];
        let offset = v["byteOffset"].as_u64().unwrap() as usize;
        &binary[offset..offset + v["byteLength"].as_u64().unwrap() as usize]
    };
    let atlas_dir = PathBuf::from(LAMP).with_extension("maps");
    for (i, name) in ["base_color", "normal", "orm", "emissive"]
        .into_iter()
        .enumerate()
    {
        let img = &gltf["images"][i];
        assert_eq!(img["name"], name);
        assert_eq!(img["mimeType"], "image/png");
        let png = view(img["bufferView"].as_u64().unwrap() as usize);
        assert!(png == fs::read(atlas_dir.join(format!("{name}.png"))).unwrap());
    }
    for m in gltf["materials"].as_array().unwrap() {
        assert_eq!(
            m["occlusionTexture"]["index"],
            m["pbrMetallicRoughness"]["metallicRoughnessTexture"]["index"]
        );
        assert_eq!(m["normalTexture"]["index"], 1);
        let slot = metrics["materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == m["name"])
            .unwrap();
        if slot["emissive"] == json!([0, 0, 0]) {
            assert!(m.get("emissiveTexture").is_none());
        } else {
            assert_eq!(m["emissiveTexture"]["index"], 3);
        }
    }
    for (i, p) in parts.iter().enumerate() {
        let node = &gltf["nodes"][i];
        assert_eq!(node["extras"]["part_id"], p["part_id"]);
        let primitive = &gltf["meshes"][i]["primitives"][0];
        let indices = primitive["indices"].as_u64().unwrap() as usize;
        let accessor = |i: usize| &gltf["accessors"][i];
        let uv = accessor(primitive["attributes"]["TEXCOORD_0"].as_u64().unwrap() as usize);
        let tangent = accessor(primitive["attributes"]["TANGENT"].as_u64().unwrap() as usize);
        assert_eq!(uv["type"], "VEC2");
        assert_eq!(tangent["type"], "VEC4");
        let vertices = view(uv["bufferView"].as_u64().unwrap() as usize);
        let indices_bin = view(accessor(indices)["bufferView"].as_u64().unwrap() as usize);
        assert_eq!(uv["componentType"], 0x4d51);
        assert_eq!(tangent["componentType"], 0x4d51);
        let stride = gltf["bufferViews"][uv["bufferView"].as_u64().unwrap() as usize]["byteStride"]
            .as_u64()
            .unwrap() as usize;
        assert_eq!(stride, 12 * 32);
        let mut twice_area = BigInt::from(0);
        for tri in indices_bin.as_chunks::<12>().0 {
            let [a, b, c] = [0, 4, 8].map(|corner| {
                let idx = u32::from_le_bytes(tri[corner..corner + 4].try_into().unwrap()) as usize;
                let address = idx * stride + uv["byteOffset"].as_u64().unwrap() as usize;
                [address, address + 32].map(|k| BigInt::from_signed_bytes_le(&vertices[k..k + 32]))
            });
            let det = (&b[0] - &a[0]) * (&c[1] - &a[1]) - (&b[1] - &a[1]) * (&c[0] - &a[0]);
            assert_ne!(det, BigInt::from(0));
            twice_area += BigInt::from(det.magnitude().clone());
        }
        let unit = 10i128.pow(10);
        let delta = Amount::from((twice_area * unit, BigInt::from(1) << 257usize))
            - p["uv"]["coverage"].scaled(unit);
        assert!(
            delta > -1 && delta < 1,
            "{} exported UV seam mismatch",
            p["part_id"]
        );
        assert_eq!(
            gltf["accessors"][indices]["count"],
            p["triangles"].as_u64().unwrap() * 3
        );
        if let Some(name) = p["parent"].as_str() {
            let parent = parts.iter().position(|p| p["part_id"] == name).unwrap();
            assert!(
                gltf["nodes"][parent]["children"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(i))
            );
        }
    }
    fs::write(dir.join("bad.json"), BOXES.replace("[2,2,2]", "[0,2,2]")).unwrap();
    for (args, code) in [
        (vec!["inspect", "bad.json"], "invalid_dimension"),
        (vec!["export", LAMP, "-o", "x.stl"], "invalid_output"),
        (
            vec!["render", LAMP, "-o", "x.png", "--adapter", "other"],
            "invalid_arguments",
        ),
        (
            vec!["inspect", LAMP, "--adapter", "warp"],
            "invalid_arguments",
        ),
        (
            vec!["render", LAMP, "-o", "x.png", "--size", "0"],
            "invalid_arguments",
        ),
    ] {
        let out = cli(test, &args);
        assert!(!out.status.success() && out.stdout.is_empty());
        let error = serde_json::from_slice::<Value>(&out.stderr).unwrap();
        assert_eq!(error["error"]["code"], code);
        if code == "invalid_dimension" {
            assert_eq!(error["error"]["part_id"], "outer");
        }
    }
}

fn rejection(test: &str, args: &[&str], code: &str) -> Value {
    let o = cli(test, args);
    assert!(!o.status.success() && o.stdout.is_empty(), "{args:?}");
    let err = serde_json::from_slice::<Value>(&o.stderr).unwrap();
    assert_eq!(err["error"]["code"], code, "{err}");
    err
}

fn textured_sample() -> Value {
    json!({
        "bake":{"resolution":256,"seed":3752,"ao_samples":8,"ao_radius":decimal(72,3),"edge_width":decimal(3,3)},
        "materials":[
            {"id":"gold","color":[221,169,93],"metallic":decimal(8,1),"roughness":decimal(36,2),
             "finish":{"id":"tool","pattern":"knurl","period_mm":6,"relief_mm":decimal(32,2),"roughness_variation":decimal(24,2)},
             "patina":{"id":"age","wear":decimal(65,2),"dirt":decimal(72,2),"scratches":decimal(34,2),"oil":decimal(3,1),"oxide":decimal(72,2)}},
            {"id":"ceramic","color":[234,222,196],"emissive":[141,80,24]}
        ],
        "parts":[
            {"part_id":"base","material":"gold","shape":{"type":"box","size":[decimal(1,1),decimal(3,2),decimal(8,2)]},
             "decal":{"id":"mark","text":"ARC","center":[0,0,decimal(4,2)],"right":[1,0,0],"up":[0,1,0],"height_mm":15,"engraving_mm":decimal(15,2),"color":[255,250,221]}},
            {"part_id":"cap","material":"ceramic","translate":[0,decimal(35,3),0],
             "shape":{"type":"cylinder","radius":decimal(24,3),"height":decimal(4,2),"segments":8},
             "high":{"cage":decimal(1,2),"shape":{"type":"cone","radius":decimal(30,3),"top_radius":decimal(25,3),"height":decimal(4,2),"segments":48}}}
        ]
    })
}

#[test]
fn hardware_uv_rasterization_rays_maps_macro_and_stale_input() {
    let test = "texture";
    let dir = work(test);
    let write =
        |s: &Value| fs::write(dir.join("scene.json"), serde_json::to_vec(s).unwrap()).unwrap();
    let mut sample = textured_sample();
    write(&sample);
    let cmd = ["bake", "scene.json", "--adapter", "hardware"];
    let a = run(test, &cmd);
    let b = run(test, &cmd);
    assert_eq!(a, b, "fixed seed and device must reproduce every map");
    assert_eq!(a["adapter"]["actual"], "hardware");
    let stats = &a["statistics"];
    assert!(stats["covered_texels"].as_u64().unwrap() > 16000);
    assert!(stats["parts"]["base"]["decal_texels"].as_u64().unwrap() > 50);
    assert_eq!(
        stats["parts"]["cap"]["covered_texels"],
        stats["parts"]["cap"]["high_hits"]
    );
    assert!(stats["parts"]["cap"]["high_hits"].as_u64().unwrap() > 1000);
    let ranges = &stats["ranges"];
    for (key, channel) in [
        ("normal", 0),
        ("normal", 1),
        ("orm", 0),
        ("orm", 1),
        ("orm", 2),
        ("geometry", 0),
        ("geometry", 1),
        ("geometry", 2),
        ("emissive", 0),
    ] {
        let range = &ranges[key];
        assert!(
            range["max_rgb8"][channel].as_i64().unwrap()
                - range["min_rgb8"][channel].as_i64().unwrap()
                > 15,
            "flat {key}/{channel}: {range}"
        );
    }
    let macro_args = |pass: &str| {
        run(
            test,
            &[
                "render",
                "scene.json",
                "--adapter",
                "hardware",
                "--view",
                "macro",
                "--part",
                "cap",
                "--from",
                "front",
                "--size",
                "97",
                "--pass",
                pass,
                "-o",
                "detail.png",
            ],
        )
    };
    let mut outputs = BTreeSet::new();
    for pass in [
        "shaded",
        "uv_checker",
        "base_color",
        "tangent_normal",
        "roughness",
        "metallic",
        "ao",
        "curvature",
        "thickness",
        "emissive",
        "view_normal",
    ] {
        let report = macro_args(pass);
        assert_eq!(report["views"][0]["camera"]["part_id"], "cap");
        assert_eq!(report["pass"], pass);
        if pass == "shaded" {
            assert_eq!(report["lighting"]["brdf"], "Cook-Torrance GGX");
            assert_eq!(report["samples_per_pixel"], 4);
        }
        let rgb = read_png(test, "detail.png", 97);
        if pass == "tangent_normal" {
            let c = rgb.as_chunks::<3>().0[48 * 97 + 48];
            assert!(
                c[0].abs_diff(128) > 3 || c[1].abs_diff(128) > 3,
                "high frustum normal was not projected: {c:?}"
            );
        }
        assert!(outputs.insert(rgb), "unexpected matching macro: {pass}");
    }
    let anchor = run(
        test,
        &[
            "render",
            "scene.json",
            "--adapter",
            "hardware",
            "--pass",
            "part_id",
            "--view",
            "macro",
            "--part",
            "cap",
            "--face",
            "8",
            "--span",
            "0.016",
            "--size",
            "83",
            "-o",
            "face.png",
        ],
    );
    assert_eq!(anchor["views"][0]["camera"]["face"], 8);
    assert!(anchor["parts"]["cap"]["visible_pixels"].as_u64().unwrap() > 5000);
    for (key, id, code) in [
        ("--face", "9999", "invalid_face"),
        ("--span", "0", "invalid_arguments"),
    ] {
        rejection(
            test,
            &[
                "render",
                "scene.json",
                "--view",
                "macro",
                "--part",
                "cap",
                key,
                id,
                "--pass",
                "normal",
                "-o",
                "bad.png",
            ],
            code,
        );
    }
    let mut broken = sample.clone();
    broken["parts"][1]["high"]["cage"] = json!(decimal(1, 5));
    write(&broken);
    let failure = rejection(test, &cmd, "bake_miss");
    assert_eq!(failure["error"]["part_id"], "cap");
    sample["bake"]["seed"] = json!(3753);
    write(&sample);
    rejection(
        test,
        &["export", "scene.json", "-o", "stale.mgb"],
        "stale_bake",
    );
    let changed = run(test, &cmd);
    assert_ne!(
        a["maps"]["normal"]["fingerprint"],
        changed["maps"]["normal"]["fingerprint"]
    );
    fs::write(dir.join("scene.maps/normal.png"), b"broken").unwrap();
    rejection(
        test,
        &["export", "scene.json", "-o", "damaged.mgb"],
        "invalid_map",
    );
}

#[test]
fn untextured_assets_need_no_bake_and_woven_patterns_are_distinct() {
    let test = "fabric";
    let dir = work(test);
    let mut model = json!({
        "materials":[{"id":"m","color":[63,80,98]}],
        "parts":[{"part_id":"patch","material":"m","shape":{"type":"box","size":[decimal(7,2),decimal(7,2),decimal(5,3)]}}]
    });
    let write = |spec: &Value| {
        fs::write(dir.join("patch.json"), serde_json::to_vec(spec).unwrap()).unwrap()
    };
    write(&model);
    run(test, &["export", "patch.json", "-o", "plain.mgb"]);
    run(test, &["export", "patch.json", "-o", "plain.mobj"]);
    assert!(
        !fs::read_to_string(dir.join("plain.mmtl"))
            .unwrap()
            .contains("map_")
    );
    rejection(
        test,
        &["render", "patch.json", "-o", "ao.png", "--pass", "ao"],
        "missing_bake",
    );

    model["bake"] = json!({"resolution":256,"seed":1,"ao_samples":4,"ao_radius":decimal(1,2),"edge_width":decimal(1,3)});
    let mut normals = BTreeSet::new();
    for pattern in ["weave", "carbon"] {
        model["materials"][0]["finish"] = json!({"id":"weave","pattern":pattern,
            "period_mm":3,"relief_mm":decimal(22,2),"roughness_variation":decimal(3,1)});
        write(&model);
        let result = run(test, &["bake", "patch.json", "--adapter", "hardware"]);
        assert_eq!(result["statistics"]["parts"]["patch"]["high_hits"], 0);
        assert!(
            normals.insert(
                result["maps"]["normal"]["fingerprint"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            )
        );
        let range = &result["statistics"]["ranges"]["normal"];
        assert!(
            range["max_rgb8"][0].as_i64().unwrap() - range["min_rgb8"][0].as_i64().unwrap() > 12
        );
    }
}

fn optical_target() -> Value {
    json!({
        "bake":{"bit_depth":8,"resolution":512,"seed":8241,"ao_samples":3,"ao_radius":decimal(4,3),"edge_width":decimal(1,3)},
        "materials":[
            {"id":"grip","color":[36,42,44],"roughness":decimal(61,2),
                "finish":{"id":"rubber","pattern":"knurl","period_mm":decimal(28,1),"relief_mm":decimal(48,2),"roughness_variation":decimal(3,1)}},
            {"id":"plastic","color":[39,42,44],"roughness":decimal(78,2),
                "patina":{"id":"wear","wear":1,"dirt":0,"scratches":decimal(7,1),"oxide":0,"oil":0}},
            {"id":"al","color":[18,26,33],"roughness":decimal(6,1),"metallic":decimal(1,1),
                "patina":{"id":"wear","wear":1,"dirt":0,"scratches":decimal(6,1),"oxide":0,"oil":0,
                    "substrate":{"color":[211,218,227],"metallic":decimal(98,2),"roughness":decimal(21,2)}}},
            {"id":"brass","color":[197,157,91],"roughness":decimal(48,2),
                "finish":{"id":"mill","pattern":"brushed","period_mm":decimal(14,1),"relief_mm":decimal(17,3),"roughness_variation":decimal(43,2)}}
        ],
        "parts":[
            {"part_id":"grip","shape":{"type":"cylinder","radius":decimal(22,3),"wall":decimal(6,3),"height":decimal(21,3),
                "segments":64,"bevel":{"radius":decimal(13,4),"segments":4}},"material":"grip"},
            {"part_id":"shoe","shape":{"type":"box","size":[decimal(35,3),decimal(19,3),decimal(26,3)],
                "bevel":{"radius":decimal(7,4),"segments":5}},"translate":[decimal(5,2),0,0],"material":"al"},
            {"part_id":"bushing","shape":{"type":"box","size":[decimal(35,3),decimal(19,3),decimal(26,3)],
                "bevel":{"radius":decimal(7,4),"segments":4}},"translate":[decimal(-5,2),0,0],"material":"plastic"},
            {"part_id":"slide","shape":{"type":"box","size":[decimal(4,2),decimal(3,2),decimal(3,3)]},
                "translate":[0,decimal(5,2),0],"material":"brass"}
        ]
    })
}

#[test]
fn gpu_finish_domains_substrates_and_brush_direction() {
    // Compare real, unfiltered texels, including the inner bore and every
    // chart of the shoulder. The normal map encodes signed tangent XY.
    let test = "finish";
    let dir = work(test);
    fs::write(
        dir.join("sample.json"),
        serde_json::to_vec(&optical_target()).unwrap(),
    )
    .unwrap();
    let metrics = run(test, &["inspect", "sample.json"]);
    let inspect = |adapter: &str| {
        let bake = run(test, &["bake", "sample.json", "--adapter", adapter]);
        assert_eq!(bake["adapter"]["actual"], adapter);
        let normals = read_png(test, "sample.maps/normal.png", 512);
        let orm = read_png(test, "sample.maps/orm.png", 512);
        let base = read_png(test, "sample.maps/base_color.png", 512);
        let pad = metrics["uv"]["padding_px"].as_u64().unwrap() as usize;
        let mut grip_hits = 0;
        let mut smooth = 0;
        let mut polished = 0;
        let mut silver = 0;
        let (mut along, mut across) = (0u64, 0u64);
        for p in metrics["parts"].as_array().unwrap() {
            for island in p["uv"]["islands"].as_array().unwrap() {
                let key = island["id"]
                    .as_str()
                    .unwrap()
                    .split('/')
                    .next_back()
                    .unwrap()
                    .parse::<usize>()
                    .unwrap();
                let [x, y, w, h]: [usize; 4] =
                    serde_json::from_value(island["rect_px"].clone()).unwrap();
                for v in y + pad..y + h - pad {
                    for u in x + pad..x + w - pad {
                        let k = (v * 512 + u) * 3;
                        if normals[k + 2] == 0 {
                            continue;
                        }
                        match p["part_id"].as_str().unwrap() {
                            "grip" => {
                                let slope =
                                    normals[k].abs_diff(128).max(normals[k + 1].abs_diff(128));
                                if (4..8).contains(&key) {
                                    grip_hits += usize::from(slope > 10);
                                } else {
                                    assert!(
                                        slope <= 1,
                                        "{adapter}: knurl leaked into chart {key} at ({u},{v})"
                                    );
                                    smooth += 1;
                                }
                            }
                            "bushing" => {
                                assert_eq!(orm[k + 2], 0, "a dielectric cannot wear into metal");
                                polished += usize::from(orm[k + 1] < 170);
                            }
                            "shoe" => {
                                silver += usize::from(
                                    orm[k + 2] > 175
                                        && base[k] > 160
                                        && base[k + 2] > base[k]
                                        && orm[k + 1] < 110,
                                );
                            }
                            "slide" if key == 4 && u > x + pad && v > y + pad => {
                                along += orm[k + 1].abs_diff(orm[k + 1 - 3]) as u64;
                                across += orm[k + 1].abs_diff(orm[k + 1 - 512 * 3]) as u64;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        assert!(
            grip_hits > 4000 && smooth > 5000,
            "{adapter}: {grip_hits} grip texels, {smooth} other"
        );
        assert!(
            polished > 100 && silver > 100,
            "{adapter}: polished={polished}, substrate={silver}"
        );
        assert!(
            along > 0 && across > 4 * along,
            "{adapter}: directional variation {along}/{across}"
        );
        // Recreate the device for each image. Resolving an sRGB target
        // through the driver used to round different pixels on each run.
        let shaded = || {
            let report = run(
                test,
                &[
                    "render",
                    "sample.json",
                    "--adapter",
                    adapter,
                    "--view",
                    "macro",
                    "--part",
                    "grip",
                    "--from",
                    "iso",
                    "--span",
                    "0.054",
                    "--size",
                    "768",
                    "-o",
                    "grip.png",
                ],
            );
            assert_eq!(report["adapter"]["actual"], adapter);
            assert_eq!(report["samples_per_pixel"], 4);
            assert!(
                report["views"][0]["nonblack_foreground_pixels"]
                    .as_u64()
                    .unwrap()
                    > 100000
            );
            read_png(test, "grip.png", 768)
        };
        assert!(
            shaded() == shaded(),
            "{adapter} changed a shaded sample on repeat"
        );
    };
    let probe = run(
        test,
        &[
            "render",
            "sample.json",
            "--adapter",
            "hardware",
            "--pass",
            "part_id",
            "--size",
            "96",
            "-o",
            "probe.png",
        ],
    );
    assert_eq!(probe["adapter"]["actual"], "hardware");
    inspect("hardware");
}

const RIG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/02_cine_lens_rig/rig.json"
);

// Inspect the actual V1 regression site in base colour. The two bright
// ridges must bracket a continuous anodized land even along an oblique UV seam.
fn check_clamp_bevel(test: &str, adapter: &str) {
    let frame = run(
        test,
        &[
            "render",
            RIG,
            "--adapter",
            adapter,
            "--view",
            "macro",
            "--part",
            "clamp_upper",
            "--anchor",
            "cut",
            "--span",
            "0.041",
            "--size",
            "1024",
            "--pass",
            "base_color",
            "-o",
            "clamp.png",
        ],
    );
    assert_eq!(frame["adapter"]["actual"], adapter);
    let image = read_png(test, "clamp.png", 1024);
    // Projected centre line of the long, straight portion of the bevel.
    for x in 40..500 {
        let y = 290 + (214 * x + 500) / 1000;
        let red = |row: usize| image[3 * (row * 1024 + x)];
        assert!(red(y) < 45, "{adapter}: exposed mid-bevel at ({x}, {y})");
        for band in [y - 24..y, y + 1..y + 25] {
            let peak = band.map(red).max().unwrap();
            assert!(
                (90..=145).contains(&peak),
                "{adapter}: ridge R={peak} at column {x}"
            );
        }
    }
}

#[test]
fn cine_lens_on_real_adapters_and_nine_visible_iris_leaves() {
    let test = "cine";
    let probe = lamp_render(test, "auto", "part_id").0;
    let mut adapters = vec!["warp"];
    if probe["adapter"]["actual"] == "hardware" {
        adapters.push("hardware");
    }
    for adapter in adapters {
        check_clamp_bevel(test, adapter);
        let sheet = run(
            test,
            &[
                "render",
                RIG,
                "--view",
                "multiview",
                "--size",
                "296",
                "--adapter",
                adapter,
                "-o",
                "rig.png",
            ],
        );
        assert_eq!(sheet["adapter"]["actual"], adapter);
        assert_eq!(sheet["adapter"]["debug_layer"], cfg!(debug_assertions));
        let png = read_png(test, "rig.png", 592);
        for (i, v) in sheet["views"].as_array().unwrap().iter().enumerate() {
            assert!(v["nonblack_foreground_pixels"].as_u64().unwrap() > 8000);
            let [x, y] = [i % 2 * 296, i / 2 * 296];
            let mut distinct = BTreeSet::new();
            for row in y..y + 296 {
                let start = (row * 592 + x) * 3;
                distinct.extend(
                    png[start..start + 296 * 3]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .copied(),
                );
            }
            assert!(
                distinct.len() > 250,
                "{adapter}, view {i} lacks surface detail"
            );
        }
        let report = run(
            test,
            &[
                "render",
                RIG,
                "--adapter",
                adapter,
                "--view",
                "macro",
                "--part",
                "front_optic",
                "--anchor",
                "optic",
                "--span",
                "0.057",
                "--size",
                "323",
                "--pass",
                "part_id",
                "--through-glass",
                "-o",
                "iris.png",
            ],
        );
        assert_eq!(report["adapter"]["actual"], adapter);
        assert_eq!(report["through_glass"], true);
        assert_eq!(report["views"][0]["camera"]["anchor"], "optic");
        let pixels = read_png(test, "iris.png", 323);
        assert_eq!(report["parts"]["front_optic"]["visible_pixels"], 0);
        assert_eq!(report["parts"]["rear_optic"]["visible_pixels"], 0);
        for i in 0..9 {
            let leaf = format!("iris.{i:02}.leaf");
            let part = &report["parts"][&leaf];
            let rgb: [u8; 3] = serde_json::from_value(part["color_rgb8"].clone()).unwrap();
            let count = pixels
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|&&p| p == rgb)
                .count();
            assert_eq!(part["visible_pixels"], count);
            assert!(
                count > 1000,
                "{leaf} has {count} visible pixels with {adapter}"
            );
        }
    }
}

#[test]
fn cine_lens_export_matches_closed_assembly_and_4k_atlas() {
    let test = "cine_asset";
    let report = run(test, &["inspect", RIG]);
    let parts = report["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 151);
    assert_eq!(report["total"]["vertices"], 126106);
    assert_eq!(report["total"]["triangles"], 251744);
    assert_eq!(report["uv"]["islands"], 1676);
    assert_eq!(report["uv"]["resolution"], 4096);
    assert_eq!(report["uv"]["overlap_ratio"], 0);
    assert!(report["uv"]["stretch_mean"].scaled(100) < 104);
    assert_eq!(report["assembly"]["interferences"], 0);
    assert_eq!(report["assembly"]["full_assembly"], true);
    assert_eq!(
        report["assembly"]["assertions"].as_array().unwrap().len(),
        143
    );
    assert_eq!(
        report["assembly"]["contacts"].as_array().unwrap().len(),
        176
    );
    for p in parts {
        assert_eq!(p["manifold"], true);
        assert_eq!(p["watertight"], true);
        assert_eq!(p["invalid_normals"], 0);
    }
    let result = run(test, &["export", RIG, "-o", "cine.mgb"]);
    let file = fs::read(work(test).join("cine.mgb")).unwrap();
    assert_eq!(result["parts"], parts.len());
    frozen::compare(
        PathBuf::from(RIG).with_extension("glb"),
        work(test).join("cine.mgb"),
    );
    let word = |at| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    assert_eq!(word(8), file.len());
    let end = 20 + word(12);
    let doc: Value = serde_json::from_slice(&file[20..end]).unwrap();
    let nodes = doc["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), parts.len());
    for (n, p) in nodes.iter().zip(parts) {
        assert_eq!(n["extras"]["part_id"], p["part_id"]);
        // Affine column-major matrices. Check the last row before
        // reducing the determinant to the basis triple product.
        let m = &n["matrix"];
        assert_eq!(m.as_array().unwrap().len(), 16);
        for k in 0..4 {
            assert_eq!(m[4 * k + 3].scaled(1), i128::from(k == 3));
        }
        let v = |col: usize, row: usize| m[4 * col + row].scaled(1);
        let det = (0..3)
            .map(|i| {
                let j = (i + 1) % 3;
                let k = (j + 1) % 3;
                v(0, i) * (v(1, j) * v(2, k) - v(1, k) * v(2, j))
            })
            .reduce(|a, b| a + b)
            .unwrap();
        assert!(det > 0, "{} reflected in MGB", n["name"]);
    }
    let mats = doc["materials"].as_array().unwrap();
    assert_eq!(mats.iter().filter(|m| m["alphaMode"] == "BLEND").count(), 2);
    for m in mats.iter().filter(|m| m["alphaMode"] == "BLEND") {
        assert!(m["pbrMetallicRoughness"]["baseColorFactor"][3].scaled(1) < 1);
    }
    assert_eq!(doc["images"].as_array().unwrap().len(), 3);
    assert!(mats.iter().all(|m| m.get("emissiveTexture").is_none()));
    for img in doc["images"].as_array().unwrap() {
        let view = &doc["bufferViews"][img["bufferView"].as_u64().unwrap() as usize];
        let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(&file[start..start + 8], b"\x89PNG\r\n\x1a\n");
        for offset in [16, 20] {
            assert_eq!(
                u32::from_be_bytes(file[start + offset..start + offset + 4].try_into().unwrap()),
                4096
            );
        }
    }
}

// The same finish appears on stock in two independent atlases. The
// secondary operation is a material choice on actual conical cut faces.
fn machining_fixture() -> Value {
    let plate = |id: &str, material: &str, offset: Value, atlas: &str| {
        json!({
            "part_id":id,"material":material,"atlas":atlas,"translate":[offset,0,0],
            "shape":{"type":"box","size":[decimal(50,3),decimal(14,3),decimal(4,2)],"bevel":{"radius":decimal(2,3),"segments":1}},
            "cuts":[{"id":"axis","datum":"top","at":[0,0],"segments":80,"entry_chamfer":decimal(24,4),
            "exit_chamfer":decimal(5,4),"min_wall":decimal(4,3),
            "tool":{"type":"counterbore","radius":decimal(4,3),"head_radius":decimal(8,3),"seat_depth":decimal(6,3)}}]
        })
    };
    let finish = |id: &str, intensity: Value| {
        json!({
        "id":id,"color":[22,33,43],"metallic":decimal(68,2),"roughness":decimal(46,2),
        "patina":{"id":"crest","wear":1,"dirt":0,"scratches":0,"oil":0,"oxide":0,
          "bright_cut":intensity,"substrate":{"color":[229,232,234],"metallic":decimal(95,2),"roughness":decimal(25,2)}}})
    };
    json!({"bake":{"resolution":2048,"atlas_resolutions":{"mill":4096},"seed":7344,"ao_samples":2,"ao_radius":decimal(6,3),"edge_width":decimal(12,4)},
        "materials":[finish("anodized",json!(0)),finish("exposed",decimal(91,2))],
        "parts":[plate("dark","anodized",json!(0),"crest"),plate("light","exposed",decimal(62,3),"mill"),
        {"part_id":"pipe","material":"anodized","atlas":"tube","translate":[decimal(-55,3),0,decimal(-15,3)],
         "shape":{"type":"sweep","section":{"type":"circle","radius":decimal(4,3),"wall":decimal(1,3),"segments":24},
         "up":[1,0,0],"bend_segments":6,
         "path":[{"at":[0,decimal(-25,3),0]},{"at":[0,0,0],"fillet":decimal(9,3)},{"at":[0,0,decimal(23,3)],"fillet":decimal(9,3)},{"at":[decimal(16,3),0,decimal(23,3)]}]}}]
    })
}

#[test]
fn sliding_pad_ao_keeps_the_milled_slot_but_ignores_the_mating_surface() {
    let test = "moving_contact";
    let dir = work(test);
    let mut spec = json!({
        "bake":{"resolution":256,"ao_samples":8,"seed":641,"ao_radius":decimal(12,3),"edge_width":decimal(7,4)},
        "materials":[{"id":"pad","color":[63,61,59]},{"id":"steel","color":[146,130,130]}],
        "parts":[
          {"part_id":"pad","material":"pad","shape":{"type":"box","size":[decimal(4,2),decimal(8,3),decimal(3,2)]},
           "cuts":[{"id":"slot","datum":"top","at":[0,0],"twist_deg":90,"segments":16,
             "tool":{"type":"slot","length":decimal(21,3),"width":decimal(4,3),"depth":decimal(5,3)},"min_wall":decimal(1,3)}]},
          {"part_id":"rotor","material":"steel","shape":{"type":"box","size":[decimal(4,2),decimal(5,3),decimal(3,2)]},
           "parent":"pad","attach":{"parent_anchor":"top","self_anchor":"bottom","offset":[0,decimal(3,4),0]}}
        ]
    });
    let mut drivers = vec!["warp"];
    if lamp_render(test, "auto", "part_id").0["adapter"]["actual"] == "hardware" {
        drivers.push("hardware");
    }
    for driver in drivers {
        for local in [false, true] {
            spec["materials"][0]["self_ao_only"] = json!(local);
            fs::write(dir.join("gap.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            let bake = run(test, &["bake", "gap.json", "--adapter", driver]);
            assert_eq!(bake["adapter"]["actual"], driver);
            run(
                test,
                &[
                    "render",
                    "gap.json",
                    "--adapter",
                    driver,
                    "--only",
                    "pad",
                    "--pass",
                    "ao",
                    "--view",
                    "macro",
                    "--part",
                    "pad",
                    "--anchor",
                    "top",
                    "--span",
                    "0.02",
                    "--size",
                    "129",
                    "-o",
                    "ao.png",
                ],
            );
            let pixels = read_png(test, "ao.png", 129);
            let field = pixels[(64 * 129 + 103) * 3];
            let slot = pixels[(64 * 129 + 64) * 3];
            if local {
                assert!(
                    field > 245 && slot < 165,
                    "{driver}: pad={field} slot={slot}"
                );
            } else {
                assert!(field < 60, "{driver}: no contact shadow {field}");
            }
        }
    }
}

#[test]
fn inspect_identifies_the_lost_wall_and_the_off_axis_shaft() {
    let test = "machining_errors";
    let file = work(test).join("plate.json");
    let mut spec = json!({
        "materials":[{"id":"steel","color":[130,136,140]}],
        "parts":[
          {"part_id":"plate","material":"steel","shape":{"type":"box","size":[decimal(6,2),decimal(18,3),decimal(44,3)]},
           "cuts":[{"id":"guide","datum":"top","at":[decimal(25,3),decimal(0,1)],"min_wall":decimal(2,3),"segments":48,
                    "tool":{"type":"through_hole","radius":decimal(4,3)}}]},
          {"part_id":"pin","material":"steel","parent":"plate",
           "attach":{"parent_anchor":"guide.exit","self_anchor":"bottom","offset":[decimal(1,3),decimal(-18,3),0]},
           "shape":{"type":"cylinder","height":decimal(25,3),"radius":decimal(35,4),"segments":48}}
        ],
        "fits":[{"part":"plate","feature":"guide","shaft":"pin","min_clearance":decimal(1,4),"min_engagement":decimal(12,3)}]
    });
    fs::write(&file, serde_json::to_vec(&spec).unwrap()).unwrap();
    let e = rejection(test, &["inspect", "plate.json"], "thin_wall");
    let error = &e["error"];
    assert_eq!(error["part_id"], "plate");
    assert_eq!(error["details"]["feature"], "guide");
    assert_eq!(error["details"]["against"], "stock");
    assert!(
        (error["details"]["remaining_wall"].scaled(100000000) > 99999
            && error["details"]["remaining_wall"].scaled(100000000) < 100001)
    );
    spec["parts"][0]["cuts"][0]["at"] = json!([decimal(17, 3), 0]);
    fs::write(&file, serde_json::to_vec(&spec).unwrap()).unwrap();
    let e = rejection(test, &["inspect", "plate.json"], "insertion_clearance");
    let details = &e["error"]["details"];
    assert_eq!(details["shaft"], "pin");
    assert_eq!(details["feature"], "guide");
    assert!(details["radial_clearance"].scaled(1) < 0);
    assert_eq!(details["witness"].as_array().unwrap().len(), 3);
    spec["parts"][1]["attach"]["offset"] = json!([0, decimal(-18, 3), 0]);
    fs::write(&file, serde_json::to_vec(&spec).unwrap()).unwrap();
    let report = run(test, &["inspect", "plate.json"]);
    assert!(report["machining"]["fits"][0]["radial_clearance"].scaled(100000) > 49);
}

fn binding_audit(file: &[u8], resolutions: &[u32], magic: &[u8; 4], version: usize) -> Value {
    let word = |i| u32::from_le_bytes(file[i..i + 4].try_into().unwrap()) as usize;
    assert_eq!(&file[..4], magic);
    assert_eq!(word(4), version);
    assert_eq!(word(8), file.len());
    let end = 20 + word(12);
    let doc: Value = serde_json::from_slice(&file[20..end]).unwrap();
    let images = doc["images"].as_array().unwrap();
    let masks: BTreeSet<_> = doc["materials"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| {
            m["extensions"]["KHR_materials_clearcoat"]["clearcoatTexture"]["index"]
                .as_u64()
                .map(|i| i as usize)
        })
        .collect();
    assert_eq!(images.len(), 3 * resolutions.len() + masks.len());
    let group = |i: usize| (i - masks.range(..i).count() - usize::from(masks.contains(&i))) / 3;
    for (i, image) in images.iter().enumerate() {
        assert_eq!(doc["textures"][i]["source"], i);
        let view = &doc["bufferViews"][image["bufferView"].as_u64().unwrap() as usize];
        let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(&file[start..start + 8], b"\x89PNG\r\n\x1a\n");
        for dimension in [16, 20] {
            assert_eq!(
                u32::from_be_bytes(
                    file[start + dimension..start + dimension + 4]
                        .try_into()
                        .unwrap()
                ),
                resolutions[group(i)]
            );
        }
    }
    let mut bindings = BTreeSet::new();
    for mesh in doc["meshes"].as_array().unwrap() {
        let primitive = &mesh["primitives"][0];
        let mat = &doc["materials"][primitive["material"].as_u64().unwrap() as usize];
        let set = mat["name"].as_str().unwrap().split_once('@').unwrap().1;
        let surface = &mat["pbrMetallicRoughness"];
        let i = surface["baseColorTexture"]["index"].as_u64().unwrap() as usize;
        assert_eq!((i - masks.range(..i).count()) % 3, 0);
        bindings.insert(group(i));
        for (k, n) in ["base_color", "normal", "orm"].iter().enumerate() {
            let expected = if set == "main" {
                (*n).to_owned()
            } else {
                format!("{set}.{n}")
            };
            assert_eq!(images[i + k]["name"], expected);
        }
        assert_eq!(mat["normalTexture"]["index"], i + 1);
        assert_eq!(mat["occlusionTexture"]["index"], i + 2);
        assert_eq!(surface["metallicRoughnessTexture"]["index"], i + 2);
        assert!(mat.get("emissiveTexture").is_none());
    }
    assert_eq!(bindings.len(), resolutions.len());
    doc
}

#[test]
fn cut_edge_subpixels_and_mixed_atlases_on_hardware() {
    let test = "multi";
    let dir = work(test);
    fs::write(
        dir.join("mill.json"),
        serde_json::to_vec_pretty(&machining_fixture()).unwrap(),
    )
    .unwrap();
    let actual = run(
        test,
        &[
            "render",
            "mill.json",
            "--adapter",
            "hardware",
            "--size",
            "96",
            "--pass",
            "part_id",
            "-o",
            "probe.png",
        ],
    );
    assert_eq!(actual["adapter"]["actual"], "hardware");
    {
        let driver = "hardware";
        let bake = run(test, &["bake", "mill.json", "--adapter", driver]);
        assert_eq!(bake["adapter"]["actual"], driver);
        assert_eq!(bake["adapter"]["debug_layer"], cfg!(debug_assertions));
        assert_eq!(bake["atlas_count"], 3);
        for (set, part, size) in [
            ("tube", "pipe", 2048u64),
            ("crest", "dark", 2048),
            ("mill", "light", 4096),
        ] {
            let record = &bake["atlases"][set];
            let stats = &record["statistics"];
            assert_eq!(record["resolution"], size);
            assert_eq!(record["maps"].as_object().unwrap().len(), 11);
            assert_eq!(stats["parts"].as_object().unwrap().len(), 1);
            let hits = stats["parts"][part]["covered_texels"].as_u64().unwrap();
            let partial = stats["boundary_texels"].as_u64().unwrap();
            assert!(hits > size * size / 2 && partial > size);
            assert_eq!(stats["samples_per_texel"], 4);
            let samples = stats["covered_samples"].as_u64().unwrap();
            // A partial texel contributes one, two or three of the four samples.
            assert!((4 * hits - 3 * partial..=4 * hits - partial).contains(&samples));
        }
        for id in ["dark", "light"] {
            let frame = run(
                test,
                &[
                    "render",
                    "mill.json",
                    "--pass",
                    "base_color",
                    "--view",
                    "macro",
                    "--part",
                    id,
                    "--anchor",
                    "axis.entry",
                    "--adapter",
                    driver,
                    "--size",
                    "641",
                    "--span",
                    "0.032",
                    "-o",
                    "crest.png",
                ],
            );
            assert_eq!(frame["adapter"]["actual"], driver);
            let image = read_png(test, "crest.png", 641);
            // Radius in hundredths of a millimetre. Round to the same
            // nearest integer pixel at 641 samples per 32 mm.
            let red = |r: i128, angle: [i128; 2]| {
                let den = 3200 * angles::UNIT;
                let [x, y] = angle
                    .map(|v| usize::try_from((320 * den + r * v * 641 + den / 2) / den).unwrap());
                image[(y * 641 + x) * 3]
            };
            let mut brightest = Vec::new();
            for theta in 0..180 {
                let a = angles::turn(theta, 180);
                let peak = (0..17).map(|i| red(1000 + 5 * i, a)).max().unwrap();
                brightest.push(peak);
                for r in [870, 920, 970] {
                    if id == "dark" {
                        assert!(red(r, a) < 46, "{driver} stray wear at {r}/100 mm, {theta}");
                    } else {
                        assert!(red(r, a) > 192, "{driver} missing secondary cut");
                    }
                }
                assert!(red(1200, a) < 40);
            }
            assert!(
                brightest.iter().all(|&v| v > 175)
                    && brightest.iter().max().unwrap() - brightest.iter().min().unwrap() < 20,
                "{driver}: ridge discontinuity {brightest:?}"
            );
        }
        run(test, &["export", "mill.json", "-o", "mill.mgb"]);
        let glb = fs::read(dir.join("mill.mgb")).unwrap();
        let doc = binding_audit(&glb, &[2048, 4096, 2048], b"MGB\0", 1);
        assert_eq!(doc["materials"].as_array().unwrap().len(), 3);
        run(test, &["export", "mill.json", "-o", "assembly.mobj"]);
        let text = fs::read_to_string(dir.join("assembly.mmtl")).unwrap();
        for set in ["tube", "crest", "mill"] {
            assert!(text.contains(&format!("map_Kd assembly.maps/{set}.base_color.png")));
            assert!(
                dir.join(format!("assembly.maps/{set}.roughness.png"))
                    .is_file()
            );
        }
        fs::write(dir.join("mill.maps/tube.orm.png"), b"corrupted").unwrap();
        rejection(
            test,
            &["export", "mill.json", "-o", "invalid.mgb"],
            "invalid_map",
        );
    }
}

const CALIPER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/03_hydraulic_disc_caliper/caliper.json"
);

#[test]
fn caliper_reports_closed_galleries_seats_and_clearances_and_embeds_each_set() {
    let name = "caliper_export";
    let s = run(name, &["inspect", CALIPER]);
    let parts = s["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 136);
    assert_eq!(s["total"]["watertight"], true);
    assert_eq!(s["total"]["invalid_normals"], 0);
    assert_eq!(s["total"]["degenerate_triangles"], 0);
    assert_eq!(s["total"]["triangles"], 765554);
    assert_eq!(s["total"]["vertices"], 382529);
    assert!(s["total"]["max_edge_altitude_ratio"].scaled(1) <= 32);
    assert_eq!(s["assembly"]["full_assembly"], true);
    assert_eq!(s["assembly"]["interferences"], 0);
    assert_eq!(s["assembly"]["contacts"].as_array().unwrap().len(), 187);
    assert!(s["assembly"]["ports"][0]["origin_error"].scaled(10000000) < 1);
    assert_eq!(s["machining"]["feature_count"], 264);
    assert!(s["machining"]["minimum_wall"].scaled(10000) > 3);
    let fits = s["machining"]["fits"].as_array().unwrap();
    assert_eq!(fits.len(), 79);
    for f in fits {
        let d = f["radial_clearance"].scaled(1);
        assert!(d >= f["min_clearance"].scaled(1) && d <= f["max_clearance"].scaled(1));
        assert!(f["engagement"].scaled(1) >= f["min_engagement"].scaled(1));
        if f["shaft"].as_str().unwrap().starts_with("piston.") {
            assert!(
                f["bottom_clearance"].scaled(10000000) > 10999
                    && f["bottom_clearance"].scaled(10000000) < 11001
            );
        }
    }
    let mut ids = BTreeSet::new();
    let mut ties = 0;
    let mut vents = 0;
    let mut secondary = 0;
    for p in parts {
        let id = p["part_id"].as_str().unwrap();
        assert!(ids.insert(id));
        assert!(p["manifold"] == true && p["outward"] == true);
        if id.starts_with("tie") && id.ends_with(".head") {
            ties += 1;
            assert_eq!(p["attach"]["parent_anchor"], format!("{}.seat", &id[..4]));
        }
        assert!(p["max_edge_altitude_ratio"].scaled(1) <= 32);
        if let Some(cuts) = p["machining"]["features"].as_array() {
            for c in cuts {
                assert!(c["remaining_wall"].scaled(1) >= c["min_wall"].scaled(1));
                if c["id"].as_str().unwrap().starts_with("vent") {
                    assert_eq!(c["through"], true);
                    vents += 1;
                }
                if c["tool"] == "solid" {
                    secondary += 1;
                }
                if c["id"] == "balance" {
                    let connections = c["opens"].as_array().unwrap();
                    assert!(
                        connections.contains(&json!("piston.00"))
                            && connections.contains(&json!("piston.01"))
                    );
                    assert!(connections.contains(&json!("union")));
                    assert!(!connections.contains(&json!("stock")));
                }
            }
        }
    }
    assert_eq!((ties, vents, secondary), (4, 108, 6));
    assert_eq!(s["uv"]["overlap_ratio"], 0);
    assert!(s["uv"]["stretch_max"].scaled(10) < 18);
    assert!(s["uv"]["px_per_mm"].scaled(1) > 8);
    let sets = s["uv"]["atlases"].as_object().unwrap();
    assert_eq!(sets.len(), 5);
    for set in sets.values() {
        assert_eq!(set["resolution"], 4096);
        assert!(set["px_per_mm"].scaled(1) > 6);
        assert_eq!(set["overlap_ratio"], 0);
    }
    let export = run(name, &["export", CALIPER, "-o", "brake.mgb"]);
    let bytes = fs::read(work(name).join("brake.mgb")).unwrap();
    assert_eq!(export["bytes"], bytes.len());
    frozen::compare(
        PathBuf::from(CALIPER).with_extension("glb"),
        work(name).join("brake.mgb"),
    );
    let doc = binding_audit(&bytes, &[4096; 5], b"MGB\0", 1);
    for (node, p) in doc["nodes"].as_array().unwrap().iter().zip(parts) {
        assert_eq!(node["extras"]["part_id"], p["part_id"]);
    }
}

#[test]
fn caliper_window_reveals_four_pistons_on_physical_device_and_warp() {
    let test = "caliper_view";
    let probe = run(
        test,
        &[
            "render",
            CALIPER,
            "--pass",
            "part_id",
            "--view",
            "multiview",
            "--size",
            "288",
            "--adapter",
            "auto",
            "-o",
            "probe.png",
        ],
    );
    let mut drivers = vec!["warp"];
    if probe["adapter"]["actual"] == "hardware" {
        drivers.push("hardware");
    }
    for driver in drivers {
        let frame = run(
            test,
            &[
                "render",
                CALIPER,
                "--adapter",
                driver,
                "--pass",
                "shaded",
                "--view",
                "multiview",
                "--size",
                "288",
                "-o",
                "all.png",
            ],
        );
        assert_eq!(frame["adapter"]["debug_layer"], cfg!(debug_assertions));
        assert_eq!(frame["adapter"]["actual"], driver);
        for v in frame["views"].as_array().unwrap() {
            assert!(v["nonblack_foreground_pixels"].as_u64().unwrap() > 6000);
        }
        let pixels = read_png(test, "all.png", 576);
        assert!(
            pixels
                .as_chunks::<3>()
                .0
                .iter()
                .filter(|&&[r, g, b]| r > 100 && g < 90 && b < 85)
                .count()
                > 1000
        );
        let window = run(
            test,
            &[
                "render",
                CALIPER,
                "--view",
                "macro",
                "--part",
                "bridge",
                "--anchor",
                "window",
                "--span",
                "0.143",
                "--size",
                "433",
                "--pass",
                "part_id",
                "--adapter",
                driver,
                "-o",
                "window.png",
            ],
        );
        let p = read_png(test, "window.png", 433);
        let mut stats = BTreeMap::new();
        for rgb in p.as_chunks::<3>().0 {
            *stats.entry(*rgb).or_insert(0u64) += 1;
        }
        for id in [
            "piston.in.0",
            "piston.in.1",
            "piston.out.0",
            "piston.out.1",
            "lining.in",
            "lining.out",
            "pad.in",
            "pad.out",
            "spring.bow",
            "spring.cross",
            "keeper0.pin",
            "keeper1.pin",
        ] {
            let field = &window["parts"][id];
            let rgb: [u8; 3] = serde_json::from_value(field["color_rgb8"].clone()).unwrap();
            assert_eq!(field["visible_pixels"], stats[&rgb]);
            assert!(stats[&rgb] > 500, "{id} invisible under {driver}");
        }
    }
}
