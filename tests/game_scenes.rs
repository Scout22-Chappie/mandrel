//! Exercise the GLB itself, not just the production report. The animated
//! skeleton lives under a tree whose mesh changes; two other roots use it.
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Work {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("mandrel-scenes-{}-{name}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn run(&self, args: &[&str], success: bool) {
        let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&self.0)
            .env_remove("MANDREL_SW_ASSET")
            .env_remove("MANDREL_STRATAWEAVE_CAPABILITIES")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{args:?}: {} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn write(&self, path: &str, v: &Value) {
        fs::write(self.0.join(path), serde_json::to_vec(v).unwrap()).unwrap();
    }
    fn read(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
    }
    fn deliver(&self, config: &Value, success: bool) {
        self.write("runtime.json", config);
        self.run(
            &[
                "convert",
                "input.gltf",
                "-o",
                "asset.glb",
                "--preset",
                "strataweave",
                "--metadata",
                "runtime.json",
                "--verify-after-write",
            ],
            success,
        );
    }
    fn validate(&self, meta: &Value, success: bool) {
        self.write("asset.swasset.json", meta);
        self.run(
            &["validate-target", "asset.glb", "--target", "strataweave"],
            success,
        );
    }
    fn glb(&self) -> (Value, Vec<u8>) {
        let bytes = fs::read(self.0.join("asset.glb")).unwrap();
        let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        (serde_json::from_slice(&bytes[20..end]).unwrap(), bytes)
    }

    fn fixture(&self) -> Value {
        let mut doc = json!({"asset":{"version":"2.0"},"scene":0,
            "scenes":[{"name":"preview","nodes":[5]},{"name":"assembly","nodes":[1,2,0,5]}],
            "nodes":[
                {"name":"axis","translation":[1,0,0],"children":[3,4,6]},
                {"mesh":0,"skin":0}, {"mesh":0,"skin":0},
                {"name":"socket","translation":[1,0,0]},
                {"mesh":1,"translation":[10,0,0],"scale":[-1,1,1]},
                {"mesh":2,"translation":[3,1,0]},
                {"mesh":1,"translation":[6,0,0]}],
            "materials":[{"name":"pin"},{"name":"panel","pbrMetallicRoughness":{"baseColorTexture":{"index":0}}}],
            "textures":[{"source":0}],"images":[{"uri":"panel.png"}],
            "accessors":[], "bufferViews":[]});
        let mut bin = Vec::new();
        let mut add = |mut a: Value, data: Vec<u8>| {
            let id = doc["accessors"].as_array().unwrap().len();
            bin.resize(bin.len().next_multiple_of(4), 0);
            a["bufferView"] = json!(id);
            doc["accessors"].as_array_mut().unwrap().push(a);
            doc["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}));
            bin.extend(data);
            id
        };
        let pin = add(
            json!({"type":"VEC3","componentType":5126,"count":3,"min":[0,0,0],"max":[1,1,0]}),
            words([0, 0, 0, 1, 0, 0, 0, 1, 0]),
        );
        let joints = add(
            json!({"type":"VEC4","componentType":5121,"count":3}),
            vec![0; 12],
        );
        let weights = add(
            json!({"type":"VEC4","componentType":5121,"normalized":true,"count":3}),
            [255, 0, 0, 0].repeat(3),
        );
        let pin_delta = add(
            json!({"type":"VEC3","componentType":5126,"count":3,"min":[0,0,1],"max":[0,0,1]}),
            words([0, 0, 1]).repeat(3),
        );
        let bind = add(
            json!({"type":"MAT4","componentType":5126,"count":1}),
            words([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]),
        );
        let panel = add(
            json!({"type":"VEC3","componentType":5126,"count":25,"min":[0,0,0],"max":[4,4,0]}),
            (0..25).flat_map(|i| words([i % 5, i / 5, 0])).collect(),
        );
        let uv = add(
            json!({"type":"VEC2","componentType":5126,"count":25}),
            (0..25).flat_map(|i| words([i % 5, i / 5])).collect(),
        );
        let panel_delta = add(
            json!({"type":"VEC3","componentType":5126,"count":25,"min":[0,0,1],"max":[0,0,1]}),
            words([0, 0, 1]).repeat(25),
        );
        let mut faces = vec![];
        for y in 0..4 {
            for x in 0..4 {
                let i = y * 5 + x;
                faces.extend([i, i + 1, i + 6, i, i + 6, i + 5]);
            }
        }
        let indices = add(
            json!({"type":"SCALAR","componentType":5121,"count":faces.len()}),
            faces,
        );
        let time = add(
            json!({"type":"SCALAR","componentType":5126,"count":2,"min":[0],"max":[1]}),
            words([0, 1]),
        );
        let motion = add(
            json!({"type":"VEC3","componentType":5126,"count":2}),
            words([1, 0, 0, 2, 0, 0]),
        );
        let curve = add(
            json!({"type":"SCALAR","componentType":5126,"count":2}),
            words([0, 1]),
        );
        doc["meshes"] = json!([
            {"weights":[0],"primitives":[{"attributes":{"POSITION":pin,"JOINTS_0":joints,"WEIGHTS_0":weights},"targets":[{"POSITION":pin_delta}],"material":0}]},
            {"weights":[0],"primitives":[{"indices":indices,"attributes":{"POSITION":panel,"TEXCOORD_0":uv},"targets":[{"POSITION":panel_delta}],"material":1}]},
            {"primitives":[{"attributes":{"POSITION":pin},"material":0}]}]);
        doc["skins"] = json!([{"joints":[3],"skeleton":0,"inverseBindMatrices":bind}]);
        doc["animations"] = json!([{"samplers":[{"input":time,"output":motion},{"input":time,"output":curve}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}},
                        {"sampler":1,"target":{"node":1,"path":"weights"}},
                        {"sampler":1,"target":{"node":4,"path":"weights"}}]}]);
        doc["buffers"] = json!([{"uri":"input.bin","byteLength":bin.len()}]);
        fs::write(self.0.join("input.bin"), bin).unwrap();
        let mut encoder =
            png::Encoder::new(fs::File::create(self.0.join("panel.png")).unwrap(), 2, 1);
        encoder.set_color(png::ColorType::Rgb);
        let mut png = encoder.write_header().unwrap();
        png.write_image_data(&[17, 39, 244, 197, 40, 11]).unwrap();
        png.finish().unwrap();
        self.write("input.gltf", &doc);
        doc
    }
}

