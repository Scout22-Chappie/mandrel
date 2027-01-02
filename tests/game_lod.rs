//! Generate a skinned, animated grid with two mesh instances. Decode the
//! delivered GLB directly to check row correspondence, not just its report.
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
        let dir = std::env::temp_dir().join(format!("mandrel-lod-{}-{name}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn run(&self, opts: Option<&Value>, success: bool) -> Value {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_mandrel"));
        cmd.current_dir(&self.0)
            .args(["generate-lod", "input.glb", "-o", "first.glb"]);
        if let Some(v) = opts {
            fs::write(self.0.join("opts.json"), serde_json::to_vec(v).unwrap()).unwrap();
            cmd.args(["--config", "opts.json"]);
        }
        let out = cmd.output().unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(if success { &out.stdout } else { &out.stderr }).unwrap()
    }
    fn read(&self, path: &str) -> (Value, Vec<u8>) {
        let file = fs::read(self.0.join(path)).unwrap();
        assert_eq!(&file[..4], b"glTF");
        let end = 20 + u32::from_le_bytes(file[12..16].try_into().unwrap()) as usize;
        (
            serde_json::from_slice(&file[20..end]).unwrap(),
            file[end + 8..].to_vec(),
        )
    }
    fn grid(&self, n: usize, fold: bool, split: bool) {
        let mut doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1,2]}],
            "nodes":[{"mesh":0,"skin":0},{"mesh":0,"skin":0},{"name":"joint"}],"skins":[{"joints":[2]}],
            "materials":[{"name":"one"},{"name":"two"}],"accessors":[],"bufferViews":[]});
        let mut bin = vec![];
        let mut add = |mut a: Value, data: Vec<u8>| {
            bin.resize(bin.len().next_multiple_of(4), 0);
            let i = doc["accessors"].as_array().unwrap().len();
            a["bufferView"] = json!(i);
            doc["accessors"].as_array_mut().unwrap().push(a);
            doc["bufferViews"]
                .as_array_mut()
                .unwrap()
                .push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":data.len()}));
            bin.extend(data);
            i
        };
        let count = n * n;
        let mut points = vec![];
        let mut uv = vec![];
        for y in 0..n {
            for x in 0..n {
                let (p, z) = if fold {
                    (x.min(n / 2), x.saturating_sub(n / 2))
                } else {
                    (x, 0)
                };
                points.extend(words([p, y, z]));
                uv.extend(words([x, y]));
            }
        }
        let position = add(
            json!({"count":count,"type":"VEC3","componentType":5126,"min":[0,0,0],"max":if fold {[n/2,n-1,n/2]}else{[n-1,n-1,0]}}),
            points,
        );
        let tex = add(
            json!({"count":count,"type":"VEC2","componentType":5126}),
            uv,
        );
        let joints = add(
            json!({"count":count,"type":"VEC4","componentType":5121}),
            vec![0; count * 4],
        );
        let weights = add(
            json!({"count":count,"type":"VEC4","componentType":5121,"normalized":true}),
            [255, 0, 0, 0].repeat(count),
        );
        let colors = add(
            json!({"count":count,"type":"VEC4","componentType":5121,"normalized":true}),
            (0..count).flat_map(|i| [i as u8, 77, 22, 255]).collect(),
        );
        // An alternating Z displacement on the vertical panel would flatten
        // its unit edges at the final animation sample, before any reduction.
        let amplitude = if fold { 1 } else { 2 };
        let morph = add(
            json!({"count":count,"type":"VEC3","componentType":5126,"min":[0,0,1],"max":[0,0,amplitude]}),
            (0..count)
                .flat_map(|i| words([0, 0, i % amplitude + 1]))
                .collect(),
        );
        let time = add(
            json!({"count":2,"type":"SCALAR","componentType":5126,"min":[0],"max":[1]}),
            words([0, 1]),
        );
        let output = add(
            json!({"count":2,"type":"SCALAR","componentType":5126}),
            words([0, 1]),
        );
        let mut primitives = vec![];
        for material in 0..if split { 2 } else { 1 } {
            let mut ids = vec![];
            for y in 0..n - 1 {
                for x in 0..n - 1 {
                    if split && usize::from(x >= n / 2) != material {
                        continue;
                    }
                    let a = y * n + x;
                    ids.extend([a, a + 1, a + n + 1, a, a + n + 1, a + n].map(|id| id as u8));
                }
            }
            let indices = add(
                json!({"count":ids.len(),"type":"SCALAR","componentType":5121}),
                ids,
            );
            primitives.push(json!({"indices":indices,"material":material,"attributes":{"POSITION":position,"TEXCOORD_0":tex,"JOINTS_0":joints,"WEIGHTS_0":weights,"COLOR_0":colors,"_SOURCE":colors},"targets":[{"POSITION":morph}]}));
        }
        doc["meshes"] = json!([{"primitives":primitives,"weights":[0]}]);
        doc["animations"] = json!([{"samplers":[{"input":time,"output":output}],"channels":[{"sampler":0,"target":{"node":0,"path":"weights"}}]}]);
        self.save(doc, bin);
    }
    fn save(&self, mut doc: Value, mut bin: Vec<u8>) {
        doc["buffers"] = json!([{"byteLength":bin.len()}]);
        let mut header = serde_json::to_vec(&doc).unwrap();
        header.resize(header.len().next_multiple_of(4), b' ');
        bin.resize(bin.len().next_multiple_of(4), 0);
        let mut file = b"glTF".to_vec();
        for v in [
            2,
            (28 + header.len() + bin.len()) as u32,
            header.len() as u32,
            0x4e4f534a,
        ] {
            file.extend(v.to_le_bytes());
        }
        file.extend(header);
        file.extend((bin.len() as u32).to_le_bytes());
        file.extend(b"BIN\0");
        file.extend(bin);
        fs::write(self.0.join("input.glb"), file).unwrap();
    }
    fn mesh(&self, points: &[[usize; 3]], uv: &[[usize; 2]], indices: &[u8]) {
        let mut bin: Vec<_> = points.iter().flat_map(|&p| words(p)).collect();
        let tex = bin.len();
        bin.extend(uv.iter().flat_map(|&p| words(p)));
        let index = bin.len();
        bin.extend_from_slice(indices);
        let hi: [usize; 3] = std::array::from_fn(|k| points.iter().map(|p| p[k]).max().unwrap());
        let doc = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,1]}],
            "nodes":[{"mesh":0},{"mesh":0,"scale":[1,2,1]}],
            "meshes":[{"primitives":[{"indices":2,"attributes":{"POSITION":0,"TEXCOORD_0":1}}]}],
            "accessors":[{"bufferView":0,"type":"VEC3","componentType":5126,"count":points.len(),"min":[0,0,0],"max":hi},
                         {"bufferView":1,"type":"VEC2","componentType":5126,"count":uv.len()},
                         {"bufferView":2,"type":"SCALAR","componentType":5121,"count":indices.len()}],
            "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":tex},
                           {"buffer":0,"byteOffset":tex,"byteLength":index-tex},
                           {"buffer":0,"byteOffset":index,"byteLength":indices.len()}]});
        self.save(doc, bin);
    }
}

