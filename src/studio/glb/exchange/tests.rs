use super::*;
use crate::texel::UNIT;
use std::fs;
fn temp(name: &str) -> PathBuf {
    let dir = PathBuf::from("target").join(format!(
        "exchange-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn fixture() -> Vec<u8> {
    let mut bin = vec![];
    let mut doc = json!({
        "asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1,2,3,4]}],
        "nodes":[{"mesh":0,"skin":0},{"mesh":0,"skin":1},{"rotation":[0,0,1,0]},{"scale":[2,1,1]},{"mesh":1,"translation":[3,0,0]}],
        "skins":[{"joints":[2],"inverseBindMatrices":8},{"joints":[3],"inverseBindMatrices":8}],
        "materials":[{"name":"glass","alphaMode":"BLEND","pbrMetallicRoughness":{"baseColorFactor":[1,0,0,MID]}},{"name":"steel"}],
        "meshes":[{"weights":[1],"primitives":[{"attributes":{"POSITION":0,"TEXCOORD_0":1,"TEXCOORD_1":2,"COLOR_0":3,"JOINTS_0":4,"WEIGHTS_0":5},"targets":[{"POSITION":6}],"material":0}]},
            {"primitives":[{"attributes":{"POSITION":0},"material":1}]}],
        "animations":[{"samplers":[{"input":7,"output":9}],"channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]},
          {"samplers":[{"input":7,"output":9,"interpolation":"STEP"}],"channels":[{"sampler":0,"target":{"node":3,"path":"translation"}}]}]
    });
    let mut add = |ty: &str, count: usize, kind: u32, values: &[i32]| {
        let off = bin.len();
        for &x in values {
            if kind == 5126 {
                bin.extend(num(x).encode_component())
            } else {
                bin.push(x as u8)
            }
        }
        let v = push_array(
            &mut doc,
            "bufferViews",
            json!({"buffer":0,"byteOffset":off,"byteLength":bin.len()-off}),
        );
        let mut a = json!({"bufferView":v,"componentType":kind,"count":count,"type":ty});
        if v == 0 {
            a["min"] = json!([0, 0, 0]);
            a["max"] = json!([1, 1, 0])
        }
        if v == 6 {
            a["min"] = json!([0, 0, 1]);
            a["max"] = json!([0, 0, 1])
        }
        if v == 7 {
            a["min"] = json!([0]);
            a["max"] = json!([1])
        }
        if v == 3 || v == 5 {
            a["normalized"] = json!(true)
        }
        push_array(&mut doc, "accessors", a);
    };
    add("VEC3", 3, 5126, &[0, 0, 0, 1, 0, 0, 0, 1, 0]);
    add("VEC2", 3, 5126, &[0, 0, 1, 0, 0, 1]);
    add("VEC2", 3, 5126, &[1, 1, 1, 0, 0, 1]);
    add(
        "VEC4",
        3,
        5121,
        &[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255],
    );
    add("VEC4", 3, 5121, &[0; 12]);
    add("VEC4", 3, 5121, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
    add("VEC3", 3, 5126, &[0, 0, 1, 0, 0, 1, 0, 0, 1]);
    add("SCALAR", 2, 5126, &[0, 1]);
    add(
        "MAT4",
        1,
        5126,
        &[1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1],
    );
    add("VEC3", 2, 5126, &[0, 0, 0, 0, 2, 0]);
    scene::container(doc, bin, false).unwrap()
}
#[test]
fn two_rigs_instances_two_clips_morph_uv_color_alpha() {
    let d = temp("rig");
    let path = d.join("pose.glb");
    let src = scene::import(&path, &fixture(), &mut Inputs::default()).unwrap();
    let orig = Source::decode(src.clone()).unwrap();
    let gltf = d.join("external test.gltf");
    package(src.clone(), &gltf).unwrap().publish().unwrap();
    let native = load(&gltf).unwrap();
    let again = Source::decode(native.clone()).unwrap();
    assert_eq!(orig.doc, again.doc);
    assert_eq!(orig.payload(), again.payload());
    assert_eq!(native, src);
    let pose: Pose = serde_json::from_value(json!({"animation":0,"time_s":MID})).unwrap();
    let tri = pose
        .evaluate(
            &again,
            &Changes::new(),
            Key {
                node: 0,
                primitive: 0,
            },
        )
        .unwrap();
    assert_eq!(tri.points[1], V3::new(-ONE, ONE, ONE) * num(1000));
    let pose: Pose = serde_json::from_value(json!({"animation":1,"time_s":1})).unwrap();
    let tri = pose
        .evaluate(
            &again,
            &Changes::new(),
            Key {
                node: 1,
                primitive: 0,
            },
        )
        .unwrap();
    assert_eq!(tri.points[1], V3::new(TWO, TWO, ONE) * num(1000));
    for preset in [
        "blender",
        "maya",
        "3ds_max",
        "substance_painter",
        "unity",
        "unreal_engine",
        "godot",
        "three_js",
    ] {
        let p = package_with(native.clone(), &path, Some(preset)).unwrap();
        assert_eq!(p.report["counts"]["skins"], 2);
        assert_eq!(p.report["counts"]["animations"], 2);
        assert_eq!(p.report["precision"]["rounded"], 0);
        p.publish().unwrap();
    }
    assert_eq!(load(&path).unwrap(), native);
    let edited = d.join("edited.glb");
    crate::studio::Session::default().run(json!([
        {"op":"open","path":path},
        {"op":"region","key":{"node":1,"primitive":0},"vertices":[0,1,2],"fixed":[0,2],"lock_boundary":false},
        {"op":"move","motion":{"kind":"translate","delta_mm":[1000,0,0]}},
        {"op":"save","path":edited}
    ])).unwrap();
    let changed = Source::open(&edited).unwrap();
    assert_ne!(
        changed.doc["nodes"][0]["mesh"],
        changed.doc["nodes"][1]["mesh"]
    );
    assert_eq!(changed.doc["skins"], again.doc["skins"]);
    assert_eq!(changed.doc["animations"], again.doc["animations"]);
}
#[test]
fn pbr_extension_and_morph_weight_roundtrip() {
    let mut raw = fixture();
    let end = 20 + word(&raw, 12).unwrap();
    let mut doc = strict_json(&raw[20..end]).unwrap();
    let mut bin = raw.split_off(end + 8);
    let png = Image {
        w: 1,
        h: 1,
        n: 4,
        origin: [0; 2],
        kind: Sample::Unorm8,
        pixels: vec![[23, 99, 177, 205]],
    }
    .encode("srgb")
    .unwrap();
    let view = push_array(
        &mut doc,
        "bufferViews",
        json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}),
    );
    bin.extend(png);
    doc["images"] = json!([{"bufferView":view,"mimeType":"image/png"}]);
    doc["samplers"] = json!([{"wrapS":33648,"wrapT":33071,"minFilter":9987,"magFilter":9728}]);
    doc["textures"] = json!([{"source":0,"sampler":0}]);
    let info = json!({"index":0,"extensions":{"KHR_texture_transform":{"offset":[MID,0],"rotation":MID,"scale":[2,1],"texCoord":1}}});
    doc["materials"][0] = json!({"alphaMode":"MASK","alphaCutoff":MID,"doubleSided":true,
        "pbrMetallicRoughness":{"baseColorTexture":info,"metallicRoughnessTexture":{"index":0}},
        "normalTexture":{"index":0},"occlusionTexture":{"index":0},"emissiveTexture":{"index":0},"emissiveFactor":[1,0,0],
        "extensions":{"KHR_materials_clearcoat":{"clearcoatFactor":MID},"KHR_materials_ior":{"ior":ONE+MID},
        "KHR_materials_transmission":{"transmissionFactor":MID},"KHR_materials_sheen":{"sheenColorFactor":[ONE,MID,ZERO]},
        "KHR_materials_anisotropy":{"anisotropyStrength":MID,"anisotropyTexture":{"index":0}}}});
    doc["extensionsUsed"] = json!([
        "KHR_texture_transform",
        "KHR_materials_clearcoat",
        "KHR_materials_ior",
        "KHR_materials_transmission",
        "KHR_materials_sheen",
        "KHR_materials_anisotropy"
    ]);
    doc["animations"][0]["samplers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"input":7,"output":7}));
    doc["animations"][0]["channels"]
        .as_array_mut()
        .unwrap()
        .push(json!({"sampler":1,"target":{"node":0,"path":"weights"}}));
    let path = Path::new("extension.glb");
    let load =
        |doc: Value| scene::embedded_glb(path, &scene::container(doc, bin.clone(), false).unwrap());
    let src = load(doc.clone()).unwrap();
    let pkg = package(src.bytes.clone(), path).unwrap();
    let after = scene::embedded_glb(path, &pkg.files[0].1).unwrap();
    assert_eq!(after.doc, src.doc);
    assert_eq!(after.payload(), src.payload());
    let key = Key {
        node: 0,
        primitive: 0,
    };
    let pose = |time: Q| {
        serde_json::from_value::<Pose>(json!({"animation":0,"time_s":time}))
            .unwrap()
            .evaluate(&after, &Changes::new(), key)
            .unwrap()
            .points[0]
    };
    assert_eq!(pose(ONE).z - pose(ZERO).z, num(1000));
    // Generic scene import accepts both skins, shared meshes, UV1, weights
    // animation and PBR. Retained-only extensions are not runtime promises.
    let mut delivery = pkg;
    target::attach(&mut delivery, path, json!({}), &mut Inputs::default()).unwrap();
    let compatibility = &delivery.report["compatibility"];
    assert_eq!(compatibility["unsupported_features"], json!([]));
    assert_eq!(compatibility["retained_only"].as_array().unwrap().len(), 5);
    assert_eq!(compatibility["strataweave_budget"]["textures"], 2);
    assert_eq!(compatibility["engine_import_verified"], "not_verified");
    let mut mandatory = doc.clone();
    mandatory["extensionsRequired"] = json!(["KHR_materials_clearcoat"]);
    let mut rejected = package(load(mandatory).unwrap().bytes, path).unwrap();
    assert_eq!(
        target::attach(&mut rejected, path, json!({}), &mut Inputs::default())
            .unwrap_err()
            .code,
        "target_incompatible"
    );
    doc["samplers"][0]["wrapS"] = json!(1);
    assert!(load(doc.clone()).is_err());
    doc["samplers"][0]["wrapS"] = json!(10497);
    doc["extensionsUsed"]
        .as_array_mut()
        .unwrap()
        .push(json!("EXT_unknown"));
    assert_eq!(load(doc).err().unwrap().code, "unsupported_exchange");
}

#[test]
fn precision_sparse_and_rejection() {
    let mut stats = Precision::default();
    assert_eq!(
        stats.encode(ONE + ONE / num(1 << 24), 2, 1).unwrap(),
        0x3f800000u32.to_le_bytes()
    );
    assert_eq!(stats.changed, 1);
    assert_eq!(stats.max, ONE / num(1 << 24));
    for x in [1, 0x7f800000, 0xffc00000u32] {
        assert!(decode(&x.to_le_bytes()).is_err())
    }
    let mut doc = json!({"asset":{"version":"2.0"},"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
      "buffers":[{"byteLength":2,"uri":"data:application/octet-stream;base64,AQI="},{"byteLength":24,"uri":"data:application/octet-stream;base64,AACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}],
      "bufferViews":[{"buffer":0,"byteLength":2},{"buffer":1,"byteLength":24}],
      "accessors":[{"type":"VEC3","componentType":5126,"count":3,"min":[0,0,0],"max":[1,1,0],"sparse":{"count":2,"indices":{"bufferView":0,"componentType":5121},"values":{"bufferView":1}}}]});
    let read = |v: &Value| {
        scene::import(
            Path::new("test.gltf"),
            &serde_json::to_vec(v).unwrap(),
            &mut Inputs::default(),
        )
    };
    let src = Source::decode(read(&doc).unwrap()).unwrap();
    assert_eq!(
        src.stream(0)
            .unwrap()
            .values(src.stream(0).unwrap().row(1))
            .unwrap(),
        [ONE, ZERO, ZERO]
    );
    doc["buffers"][0]["uri"] = json!("data:application/octet-stream;base64,AQE=");
    assert!(read(&doc).is_err());
    let mut bytes = fixture();
    bytes.pop();
    assert!(scene::import(Path::new("a.glb"), &bytes, &mut Inputs::default()).is_err());
}
#[test]
fn mechanical_plate_obj_mtl_ply_stl() {
    let d = temp("plate");
    let input = d.join("test.obj");
    fs::write(
        d.join("finish.mtl"),
        "newmtl copper\nKd 1 0.3 0\nPm 1\nPr 0.25\nnewmtl glass\nKd 0 1 1\nd 0.5\n",
    )
    .unwrap();
    fs::write(&input,"mtllib finish.mtl\no panel\nv 0 0 0\nv 2 0 0\nv 2 1 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nvn 0 0 1\nusemtl copper\nf -4/1/1 -3/2/1 -2/3/1\nusemtl glass\nf 1/1/1 3/3/1 4/4/1").unwrap();
    let native = load(&input).unwrap();
    for f in ["obj", "stl", "ply", "glb"] {
        let out = d.join(format!("again.{f}"));
        let p = package(native.clone(), &out).unwrap();
        p.publish().unwrap();
        if f == "stl" {
            assert_eq!(fs::metadata(&out).unwrap().len(), 84 + 2 * 50);
        }
        let src = Source::open(&out).unwrap();
        let tris = (0..array(&src.doc["nodes"]).unwrap().len())
            .map(|node| {
                src.geometry(Key { node, primitive: 0 }, &Changes::new())
                    .unwrap()
                    .faces
                    .len()
            })
            .sum::<usize>();
        assert_eq!(tris, 2);
        if matches!(f, "obj" | "glb") {
            assert_eq!(src.doc["materials"][1]["alphaMode"], "BLEND")
        }
    }
}
#[test]
fn texture_codecs_mips_and_orm() {
    let d = temp("maps");
    let data = Image {
        w: 13,
        h: 9,
        n: 3,
        kind: Sample::Unorm8,
        origin: [0; 2],
        pixels: (0..117).map(|x| [x, 255 - x, 50, 255]).collect(),
    };
    let input = d.join("source.png");
    fs::write(&input, data.encode("data").unwrap()).unwrap();
    for ext in ["tga", "bmp", "tiff", "webp", "jpg", "ktx2", "dds"] {
        let middle = d.join(format!("image.{ext}"));
        let out = d.join(format!("{ext}.png"));
        run(json!({"jobs":[{"input":input,"output":middle},{"input":middle,"output":out}]}))
            .unwrap();
        let image = Image::decode(&read(&out).unwrap()).unwrap();
        assert_eq!((image.w, image.h), (13, 9));
        if ext != "jpg" {
            assert_eq!(image.pixels, data.pixels)
        }
    }
    let orm = d.join("orm.png");
    run(json!({"jobs":[{"input":input,"output":orm,"operations":[{"op":"pack_orm","roughness":input,"metallic":input},{"op":"flip_normal_y"}]}]})).unwrap();
    assert_eq!(
        Image::decode(&read(&orm).unwrap()).unwrap().pixels[13],
        [13, 242, 13, 255]
    );
    for bc in ["bc1", "bc2", "bc3", "bc4", "bc5"] {
        let file = d.join(format!("{bc}.dds"));
        let mut ops = vec![json!({"op":"mipmaps"})];
        if bc == "bc4" {
            ops.insert(0, json!({"op":"channel","index":0}))
        }
        let r=run(json!({"jobs":[{"input":input,"output":file,"compression":bc,"operations":ops},{"input":file,"output":d.join(format!("{bc}.ktx2"))}]})).unwrap();
        assert_eq!(
            r["results"][1]["levels"],
            json!([[13, 9], [6, 4], [3, 2], [1, 1]])
        );
    }
}
#[test]
fn compressed_odd_extents_and_integrity() {
    let d = temp("compressed");
    let input = d.join("source.png");
    let img = Image {
        w: 13,
        h: 9,
        kind: Sample::Unorm8,
        n: 4,
        origin: [0; 2],
        pixels: (0..117)
            .map(|i| {
                let a = (i % 13) * 16;
                [a, a + 5, a + 10, 255 - a]
            })
            .collect(),
    };
    fs::write(&input, img.encode("data").unwrap()).unwrap();
    for (ext, codec) in [
        ("dds", "bc7"),
        ("ktx2", "bc7"),
        ("ktx2", "zstd"),
        ("ktx2", "zlib"),
        ("basis", "uastc"),
        ("basis", "etc1s"),
        ("ktx2", "uastc"),
        ("ktx2", "uastc_zstd"),
        ("ktx2", "etc1s"),
    ] {
        let compressed = d.join(format!("{codec}.{ext}"));
        let output = d.join(format!("{codec}-{ext}.png"));
        run(json!({"jobs":[{"input":input,"output":compressed,"compression":codec},{"input":compressed,"output":output}]})).unwrap();
        let decoded = Image::decode(&read(&output).unwrap()).unwrap();
        assert_eq!((decoded.w, decoded.h, decoded.n), (13, 9, 4));
        let err: u32 = decoded
            .pixels
            .iter()
            .flatten()
            .zip(img.pixels.iter().flatten())
            .map(|(a, b)| a.abs_diff(*b))
            .sum();
        if matches!(codec, "zstd" | "zlib") {
            assert_eq!(err, 0);
        } else {
            assert!(err <= 13 * 9 * 4 * 10, "{ext}/{codec}: {err}");
        }
        let r=run(json!({"jobs":[{"input":input,"output":compressed,"compression":codec,"operations":[{"op":"mipmaps"}]},{"input":compressed,"output":d.join("unpacked.dds")}]})).unwrap();
        assert_eq!(
            r["results"][1]["levels"],
            json!([[13, 9], [6, 4], [3, 2], [1, 1]])
        );
        let mut bytes = read(&compressed).unwrap();
        bytes.pop();
        fs::write(&compressed, bytes).unwrap();
        assert!(
            run(json!({"jobs":[{"input":compressed,"output":d.join("invalid.dds")}]})).is_err()
        );
    }
    assert!(run(json!({"jobs":[{"input":input,"output":d.join("bad.dds"),"compression":"bc6h","sample":"float16"}]})).is_err());
}

#[test]
fn hdr_blocks_and_exr_scanline_groups() {
    let d = temp("hdr-codecs");
    let src = d.join("in.exr");
    for k in [Sample::Float16, Sample::Float32] {
        let data = Image::quantize(33, 19, 3, k, &[[UNIT * 4, UNIT, -UNIT, UNIT]; 627]).unwrap();
        fs::write(&src, data.encode("linear_srgb").unwrap()).unwrap();
        for c in ["zip", "zips", "rle"] {
            let file = d.join(format!("{c}.exr"));
            run(json!({"jobs":[{"input":src,"output":file,"compression":c}]})).unwrap();
            let mut bytes = read(&file).unwrap();
            assert_eq!(Image::decode(&bytes).unwrap().pixels, data.pixels);
            bytes.pop();
            assert!(Image::decode(&bytes).is_err());
        }
        for ext in ["dds", "ktx2"] {
            let file = d.join(format!("hdr.{ext}"));
            let output = d.join("out.exr");
            assert!(run(json!({"jobs":[{"input":src,"output":file,"sample":"float16","compression":"bc6h"}]})).is_err());
            run(json!({"jobs":[{"input":src,"output":file,"sample":"float16","compression":"bc6h_signed"},{"input":file,"output":output}]})).unwrap();
            let img = Image::decode(&read(&output).unwrap()).unwrap();
            assert_eq!(
                (img.kind, img.n, img.w, img.h),
                (Sample::Float16, 3, 33, 19)
            );
            for p in img.values("signed").unwrap() {
                assert!(
                    p[0].abs_diff(4 * UNIT) < (UNIT / 4) as u64
                        && p[2].abs_diff(-UNIT) < (UNIT / 8) as u64
                );
            }
        }
    }
}

#[test]
fn basis_only_gltf_material_exports_standard_png() {
    let d = temp("basis-texture");
    let input = d.join("source.png");
    let ktx = d.join("compressed.ktx2");
    let img = Image {
        w: 4,
        h: 4,
        kind: Sample::Unorm8,
        n: 3,
        origin: [0; 2],
        pixels: vec![[28, 55, 107, 255]; 16],
    };
    fs::write(&input, img.encode("data").unwrap()).unwrap();
    run(json!({"jobs":[{"input":input,"output":ktx,"compression":"uastc","operations":[{"op":"mipmaps"}]}]})).unwrap();
    let mut glb = fixture();
    let end = 20 + word(&glb, 12).unwrap();
    let mut doc = strict_json(&glb[20..end]).unwrap();
    let mut bin = glb.split_off(end + 8);
    let data = read(&ktx).unwrap();
    let index = push_array(
        &mut doc,
        "bufferViews",
        json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}),
    );
    bin.extend(data);
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    doc["extensionsUsed"] = json!(["KHR_texture_basisu"]);
    doc["extensionsRequired"] = doc["extensionsUsed"].clone();
    doc["images"] = json!([{"bufferView":index,"mimeType":"image/ktx2"}]);
    doc["textures"] = json!([{"extensions":{"KHR_texture_basisu":{"source":0}}}]);
    doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":0});
    let path = d.join("source.glb");
    let bytes = scene::container(doc.clone(), bin.clone(), false).unwrap();
    let native = scene::import(&path, &bytes, &mut Inputs::default()).unwrap();
    package_with(native, &d.join("out.glb"), Some("blender"))
        .unwrap()
        .publish()
        .unwrap();
    let sidecar = Image::decode(&read(&d.join("out.blender.0.base_color.png")).unwrap()).unwrap();
    assert_eq!((sidecar.w, sidecar.h), (4, 4));
    assert_eq!(sidecar.pixels, img.pixels);
    doc["textures"][0]["extensions"]["KHR_texture_basisu"]["source"] = json!(1);
    assert!(
        scene::import(
            &path,
            &scene::container(doc, bin, false).unwrap(),
            &mut Inputs::default()
        )
        .is_err()
    );
}

#[test]
fn indexed_transparency_and_gray_alpha() {
    for (ct, pixels, expected) in [
        (
            png::ColorType::Indexed,
            vec![1, 0],
            [[4, 5, 6, 255], [1, 2, 3, 7]],
        ),
        (
            png::ColorType::GrayscaleAlpha,
            vec![10, 20, 30, 40],
            [[10, 10, 10, 20], [30, 30, 30, 40]],
        ),
    ] {
        let mut bytes = vec![];
        let mut enc = png::Encoder::new(&mut bytes, 2, 1);
        enc.set_color(ct);
        if ct == png::ColorType::Indexed {
            enc.set_palette(vec![1, 2, 3, 4, 5, 6]);
            enc.set_trns(vec![7]);
        }
        let mut writer = enc.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        assert_eq!(Image::decode(&bytes).unwrap().pixels, expected);
    }
}

#[test]
fn hdr_linear_high_resolution() {
    let d = temp("hdr");
    for k in [Sample::Float16, Sample::Float32] {
        let img = Image::quantize(
            9,
            2,
            3,
            k,
            &[[crate::texel::UNIT * 4, crate::texel::UNIT, 0, 0]; 18],
        )
        .unwrap();
        let a = d.join("a.exr");
        let b = d.join("b.hdr");
        let c = d.join("c.exr");
        fs::write(&a, img.encode("linear_srgb").unwrap()).unwrap();
        run(json!({"jobs":[{"input":a,"output":b},{"input":b,"output":c}]})).unwrap();
        assert_eq!(
            Image::decode(&read(&c).unwrap())
                .unwrap()
                .values("hdr")
                .unwrap(),
            img.values("hdr").unwrap()
        );
    }
    let mut img = Image {
        w: 4096,
        h: 1024,
        n: 1,
        kind: Sample::Unorm16,
        origin: [0; 2],
        pixels: vec![[0, 0, 0, 65535]; 4096 * 1024],
    };
    img.pixels.last_mut().unwrap()[0] = 65534;
    let a = d.join("finish_ao.1001.png");
    let b = d.join("master.tif");
    let c = d.join("check.png");
    fs::write(&a, img.encode("data").unwrap()).unwrap();
    run(json!({"jobs":[{"input":a,"output":b},{"input":b,"output":c},{"input":d,"output":d.join("bindings.json")}]})).unwrap();
    assert_eq!(
        Image::decode(&read(&c).unwrap()).unwrap().pixels,
        img.pixels
    );
    let sets = crate::script::document(&d.join("bindings.json")).unwrap();
    assert_eq!(sets["sets"][0]["udim"], 1001);
    let tiled=run(json!({"jobs":[{"input":d.join("finish_ao.<UDIM>.png"),"output":d.join("plane.<UDIM>.tif")}]})).unwrap();
    assert_eq!(tiled["results"][0]["tiles"][0]["udim"], "1001");
    assert_eq!(read(&b).unwrap(), read(&d.join("plane.1001.tif")).unwrap());
}

#[test]
fn textured_presets_and_reconstruction() {
    let d = temp("preset");
    let p = Image {
        w: 1,
        h: 1,
        n: 3,
        kind: Sample::Unorm8,
        origin: [0; 2],
        pixels: vec![[17, 32, 77, 255]],
    };
    fs::write(d.join("maps.png"), p.encode("data").unwrap()).unwrap();
    fs::write(d.join("coat.mtl"),"newmtl coat\nPr 1\nnorm maps.png\nmap_Kd maps.png\nmap_Pr maps.png\nmap_Pm maps.png\nmap_Ka maps.png").unwrap();
    let input = d.join("coat.obj");
    fs::write(&input,"mtllib coat.mtl\nusemtl coat\nv 0 0 0\nv 1 0 0\nv 0 1 0\nvt 0 0\nvt 1 0\nvt 0 1\nf 1/1 2/2 3/3").unwrap();
    let glb = d.join("asset.glb");
    run(json!({"jobs":[{"input":input,"output":glb,"preset":"unity"},{"input":glb,"output":d.join("rebuilt.obj"),"preset":"unreal_engine"}]})).unwrap();
    let mask = Image::decode(&read(&d.join("asset.unity.2.mask_2.png")).unwrap()).unwrap();
    assert_eq!(mask.pixels[0], [17, 17, 255, 238]);
    let normal =
        Image::decode(&read(&d.join("rebuilt.unreal_engine.0.normal.png")).unwrap()).unwrap();
    assert_eq!(normal.pixels[0], [17, 223, 77, 255]);
    let s = Source::open(&d.join("rebuilt.obj")).unwrap();
    assert_eq!(s.doc["materials"][0]["occlusionTexture"]["index"], 2);
    assert_eq!(
        s.doc["materials"][0]["pbrMetallicRoughness"]["metallicFactor"],
        1
    );
    assert!(load(&d.join("absent.obj")).is_err());
    assert!(
        static_mesh::import(
            Path::new("bad.obj"),
            b"v 0 0 0\nf 1 1 1",
            &mut Inputs::default()
        )
        .is_err()
    );
    assert!(
        static_mesh::import(
            Path::new("bad.obj"),
            b"mtllib ../bad.mtl",
            &mut Inputs::default()
        )
        .is_err()
    );
}

#[test]
fn rejects_node_cycles_and_preserves_singular_rest_scale() {
    let mut raw = fixture();
    let n = word(&raw, 12).unwrap();
    let mut doc = strict_json(&raw[20..20 + n]).unwrap();
    let bin = raw.split_off(28 + n);
    doc["nodes"][3]["scale"] = json!([0, 1, 1]);
    let input = scene::container(doc.clone(), bin.clone(), false).unwrap();
    let scene = Source::decode(
        scene::import(Path::new("zero.glb"), &input, &mut Inputs::default()).unwrap(),
    )
    .unwrap();
    assert_eq!(scene.doc["nodes"][3]["scale"], json!([0, 1, 1]));
    assert!(scene.world(3).is_err());
    doc["nodes"][3]["children"] = json!([2]);
    doc["nodes"][2]["children"] = json!([3]);
    let invalid = scene::container(doc, bin, false).unwrap();
    assert!(
        scene::import(Path::new("cycle.glb"), &invalid, &mut Inputs::default())
            .unwrap_err()
            .message
            .contains("cycle")
    );
}

#[test]
fn bounds_match_rounded_components_and_reject_forged_extrema() {
    let mut bytes = fixture();
    let len = word(&bytes, 12).unwrap();
    let mut doc = strict_json(&bytes[20..20 + len]).unwrap();
    let mut bin = bytes.split_off(28 + len);
    let decimal = ONE / num(10);
    let raw = decimal.encode_component();
    bin[12..16].copy_from_slice(&raw);
    doc["accessors"][0]["max"][0] = json!(decimal);
    let src = scene::import(
        Path::new("bound.glb"),
        &scene::container(doc.clone(), bin.clone(), false).unwrap(),
        &mut Inputs::default(),
    )
    .unwrap();
    let imported = Source::decode(src).unwrap();
    let expected = Q::decode_component(raw);
    assert_ne!(expected, decimal);
    assert_eq!(imported.doc["accessors"][0]["max"][0], json!(expected));
    doc["accessors"][0]["max"][0] = json!(1);
    assert!(
        scene::import(
            Path::new("bad.glb"),
            &scene::container(doc, bin, false).unwrap(),
            &mut Inputs::default()
        )
        .is_err()
    );
}
