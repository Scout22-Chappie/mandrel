//! Runtime estimates through public exchange and inspection, without GPU execution.
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};

struct Scene {
    dir: PathBuf,
    doc: Value,
    bin: Vec<u8>,
}

impl Scene {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("mandrel-budget-{name}-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self {
            dir,
            doc: json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
                "nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
                "accessors":[],"bufferViews":[]}),
            bin: Vec::new(),
        }
    }

    fn accessor(&mut self, shape: &str, component: u32, count: usize, bytes: &[u8]) -> usize {
        self.bin.resize(self.bin.len().next_multiple_of(4), 0);
        let id = self.doc["bufferViews"].as_array().unwrap().len();
        self.doc["bufferViews"].as_array_mut().unwrap().push(json!({
            "buffer":0,"byteOffset":self.bin.len(),"byteLength":bytes.len()}));
        self.doc["accessors"].as_array_mut().unwrap().push(json!({
            "bufferView":id,"type":shape,"componentType":component,"count":count}));
        self.bin.extend(bytes);
        id
    }

    fn vectors(&mut self, vectors: &[[u8; 3]]) -> usize {
        // Only the two exact binary32 encodings of zero and one are needed.
        let data = vectors
            .iter()
            .flatten()
            .flat_map(|&x| (u32::from(x) * 0x3f80_0000).to_le_bytes())
            .collect::<Vec<_>>();
        self.accessor("VEC3", 5126, vectors.len(), &data)
    }

    fn save(&mut self) {
        self.doc["buffers"] = json!([{"uri":"data.bin","byteLength":self.bin.len()}]);
        fs::write(self.dir.join("data.bin"), &self.bin).unwrap();
        fs::write(
            self.dir.join("scene.gltf"),
            serde_json::to_vec(&self.doc).unwrap(),
        )
        .unwrap();
    }

    fn run(&self, args: &[&str], success: bool) -> Value {
        let result = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&self.dir)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            result.status.success(),
            success,
            "{args:?}: {} {}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
        if success {
            serde_json::from_slice(&result.stdout).unwrap()
        } else {
            serde_json::from_slice::<Value>(&result.stderr).unwrap()["error"].take()
        }
    }

    fn strataweave(&self, meta: &Value, success: bool) -> Value {
        fs::write(
            self.dir.join("runtime.json"),
            serde_json::to_vec(meta).unwrap(),
        )
        .unwrap();
        self.run(
            &[
                "convert",
                "scene.gltf",
                "-o",
                "asset.glb",
                "--preset",
                "strataweave",
                "--metadata",
                "runtime.json",
                "--dry-run",
            ],
            success,
        )
    }
    fn limit(&self, limits: &str, success: bool) -> Value {
        fs::write(self.dir.join("limits.json"), limits).unwrap();
        self.run(
            &[
                "inspect-runtime-budget",
                "scene.glb",
                "--config",
                "limits.json",
            ],
            success,
        )
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.dir).unwrap();
    }
}