fn words<const N: usize>(values: [usize; N]) -> Vec<u8> {
    values
        .into_iter()
        .flat_map(|i| [0u32, 0x3f800000, 0x40000000, 0x40400000, 0x40800000][i].to_le_bytes())
        .collect()
}
fn id(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}

#[test]
fn progressive_scenes_preserve_rig_channels_bounds_materials_and_shared_streams() {
    let work = Work::new("rig");
    let src = work.fixture();
    let config = json!({"scene":1,"sockets":[{"name":"tip","node":3}],"lod":{"levels":[
        {"distance":5,"target_triangles":32},{"distance":10,"target_triangles":30},{"distance":20,"target_triangles":30}]}});
    work.deliver(&config, true);
    let meta = work.read("asset.swasset.json");
    let report = work.read("asset.mandrel.report.json");
    assert_eq!(meta["scene"], 1);
    assert_eq!(meta["sockets"], config["sockets"]);
    assert_eq!(
        meta["lods"],
        json!([{"scene":2,"distance":5},{"scene":3,"distance":10},{"scene":4,"distance":20}])
    );
    assert!(
        report["loss_ids"]
            .as_array()
            .unwrap()
            .contains(&json!("topology"))
    );
    assert!(!work.0.join("asset.lod1.glb").exists());
    let (doc, bytes) = work.glb();
    assert_eq!(doc["scene"], 0);
    assert_eq!(doc["scenes"][0], src["scenes"][0]);
    assert_eq!(doc["scenes"][1], src["scenes"][1]);
    assert_eq!(doc["nodes"][3], src["nodes"][3]);
    assert_eq!(doc["materials"], src["materials"]);
    assert_eq!(doc["textures"], src["textures"]);
    assert_eq!(doc["images"].as_array().unwrap().len(), 1);
    let image = &doc["bufferViews"][id(&doc["images"][0]["bufferView"])];
    let start = 28
        + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize
        + id(&image["byteOffset"]);
    assert_eq!(
        &bytes[start..start + id(&image["byteLength"])],
        fs::read(work.0.join("panel.png")).unwrap()
    );
    assert_eq!(doc["meshes"].as_array().unwrap().len(), 5);
    assert_eq!(doc["scenes"][3]["nodes"], doc["scenes"][4]["nodes"]);
    assert_eq!(report["lods"][2]["added_buffer_bytes"], 0);
    let animation = &doc["animations"][0];
    assert_eq!(animation["samplers"], src["animations"][0]["samplers"]);
    assert_eq!(animation["channels"].as_array().unwrap().len(), 9);
    let node = |v: &Value| &doc["nodes"][id(v)];
    for (scene, triangles) in [(1usize, 34usize), (2, 32), (3, 30), (4, 30)] {
        let roots = &doc["scenes"][scene]["nodes"];
        assert_eq!(roots[3], 5);
        let axis = node(&roots[2]);
        let children = &axis["children"];
        assert_eq!(node(&children[0]), &src["nodes"][3]);
        assert_eq!(axis["translation"], src["nodes"][0]["translation"]);
        let a = node(&roots[0]);
        let b = node(&roots[1]);
        assert_eq!(a["mesh"], 0);
        assert_eq!(b["mesh"], a["mesh"]);
        assert_eq!(a["skin"], b["skin"]);
        let skin = &doc["skins"][id(&a["skin"])];
        assert_eq!(skin["joints"][0], children[0]);
        assert_eq!(skin["skeleton"], roots[2]);
        assert_eq!(
            skin["inverseBindMatrices"],
            src["skins"][0]["inverseBindMatrices"]
        );
        for (target, path, sampler) in [
            (&roots[2], "translation", 0),
            (&roots[0], "weights", 1),
            (&children[1], "weights", 1),
        ] {
            assert!(
                animation["channels"]
                    .as_array()
                    .unwrap()
                    .contains(&json!({"target":{"node":target,"path":path},"sampler":sampler}))
            );
        }
        let panel = node(&children[1]);
        assert_eq!(panel["mesh"], node(&children[2])["mesh"]);
        let p = &doc["meshes"][id(&panel["mesh"])]["primitives"][0];
        let stream = |v: &Value| &doc["accessors"][id(v)];
        assert_eq!(p["material"], 1);
        assert_eq!(id(&stream(&p["indices"])["count"]) / 3 + 2, triangles);
        let xyz = stream(&p["attributes"]["POSITION"]);
        assert_eq!(xyz["count"], stream(&p["targets"][0]["POSITION"])["count"]);
        assert_eq!(
            xyz["count"],
            stream(&p["attributes"]["TEXCOORD_0"])["count"]
        );
        // The mirrored panel and its unmirrored instance must still coincide
        // in world X, including their animated parent's rest translation.
        for child in [&children[1], &children[2]] {
            let n = node(child);
            let shift =
                axis["translation"][0].as_i64().unwrap() + n["translation"][0].as_i64().unwrap();
            let scale = n["scale"][0].as_i64().unwrap_or(1);
            let mut x = ["min", "max"].map(|k| shift + scale * xyz[k][0].as_i64().unwrap());
            x.sort_unstable();
            assert_eq!(x, [7, 11]);
        }
        if scene > 1 {
            let level = &report["lods"][scene - 2];
            assert_eq!(level["scene"], scene);
            assert_eq!(level["distance"], meta["lods"][scene - 2]["distance"]);
            assert_eq!(level["triangles"], triangles);
            assert!(level.get("path").is_none());
        }
    }
    work.run(&["convert", "asset.glb", "-o", "back.mgb"], true);
    work.run(&["convert", "back.mgb", "-o", "round.glb"], true);
    assert_eq!(fs::read(work.0.join("round.glb")).unwrap(), bytes);
}