// Exact binary32 words for the grid's small nonnegative integer coordinates.
fn words<const N: usize>(values: [usize; N]) -> Vec<u8> {
    values
        .into_iter()
        .flat_map(|v| {
            [
                0u32, 0x3f800000, 0x40000000, 0x40400000, 0x40800000, 0x40a00000, 0x40c00000,
                0x40e00000, 0x41000000,
            ][v]
                .to_le_bytes()
        })
        .collect()
}
fn data<'a>(doc: &Value, bin: &'a [u8], id: &Value) -> &'a [u8] {
    let accessor = &doc["accessors"][id.as_u64().unwrap() as usize];
    let view = &doc["bufferViews"][accessor["bufferView"].as_u64().unwrap() as usize];
    let start = view["byteOffset"].as_u64().unwrap() as usize;
    &bin[start..start + view["byteLength"].as_u64().unwrap() as usize]
}

#[test]
fn progressive_levels_preserve_shared_animation_skin_uv_and_morph_rows() {
    let w = Work::new("animated");
    w.grid(5, false, false);
    let opts: Value =
        serde_json::from_str(r#"{"levels":[{"target_triangles":28},{"ratio":0.75}]}"#).unwrap();
    let result = w.run(Some(&opts), true);
    let (src, raw) = w.read("input.glb");
    assert_eq!(result["source_triangles"], 32);
    for (level, (path, target)) in [("first.glb", 28), ("first.lod2.glb", 24)]
        .into_iter()
        .enumerate()
    {
        let report = &result["lods"][level];
        assert_eq!(report["target_reached"], true);
        assert_eq!(report["triangles"], target);
        assert_eq!(report["target_triangles"], target);
        assert_ne!(report["geometric_error_m"], 0);
        assert_eq!(report["precision"]["rounded"], 0);
        let (doc, bin) = w.read(path);
        for key in ["nodes", "skins", "animations", "materials"] {
            assert_eq!(doc[key], src[key]);
        }
        let p = &doc["meshes"][0]["primitives"][0];
        let attrs = &p["attributes"];
        let stream = |key: &str| data(&doc, &bin, &attrs[key]);
        let ids = stream("_SOURCE")
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c[0] as usize)
            .collect::<Vec<_>>();
        assert_eq!(ids.len(), 25 - (32 - target) / 2);
        assert_eq!(stream("_SOURCE"), stream("COLOR_0"));
        assert_eq!(stream("JOINTS_0"), vec![0; 4 * ids.len()]);
        assert_eq!(stream("WEIGHTS_0"), [255, 0, 0, 0].repeat(ids.len()));
        let morph = data(&doc, &bin, &p["targets"][0]["POSITION"]);
        for (i, &id) in ids.iter().enumerate() {
            assert_eq!(
                &stream("POSITION")[12 * i..12 * i + 12],
                words([id % 5, id / 5, 0])
            );
            assert_eq!(
                &stream("TEXCOORD_0")[8 * i..8 * i + 8],
                words([id % 5, id / 5])
            );
            assert_eq!(&morph[12 * i..12 * i + 12], words([0, 0, id % 2 + 1]));
        }
        for id in 0usize..25 {
            if id.is_multiple_of(5) || id % 5 == 4 || !(5..20).contains(&id) {
                assert!(ids.contains(&id));
            }
        }
        let indices = data(&doc, &bin, &p["indices"]);
        assert_eq!(indices.len(), 3 * target);
        for t in indices.as_chunks::<3>().0 {
            let point = |v: u8| {
                let i = ids[v as usize] as i32;
                (i % 5, i / 5)
            };
            let (a, b, c) = (point(t[0]), point(t[1]), point(t[2]));
            assert!((b.0 - a.0) * (c.1 - a.1) > (b.1 - a.1) * (c.0 - a.0));
        }
        let animation = &doc["animations"][0]["samplers"][0];
        assert_eq!(
            data(&doc, &bin, &animation["output"]),
            data(&src, &raw, &animation["output"])
        );
        assert_eq!(
            report["geometry_bytes"],
            ids.len() * (12 + 8 + 4 + 4 + 4 + 12) + 3 * target
        );
    }
}