#[test]
fn transformed_shared_mesh_and_instanced_draws_obey_inclusive_limits() {
    let mut s = Scene::new("instances");
    let position = s.vectors(&[[0, 0, 0], [1, 0, 0], [0, 1, 0], [1, 1, 0]]);
    s.doc["accessors"][position]["min"] = json!([0, 0, 0]);
    s.doc["accessors"][position]["max"] = json!([1, 1, 0]);
    let strip = s.accessor("SCALAR", 5121, 4, &[0, 1, 2, 3]);
    let fan = s.accessor("SCALAR", 5121, 4, &[0, 1, 3, 2]);
    let offsets = s.vectors(&[[0, 0, 0], [1, 0, 0]]);
    let wind = s.accessor("SCALAR", 5126, 2, &[0; 8]);
    s.doc["materials"] = json!([{"name":"a"},{"name":"b"}]);
    s.doc["meshes"] = json!([{"primitives":[
        {"attributes":{"POSITION":position},"mode":5,"indices":strip,"material":0},
        {"attributes":{"POSITION":position},"mode":6,"indices":fan,"material":1}
    ]}]);
    s.doc["extensionsUsed"] = json!(["EXT_mesh_gpu_instancing"]);
    s.doc["nodes"] = json!([
        {"children":[1,2],"translation":[2,1,3]},
        {"mesh":0,"scale":[-1,1,1]},
        {"mesh":0,"children":[3],"extensions":{"EXT_mesh_gpu_instancing":{"attributes":{"TRANSLATION":offsets,"_WIND":wind}}}},
        {"mesh":0,"translation":[0,0,1]}
    ]);
    s.save();
    s.run(&["convert", "scene.gltf", "-o", "scene.glb"], true);
    let report = s.limit(
        r#"{"instances":4,"gpu_bytes":328,"triangles":16,"textures":0}"#,
        true,
    );
    let m = &report["metrics"];
    assert_eq!(m["unique_vertices"], 4);
    assert_eq!(m["unique_triangles"], 4);
    assert_eq!(m["triangles"], 16);
    assert_eq!(m["vertices"], 32);
    assert_eq!(m["submeshes"], 2);
    assert_eq!(m["material_slots"], 2);
    assert_eq!(m["instances"], 4);
    assert_eq!(m["draw_calls"], 6);
    assert_eq!(m["gpu_bytes"], 328); // 48 positions + 8 custom + 16 indices + 4 matrices.
    assert_eq!(report["passed"], true);
    assert_eq!(report["violations"], json!([]));
    let failure = s.limit(r#"{"triangles":15,"gpu_bytes":327,"vertices":32}"#, false);
    assert_eq!(failure["code"], "runtime_budget_exceeded");
    let details = &failure["details"];
    assert_eq!(details["passed"], false);
    let violations = details["violations"].as_array().unwrap();
    assert_eq!(violations.len(), 2);
    assert!(violations.contains(&json!({"metric":"triangles","actual":16,"limit":15})));
    assert!(violations.contains(&json!({"metric":"gpu_bytes","actual":328,"limit":327})));
    for invalid in [
        r#"{"triangle":1}"#,
        r#"{"bones":-1}"#,
        r#"{"vertices":1.5}"#,
        r#"{"draw_calls":false}"#,
        r#"{"gpu_bytes":null}"#,
        "[]",
    ] {
        let failure = s.limit(invalid, false);
        assert_eq!(failure["code"], "invalid_exchange", "{failure}");
    }
}

#[test]
fn multiple_skins_measure_positive_influences_and_shared_morph_channels() {
    let mut s = Scene::new("skins");
    let positions = s.vectors(&[[0, 0, 0], [1, 0, 0], [0, 1, 0]]);
    let deltas = s.vectors(&[[0, 0, 0], [0, 0, 1], [0, 0, 0]]);
    let j0 = s.accessor("VEC4", 5121, 3, &[0, 1, 2, 3, 1, 0, 0, 0, 3, 0, 0, 0]);
    let w0 = s.accessor(
        "VEC4",
        5121,
        3,
        &[51, 51, 51, 51, 255, 0, 0, 0, 255, 0, 0, 0],
    );
    let j1 = s.accessor("VEC4", 5121, 3, &[4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let w1 = s.accessor("VEC4", 5121, 3, &[51, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    for id in [w0, w1] {
        s.doc["accessors"][id]["normalized"] = json!(true);
    }
    let attrs =
        json!({"POSITION":positions,"JOINTS_0":j0,"WEIGHTS_0":w0,"JOINTS_1":j1,"WEIGHTS_1":w1});
    s.doc["meshes"] = json!([{"primitives":[
        {"attributes":attrs,"targets":[{"POSITION":deltas}],"material":0},
        {"attributes":attrs,"targets":[{"POSITION":deltas}],"material":1}
    ]}]);
    s.doc["materials"] = json!([{}, {}]);
    s.doc["scenes"][0]["nodes"] = json!([0, 1, 2]);
    s.doc["nodes"] =
        json!([{"mesh":0,"skin":0},{"mesh":0,"skin":1},{"children":[3,4,5,6,7]},{},{},{},{},{}]);
    s.doc["skins"] = json!([{"joints":[2,3,4,5,6]},{"joints":[2,3,4,5,7]}]);
    s.save();
    s.run(&["convert", "scene.gltf", "-o", "scene.mgb"], true);
    let report = s.run(&["inspect-runtime-budget", "scene.mgb"], true);
    let m = &report["metrics"];
    assert_eq!(m["max_influences_per_vertex"], 5);
    assert_eq!(m["bones"], 6);
    assert_eq!(m["morph_targets"], 1);
    assert_eq!(m["draw_calls"], 4);
    assert_eq!(report["gpu_breakdown"]["joint_palette_bytes"], 640);
    assert_eq!(report["gpu_breakdown"]["vertex_bytes"], 120);
    assert_eq!(report["gpu_breakdown"]["morph_weight_bytes"], 8);
    s.doc["skins"][1]["joints"] = json!([2, 3, 4, 5]);
    s.save();
    let err = s.run(&["inspect-runtime-budget", "scene.gltf"], false);
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains("joint 4 outside skin 1")
    );
}

fn png(scene: &Scene, path: &str, w: u32, h: u32, depth: png::BitDepth) {
    let mut encoder = png::Encoder::new(fs::File::create(scene.dir.join(path)).unwrap(), w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(depth);
    let size = (w * h * 4) as usize
        * if depth == png::BitDepth::Sixteen {
            2
        } else {
            1
        };
    let pixels = (0..size).map(|i| (i * 13) as u8).collect::<Vec<_>>();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
}

#[test]
fn strataweave_counts_decoded_streams_and_prefab_expansion_independently() {
    let mut s = Scene::new("decoded");
    let pos = s.vectors(&[[0, 0, 0], [1, 0, 0], [0, 1, 0]]);
    s.doc["accessors"][pos]["min"] = json!([0, 0, 0]);
    s.doc["accessors"][pos]["max"] = json!([1, 1, 0]);
    let delta = s.vectors(&[[0, 0, 0], [0, 0, 1], [0, 0, 0]]);
    let uv = s.accessor("VEC2", 5126, 3, &[0; 24]);
    let color = s.accessor("VEC4", 5121, 3, &[255; 12]);
    let joints = s.accessor("VEC4", 5121, 3, &[0; 12]);
    let weights = s.accessor("VEC4", 5121, 3, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0]);
    for id in [color, weights] {
        s.doc["accessors"][id]["normalized"] = json!(true);
    }
    let indices = s.accessor("SCALAR", 5121, 3, &[0, 1, 2]);
    let attrs = json!({"POSITION":pos,"COLOR_0":color,"TEXCOORD_0":uv,"TEXCOORD_1":uv,"JOINTS_0":joints,"WEIGHTS_0":weights});
    s.doc["meshes"][0]["primitives"] = json!([
        {"attributes":attrs,"indices":indices,"material":0,"targets":[{"POSITION":delta}]},
        {"attributes":attrs,"material":1,"targets":[{"POSITION":delta}]}
    ]);
    s.doc["nodes"] = json!([{"children":[3]},{"mesh":0,"skin":0},{"mesh":0,"skin":0},{}]);
    s.doc["scenes"][0]["nodes"] = json!([0, 1, 2]);
    s.doc["skins"] = json!([{"joints":[3]}]);
    png(&s, "mixed.png", 2, 3, png::BitDepth::Sixteen);
    png(&s, "emission.png", 1, 2, png::BitDepth::Eight);
    png(&s, "unused.png", 4, 4, png::BitDepth::Eight);
    s.doc["images"] = json!([{"uri":"mixed.png"},{"uri":"emission.png"},{"uri":"unused.png"}]);
    s.doc["textures"] = json!([{"source":0},{"source":0},{"source":1},{"source":2}]);
    s.doc["materials"] = json!([
        {"pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":1}},"occlusionTexture":{"index":0}},
        {"emissiveTexture":{"index":2},"pbrMetallicRoughness":{"baseColorTexture":{"index":1}}}
    ]);
    s.save();
    // Each primitive expands to 3*(68 vertex + 8 UV1 + 4 alpha + 32 skin +
    // 12 morph) + 12 indices + 12 subset. Mixed PNG decodes twice, as
    // linear and sRGB, while repeated linear references share one decode.
    let caps = json!({"max_nodes":4,"max_vertices":6,"max_triangles":2,
        "max_geometry_bytes":792,"max_texture_bytes":200,"max_instances":4,"max_drawn_triangles":8});
    let mut meta = json!({"instances":[{},{"translation":[2,0,0]}],"budgets":caps});
    let report = s.strataweave(&meta, true);
    let compatibility = &report["compatibility"];
    let budget = &compatibility["strataweave_budget"];
    assert_eq!(budget["metrics"], caps);
    assert_eq!(budget["textures"], 3);
    assert_eq!(budget["morph_targets"], 2);
    assert_eq!(
        budget["scenes"],
        json!([{"scene":0,"instances":4,"drawn_triangles":8}])
    );
    assert_eq!(
        compatibility["runtime_budget"]["metrics"]["unique_vertices"],
        3
    );
    assert_eq!(compatibility["runtime_budget"]["metrics"]["triangles"], 4);
    for limit in meta["budgets"].as_object_mut().unwrap().values_mut() {
        *limit = json!(limit.as_u64().unwrap() - 1);
    }
    let err = s.strataweave(&meta, false);
    assert_eq!(err["code"], "runtime_budget_exceeded");
    let violations = err["details"]["cause"]["violations"].as_array().unwrap();
    for (name, actual) in caps.as_object().unwrap() {
        assert!(
            violations
                .contains(&json!({"metric":name,"actual":actual,"limit":meta["budgets"][name]}))
        );
    }
}

#[test]
fn strataweave_rejects_noncontract_limits_and_applies_implicit_root() {
    let mut s = Scene::new("formal-limits");
    s.vectors(&[[0, 0, 0], [1, 0, 0], [0, 1, 0]]);
    s.doc["accessors"][0]["min"] = json!([0, 0, 0]);
    s.doc["accessors"][0]["max"] = json!([1, 1, 0]);
    s.save();
    let report = s.strataweave(&json!({}), true);
    let budget = &report["compatibility"]["strataweave_budget"];
    assert_eq!(budget["roots"], 1);
    assert_eq!(budget["metrics"]["max_drawn_triangles"], 1);
    for limits in [
        json!({"gpu_bytes":0}),
        json!({"max_vertices":-1}),
        json!({"max_nodes":4294967296u64}),
        json!({"max_instances":false}),
    ] {
        let err = s.strataweave(&json!({"budgets":limits}), false);
        assert_eq!(err["code"], "invalid_exchange", "{err}");
    }
}

#[test]
fn selected_images_deduplicate_sampler_views_and_account_for_compressed_mips() {
    let mut s = Scene::new("textures");
    png(&s, "input.png", 8, 4, png::BitDepth::Eight);
    png(&s, "fallback.png", 16, 16, png::BitDepth::Eight);
    png(&s, "data.png", 3, 2, png::BitDepth::Sixteen);
    fs::write(s.dir.join("jobs.json"), r#"{"jobs":[{"input":"input.png","output":"image.ktx2","compression":"uastc_zstd","operations":[{"op":"mipmaps"}]}]}"#).unwrap();
    s.run(&["exchange", "jobs.json"], true);
    s.vectors(&[[0, 0, 0], [1, 0, 0], [0, 1, 0]]);
    let uv = s.accessor("VEC2", 5126, 3, &[0; 24]);
    s.doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(uv);
    s.doc["meshes"][0]["primitives"][0]["material"] = json!(0);
    s.doc["materials"] = json!([{"pbrMetallicRoughness":{"baseColorTexture":{"index":0},"metallicRoughnessTexture":{"index":1}},"occlusionTexture":{"index":2}}]);
    s.doc["extensionsUsed"] = json!(["KHR_texture_basisu"]);
    s.doc["images"] = json!([{"uri":"fallback.png"},{"uri":"image.ktx2"},{"uri":"data.png"}]);
    s.doc["samplers"] = json!([{"minFilter":9729},{"minFilter":9987}]);
    s.doc["textures"] = json!([
        {"source":0,"extensions":{"KHR_texture_basisu":{"source":1}}},
        {"source":2,"sampler":0},{"source":2,"sampler":1}
    ]);
    s.save();
    let report = s.run(&["inspect-runtime-budget", "scene.gltf"], true);
    let m = &report["metrics"];
    assert_eq!(m["textures"], 3);
    assert_eq!(m["max_texture_width"], 8);
    assert_eq!(m["max_texture_height"], 4);
    assert_eq!(m["max_texture_dimension"], 8);
    let images = report["texture_dimensions"].as_array().unwrap();
    assert_eq!(images.len(), 2);
    assert_eq!(images[0]["image"], 1);
    assert_eq!(images[0]["levels"], 4);
    assert_eq!(images[0]["gpu_bytes"], 80); // 2+1+1+1 BC7 blocks.
    assert_eq!(images[1]["textures"], json!([1, 2]));
    assert_eq!(images[1]["gpu_bytes"], 56); // 3x2 and 1x1 RGBA16.
    assert_eq!(report["gpu_breakdown"]["texture_bytes"], 136);
    s.doc["textures"][2]["sampler"] = json!(0);
    s.save();
    let no_mips = s.run(&["inspect-runtime-budget", "scene.gltf"], true);
    assert_eq!(no_mips["gpu_breakdown"]["texture_bytes"], 128);
    fs::write(s.dir.join("image.ktx2"), b"\xABKTX 20\xBB\r\n\x1A\n").unwrap();
    let err = s.run(&["inspect-runtime-budget", "scene.gltf"], false);
    assert!(
        err["message"]
            .as_str()
            .unwrap()
            .contains("embedded image 1")
    );
}