#[test]
fn reduced_material_variants_still_share_position_streams() {
    let w = Work::new("shared-streams");
    let mut src = w.fixture();
    let mut variant = src["meshes"][1].clone();
    variant["primitives"][0]["material"] = json!(0);
    src["meshes"].as_array_mut().unwrap().push(variant);
    src["nodes"][6]["mesh"] = json!(3);
    w.write("input.gltf", &src);
    w.deliver(
        &json!({"scene":1,"lod":{"distance":10,"target_triangles":10}}),
        true,
    );
    let (doc, _) = w.glb();
    let axis = &doc["nodes"][id(&doc["scenes"][2]["nodes"][2])];
    let primitive = |k: usize| {
        let node = &doc["nodes"][id(&axis["children"][k])];
        &doc["meshes"][id(&node["mesh"])]["primitives"][0]
    };
    let a = primitive(1);
    let b = primitive(2);
    assert_eq!(a["material"], 1);
    assert_eq!(b["material"], 0);
    assert_eq!(a["attributes"], b["attributes"]);
    assert!(id(&doc["accessors"][id(&a["attributes"]["POSITION"])]["count"]) < 25);
}

#[test]
fn implicit_scene_becomes_explicit_without_copying_an_unchanged_rig() {
    let w = Work::new("implicit");
    let mut src = w.fixture();
    for key in ["scene", "scenes"] {
        src.as_object_mut().unwrap().remove(key);
    }
    w.write("input.gltf", &src);
    w.deliver(&json!({"lod":{"distance":12,"ratio":1}}), true);
    let (doc, _) = w.glb();
    for key in ["nodes", "skins", "animations", "meshes"] {
        assert_eq!(doc[key], src[key]);
    }
    assert_eq!(
        doc["scenes"],
        json!([{"nodes":[0,1,2,5]},{"nodes":[0,1,2,5]}])
    );
    assert_eq!(
        w.read("asset.swasset.json")["lods"],
        json!([{"scene":1,"distance":12}])
    );
}