#[test]
fn unreachable_error_crease_and_material_boundaries_are_explicit() {
    let w = Work::new("protected");
    w.grid(3, false, false);
    let result = w.run(Some(&json!({"target_triangles":6,"max_error_m":0})), true);
    assert_eq!(result["lods"][0]["triangles"], 8);
    assert_eq!(result["lods"][0]["geometric_error_m"], 0);
    assert_eq!(result["lods"][0]["target_reached"], false);
    assert!(
        result["lods"][0]["stop_reason"]
            .as_str()
            .unwrap()
            .contains("max_error_m")
    );
    // Every unit-length axis neighbour has a different morph, so the
    // animated endpoint is sqrt(2) metres away even though rest passes.
    let opts = json!({"target_triangles":6,"max_error_m":1});
    let result = w.run(Some(&opts), true);
    let level = &result["lods"][0];
    assert_eq!(level["triangles"], 8);
    assert!(level["rejections"]["pose_max_error_m"].as_u64().unwrap() > 0);
    assert_eq!(level["pose_samples"].as_array().unwrap().len(), 4);
    let (mut doc, mut bin) = w.read("input.glb");
    let id = doc["meshes"][0]["primitives"][0]["targets"][0]["POSITION"]
        .as_u64()
        .unwrap() as usize;
    let base = doc["bufferViews"][id]["byteOffset"].as_u64().unwrap() as usize;
    // A spatially uniform morph allows the exact inclusive metre limit.
    doc["accessors"][id]["max"] = json!([0, 0, 1]);
    bin[base..base + 9 * 12].copy_from_slice(&words([0, 0, 1]).repeat(9));
    w.save(doc, bin);
    let result = w.run(Some(&opts), true);
    assert_eq!(result["lods"][0]["triangles"], 6);
    assert_eq!(result["lods"][0]["geometric_error_m"], 1);
    let level = &result["lods"][0];
    assert_eq!(level["pose_error_m"], 1);
    assert_eq!(level["silhouette_deviation_m"], 0);
    assert_eq!(level["attribute_changes"]["changed_rows"], 1);
    assert_eq!(level["attribute_changes"]["max_uv_delta"], 1);
    assert_eq!(level["attribute_changes"]["max_morph_delta_m"], 0);
    assert!(
        level["mean_geometric_error_m"]
            .to_string()
            .starts_with("0.111111")
    );
    for (fold, split) in [(true, false), (false, true)] {
        w.grid(3, fold, split);
        let result = w.run(None, true);
        assert_eq!(result["lods"][0]["triangles"], 8);
        assert_eq!(result["lods"][0]["target_reached"], false);
        if split {
            let (doc, _) = w.read("first.glb");
            for i in 0..2 {
                assert_eq!(doc["meshes"][0]["primitives"][i]["material"], i);
            }
        }
    }
}