#[test]
fn rejects_missing_ambiguous_or_unrepresentable_transitions_before_publishing() {
    let w = Work::new("invalid");
    w.fixture();
    let many = (1..=65)
        .map(|distance| json!({"ratio":1,"distance":distance}))
        .collect::<Vec<_>>();
    for lod in [
        json!({"ratio":1}),
        json!({"distance":0,"ratio":1}),
        json!({"distance":-1,"ratio":1}),
        json!({"distance":"12","ratio":1}),
        json!({"levels":many}),
        json!({"levels":[{"distance":9,"ratio":1},{"distance":8,"ratio":1}]}),
        serde_json::from_str(
            r#"{"levels":[{"distance":1,"ratio":1},{"distance":1.00000005960464478,"ratio":1}]}"#,
        )
        .unwrap(),
        json!({"levels":[{"distance":16777216,"ratio":1},{"distance":16777217,"ratio":1}]}),
    ] {
        w.deliver(&json!({"scene":1,"lod":lod}), false);
    }
    for file in [
        "asset.glb",
        "asset.swasset.json",
        "asset.mandrel.report.json",
    ] {
        assert!(!w.0.join(file).exists());
    }
}

#[test]
fn scene_roots_must_be_distinct_and_parentless() {
    let w = Work::new("roots");
    let mut doc = w.fixture();
    for roots in [json!([5, 5]), json!([3])] {
        doc["scenes"][0]["nodes"] = roots;
        w.write("input.gltf", &doc);
        w.deliver(&json!({}), false);
    }
    assert!(!w.0.join("asset.glb").exists());
}

#[test]
fn validates_external_scene_references_against_the_selected_base() {
    let w = Work::new("authored");
    w.fixture();
    w.deliver(&json!({"scene":1,"lods":[{"distance":15,"scene":0}]}), true);
    // External sidecars have no producer stamp. A stale identity must not be
    // the reason any malformed reference below is rejected.
    fs::remove_file(w.0.join("asset.mandrel.report.json")).unwrap();
    let mut meta = w.read("asset.swasset.json");
    w.validate(&meta, true);
    meta["scene"] = json!(2);
    w.validate(&meta, false);
    meta.as_object_mut().unwrap().remove("scene");
    w.validate(&meta, false); // GLB default scene 0 cannot also be a level.
    meta["lods"] = json!([{"distance":15,"scene":1}]);
    w.validate(&meta, true);
    for lods in [
        json!([{"distance":15,"scene":2}]),
        json!([{"distance":15,"scene":1,"uri":"a.glb"}]),
        json!([{"distance":15,"scene":1},{"distance":30,"scene":1}]),
        json!([{"distance":0,"scene":1}]),
    ] {
        meta["lods"] = lods;
        w.validate(&meta, false);
    }
    meta.as_object_mut().unwrap().remove("lods");
    w.validate(&meta, true);
}