#[test]
fn mirrored_uv_chart_edge_locks_an_otherwise_removable_interior_vertex() {
    let w = Work::new("uv");
    w.grid(3, false, false);
    let (doc, bin) = w.read("input.glb");
    let uv = &doc["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"];
    let view = &doc["bufferViews"][doc["accessors"][uv.as_u64().unwrap() as usize]["bufferView"]
        .as_u64()
        .unwrap() as usize];
    let path = w.0.join("input.glb");
    let mut file = fs::read(&path).unwrap();
    let offset = file.len() - bin.len() + view["byteOffset"].as_u64().unwrap() as usize;
    for i in [2, 5, 8] {
        let start = offset + i * 8;
        file[start..start + 4].fill(0);
    }
    fs::write(path, file).unwrap();
    let result = w.run(None, true);
    assert_eq!(result["lods"][0]["triangles"], 8);
    assert_eq!(result["lods"][0]["target_reached"], false);
    let (out, bytes) = w.read("first.glb");
    assert_eq!(
        data(&out, &bytes, uv),
        words([0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 0, 1, 0, 2, 1, 2, 0, 2])
    );
}

#[test]
fn joint_order_is_not_weight_error_and_morph_support_is_not_disposable() {
    let w = Work::new("skin");
    w.grid(3, false, false);
    let (mut doc, mut bin) = w.read("input.glb");
    doc["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name":"second"}));
    doc["scenes"][0]["nodes"] = json!([0, 1, 2, 3]);
    doc["skins"][0]["joints"] = json!([2, 3]);
    let primitive = &doc["meshes"][0]["primitives"][0];
    let offset = |id: &Value| {
        doc["bufferViews"][doc["accessors"][id.as_u64().unwrap() as usize]["bufferView"]
            .as_u64()
            .unwrap() as usize]["byteOffset"]
            .as_u64()
            .unwrap() as usize
    };
    let weights = offset(&primitive["attributes"]["WEIGHTS_0"]);
    let joints = offset(&primitive["attributes"]["JOINTS_0"]);
    let morph = primitive["targets"][0]["POSITION"].as_u64().unwrap() as usize;
    let delta = offset(&primitive["targets"][0]["POSITION"]);
    bin[weights..weights + 36].copy_from_slice(&[192, 63, 0, 0].repeat(9));
    bin[joints..joints + 36].copy_from_slice(&[0, 1, 0, 0].repeat(9));
    bin[weights + 16..weights + 20].copy_from_slice(&[63, 192, 0, 0]);
    w.save(doc.clone(), bin.clone());
    let blocked = w.run(None, true);
    assert_eq!(blocked["lods"][0]["triangles"], 8);
    assert!(
        blocked["lods"][0]["rejections"]["weight_change"]
            .as_u64()
            .unwrap()
            > 0
    );
    bin[joints + 16..joints + 20].copy_from_slice(&[1, 0, 0, 0]);
    w.save(doc.clone(), bin.clone());
    let level = &w.run(None, true)["lods"][0];
    assert_eq!(level["triangles"], 6);
    assert_eq!(level["attribute_changes"]["max_weight_delta"], 0);
    // With only the centre active, no direction may erase the shape key.
    doc["accessors"][morph]["min"] = json!([0, 0, 0]);
    doc["accessors"][morph]["max"] = json!([0, 0, 1]);
    bin[delta..delta + 108].fill(0);
    bin[delta + 48..delta + 60].copy_from_slice(&words([0, 0, 1]));
    w.save(doc, bin);
    let blocked = w.run(None, true);
    assert_eq!(blocked["lods"][0]["triangles"], 8);
    assert!(
        blocked["lods"][0]["rejections"]["morph_support"]
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn a_repeated_oriented_edge_blocks_the_nonmanifold_fan() {
    let w = Work::new("nonmanifold");
    let points: Vec<_> = (0..9).map(|i| [i % 3, i / 3, 0]).collect();
    let uv: Vec<_> = points.iter().map(|p| [p[0], p[1]]).collect();
    let mut indices = vec![];
    for a in [0u8, 1, 3, 4] {
        indices.extend([a, a + 1, a + 4, a, a + 4, a + 3]);
    }
    indices.extend([0, 1, 4]);
    w.mesh(&points, &uv, &indices);
    let result = w.run(None, true);
    let level = &result["lods"][0];
    assert_eq!(level["triangles"], 9);
    assert!(level["rejections"]["non_manifold"].as_u64().unwrap() > 0);
    let (doc, bin) = w.read("first.glb");
    assert_eq!(data(&doc, &bin, &json!(2)), indices);
}

#[test]
fn seam_pairs_move_together_under_the_worst_instance_scale() {
    let w = Work::new("seam");
    let mut points = vec![];
    let mut uv = vec![];
    let mut indices = vec![];
    // Touching strips have separate rows and distinct UVs at x = 1.
    for strip in 0..2 {
        for y in 0..6 {
            let a = points.len() as u8;
            for x in 0..2 {
                points.push([strip + x, y, 0]);
                uv.push([x, y]);
            }
            if y != 5 {
                indices.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
            }
        }
    }
    // A disconnected one-triangle detail must survive intact.
    indices.extend([24, 25, 26]);
    points.extend([[6, 0, 0], [7, 0, 0], [6, 1, 0]]);
    uv.extend([[0, 0], [1, 0], [0, 1]]);
    w.mesh(&points, &uv, &indices);
    let blocked = w.run(Some(&json!({"target_triangles":19,"max_error_m":1})), true);
    assert_eq!(blocked["lods"][0]["triangles"], 21);
    assert!(
        blocked["lods"][0]["rejections"]["pose_max_error_m"]
            .as_u64()
            .unwrap()
            > 0
    );
    let result = w.run(Some(&json!({"target_triangles":19,"max_error_m":2})), true);
    let level = &result["lods"][0];
    assert_eq!(level["triangles"], 19);
    assert_eq!(level["geometric_error_m"], 1);
    assert_eq!(level["pose_error_m"], 2);
    assert_eq!(level["silhouette_deviation_m"], 0);
    assert_eq!(level["silhouette_displacement_m"], 1);
    assert_eq!(level["attributes"]["primitives"][0]["components"], 3);
    let (doc, bin) = w.read("first.glb");
    let positions = data(&doc, &bin, &json!(0));
    let tex = data(&doc, &bin, &json!(1));
    let mut left = vec![];
    let mut right = vec![];
    for (p, u) in positions
        .as_chunks::<12>()
        .0
        .iter()
        .zip(tex.as_chunks::<8>().0)
    {
        if p[..4] == words([1]) {
            if u[..4] == words([1]) {
                left.push(&p[4..]);
            } else {
                right.push(&p[4..]);
            }
        }
    }
    assert_eq!(left.len(), 5);
    assert_eq!(left, right);
    assert!(positions.ends_with(&words([6, 0, 0, 7, 0, 0, 6, 1, 0])));
    assert!(data(&doc, &bin, &json!(2)).ends_with(&[22, 23, 24]));
}

#[test]
fn unconstrained_plan_does_not_chase_a_long_planar_spoke() {
    let w = Work::new("spacing");
    let mut points = vec![];
    let mut indices = vec![];
    for i in 0..6 {
        points.push([i, 0, 0]);
    }
    for i in 0..6 {
        points.push([6, i, 0]);
    }
    for i in 0..6 {
        points.push([6 - i, 6, 0]);
    }
    for i in 0..6 {
        points.push([0, 6 - i, 0]);
    }
    points.push([3, 3, 0]);
    for i in 0..24 {
        indices.extend([24, i, (i + 1) % 24]);
    }
    let uv: Vec<_> = points.iter().map(|p| [p[0], p[1]]).collect();
    w.mesh(&points, &uv, &indices);
    let result = w.run(None, true);
    let level = &result["lods"][0];
    assert_eq!(level["triangles"], 24);
    assert_eq!(level["target_reached"], false);
    assert_eq!(level["geometric_error_m"], 0);
    assert!(level["rejections"]["local_spacing"].as_u64().unwrap() > 0);
}

#[test]
fn invalid_plan_never_publishes_a_partial_level() {
    let w = Work::new("invalid");
    w.grid(3, false, false);
    for opts in [
        json!({"ratio":0}),
        json!({"target_triangles":5,"ratio":1}),
        json!({"max_error_m":-1}),
        json!({"levels":[{"target_triangles":6},{"ratio":1}]}),
        json!({"levels":[{"target_triangles":6,"typo":true}]}),
    ] {
        let failure = w.run(Some(&opts), false);
        assert_eq!(failure["error"]["code"], "invalid_exchange");
        assert!(!w.0.join("first.glb").exists());
    }
}
