//! Generate geometry through the public converter; author the shared hierarchy
//! in glTF, then exercise the same GLB input as a runtime asset pipeline.
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{fmt::Write, fs, path::PathBuf, process::Command};

struct Work(PathBuf);
impl Drop for Work {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn cube(obj: &mut String, x: i32) {
    for [dx, y, z] in [
        [-1, -1, -1],
        [1, -1, -1],
        [1, 1, -1],
        [-1, 1, -1],
        [-1, -1, 1],
        [1, -1, 1],
        [1, 1, 1],
        [-1, 1, 1],
    ] {
        writeln!(obj, "v {} {y} {z}", x + dx).unwrap();
    }
    for [a, b, c, d] in [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [2, 3, 7, 6],
        [1, 2, 6, 5],
        [3, 0, 4, 7],
    ] {
        writeln!(obj, "f {} {} {}", a - 8, b - 8, c - 8).unwrap();
        writeln!(obj, "f {} {} {}", a - 8, c - 8, d - 8).unwrap();
    }
}

impl Work {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "mandrel-collider-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let w = Self(dir);
        let mut obj = String::from("o cube\n");
        cube(&mut obj, 0);
        obj.push_str("o islands\n");
        cube(&mut obj, -5);
        cube(&mut obj, 5);
        obj.push_str("o plate\nv 0 0 0\nv 2 0 0\nv 2 2 0\nv 0 2 0\nf -4 -3 -2\nf -4 -2 -1\n");
        fs::write(w.0.join("source.obj"), obj).unwrap();
        w.run(&["convert", "source.obj", "-o", "base.gltf"], true);
        let mut doc: Value =
            serde_json::from_slice(&fs::read(w.0.join("base.gltf")).unwrap()).unwrap();
        let translations = doc["meshes"][0]["primitives"][0]["attributes"]["POSITION"]
            .as_u64()
            .unwrap();
        doc["extensionsUsed"] = json!(["EXT_mesh_gpu_instancing"]);
        doc["scenes"] = json!([{"nodes":[0,3,4,5,6]}]);
        doc["nodes"] = json!([
            {"translation":[10,1,3],"scale":[2,1,1],"children":[1,2]},
            {"mesh":0,"translation":[1,0,0],"scale":[-1,1,1]},
            {"mesh":0,"translation":[-2,1,0]},
            {"mesh":0,"scale":[3,4,12]},
            {"mesh":1},
            {"mesh":0,"scale":[2,2,2],"extensions":{"EXT_mesh_gpu_instancing":{"attributes":{"TRANSLATION":translations}}}},
            {"mesh":2}
        ]);
        fs::write(w.0.join("scene.gltf"), serde_json::to_vec(&doc).unwrap()).unwrap();
        w.run(&["convert", "scene.gltf", "-o", "scene.glb"], true);
        w
    }
    fn run(&self, args: &[&str], success: bool) -> Value {
        let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&self.0)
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
        if success {
            serde_json::from_slice(&out.stdout).unwrap()
        } else {
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"].take()
        }
    }
    fn get(&self, path: &str) -> Value {
        serde_json::from_slice(&fs::read(self.0.join(path)).unwrap()).unwrap()
    }
    fn put(&self, path: &str, value: &Value) {
        fs::write(self.0.join(path), serde_json::to_vec(value).unwrap()).unwrap();
    }
    fn prefab(&self) -> Value {
        let mut scene = self.get("scene.gltf");
        scene.as_object_mut().unwrap().remove("extensionsUsed");
        scene["nodes"][5] = json!({"mesh":0,"rotation":[0,0,1,0],"translation":[8,2,0]});
        scene
    }
    fn preset(&self, scene: &Value, collision: Value, success: bool) -> Value {
        self.put("prefab.gltf", scene);
        self.put("runtime.json", &json!({"collision":collision}));
        let result = self.run(
            &[
                "convert",
                "prefab.gltf",
                "-o",
                "asset.glb",
                "--preset",
                "strataweave",
                "--metadata",
                "runtime.json",
                "--overwrite",
            ],
            success,
        );
        if success {
            self.get("asset.swasset.json")["colliders"].take()
        } else {
            result
        }
    }
    fn collision(&self, options: Value, success: bool) -> Value {
        fs::write(
            self.0.join("options.json"),
            serde_json::to_vec(&options).unwrap(),
        )
        .unwrap();
        self.run(
            &[
                "generate-collision",
                "scene.glb",
                "--config",
                "options.json",
            ],
            success,
        )
    }
}

#[test]
fn world_bounds_expand_shared_and_gpu_instances() {
    let w = Work::new("world");
    let input = fs::read(w.0.join("scene.glb")).unwrap();
    w.run(
        &["generate-collision", "scene.glb", "-o", "collision.json"],
        true,
    );
    let report: Value =
        serde_json::from_slice(&fs::read(w.0.join("collision.json")).unwrap()).unwrap();
    let c = report["colliders"].as_array().unwrap();
    assert_eq!(c.len(), 13);
    assert_eq!(c[0]["node"], 1);
    assert_eq!(c[0]["min_m"], json!([10, 0, 2]));
    assert_eq!(c[0]["max_m"], json!([14, 2, 4]));
    assert_eq!(c[1]["min_m"], json!([4, 1, 2]));
    assert_eq!(c[1]["max_m"], json!([8, 3, 4]));
    assert_eq!(c[0]["mesh"], c[1]["mesh"]);
    for (id, row) in c[4..12].iter().enumerate() {
        assert_eq!(row["node"], 5);
        assert_eq!(row["instance"], id);
        for k in 0..3 {
            let min = row["min_m"][k].as_i64().unwrap();
            let max = row["max_m"][k].as_i64().unwrap();
            assert_eq!(max - min, 4);
            assert_eq!((max + min).abs(), 4);
        }
    }
    assert_ne!(c[12]["min_m"][2], c[12]["max_m"][2]);
    let err = w.collision(json!({"max_colliders":12}), false);
    assert_eq!(err["details"]["required_colliders"], 13);
    assert_eq!(fs::read(w.0.join("scene.glb")).unwrap(), input);
}

#[test]
fn analytic_fits_enforce_error_and_compound_part_limits() {
    let w = Work::new("fit");
    let sphere = w.collision(json!({"kind":"sphere","nodes":[3],"usage":"trigger"}), true);
    let s = &sphere["colliders"][0];
    assert_eq!(s["center_m"], json!([0, 0, 0]));
    assert_eq!(s["radius_m"], 13);
    assert_eq!(s["usage"], "trigger");
    let capsule = w.collision(json!({"kind":"capsule","nodes":[3]}), true);
    let c = &capsule["colliders"][0];
    assert_eq!(c["start_m"], json!([0, 0, -12]));
    assert_eq!(c["end_m"], json!([0, 0, 12]));
    assert_eq!(c["radius_m"], 5);
    let separate = w.collision(
        json!({"kind":"compound","nodes":[4],"max_parts":2,"max_error_m":0}),
        true,
    );
    let children = &separate["colliders"][0]["parts"];
    assert_eq!(children[0]["max_m"], json!([-4, 1, 1]));
    assert_eq!(children[1]["min_m"], json!([4, -1, -1]));
    let err = w.collision(
        json!({"kind":"compound","nodes":[4],"max_parts":1,"max_error_m":1}),
        false,
    );
    assert_eq!(err["details"]["node"], 4);
    assert_eq!(err["details"]["error_m"], 4);
    let err = w.collision(json!({"kind":"sphere","nodes":[3],"max_error_m":0}), false);
    assert_eq!(err["details"]["error_m"], s["error_m"]);
}

fn volume6(c: &Value) -> i64 {
    let p = |i: &Value| -> [i64; 3] {
        let row = &c["vertices_m"][i.as_u64().unwrap() as usize];
        std::array::from_fn(|k| row[k].as_i64().unwrap())
    };
    c["triangles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|face| {
            let [a, b, c] = [0, 1, 2].map(|i| p(&face[i]));
            a[0] * (b[1] * c[2] - b[2] * c[1])
                + a[1] * (b[2] * c[0] - b[0] * c[2])
                + a[2] * (b[0] * c[1] - b[1] * c[0])
        })
        .sum()
}

#[test]
fn hull_volume_budget_and_reflected_mesh_winding() {
    let w = Work::new("hull");
    for kind in ["convex_hull", "static_triangle_mesh"] {
        let result = w.collision(json!({"kind":kind,"nodes":[1],"max_error_m":0}), true);
        let shape = &result["colliders"][0];
        assert_eq!(shape["triangle_count"], 12);
        assert_eq!(volume6(shape), 6 * 16);
    }
    let reduced = w.collision(
        json!({"kind":"convex_hull","nodes":[1],"max_triangles":4,"usage":"dynamic"}),
        true,
    );
    let shape = &reduced["colliders"][0];
    assert_eq!(shape["vertex_count"], 4);
    assert_eq!(shape["triangle_count"], 4);
    assert!(volume6(shape) > 0 && volume6(shape) < 6 * 16);
    assert_ne!(shape["error_m"], 0);
    assert_eq!(
        w.collision(json!({"kind":"convex_hull","nodes":[6]}), false)["code"],
        "invalid_exchange"
    );
}

#[test]
fn static_mesh_contractions_and_usage_restrictions() {
    let w = Work::new("mesh");
    let result = w.collision(
        json!({"kind":"static_triangle_mesh","nodes":[6],"max_vertices":3,"max_triangles":1}),
        true,
    );
    let c = &result["colliders"][0];
    assert_eq!(c["source_triangles"], 2);
    assert_eq!(c["vertex_count"], 3);
    assert_eq!(c["triangle_count"], 1);
    assert_ne!(c["error_m"], 0);
    let err = w.collision(
        json!({"kind":"static_triangle_mesh","nodes":[1],"max_triangles":1}),
        false,
    );
    assert!(err["details"]["triangles"].as_u64().unwrap() > 1);
    assert_eq!(
        w.collision(
            json!({"kind":"static_triangle_mesh","usage":"dynamic"}),
            false
        )["code"],
        "unsupported_exchange"
    );
    for options in [
        json!({"nodes":[0]}),
        json!({"nodes":[2,2]}),
        json!({"max_parts":0}),
        json!({"max_error_m":-1}),
        json!({"max_error_mm":1}),
    ] {
        assert_eq!(w.collision(options, false)["code"], "invalid_exchange");
    }
}

#[test]
fn sidecar_inverts_hierarchy_and_flattens_compound_boxes() {
    let w = Work::new("attachments");
    let mut scene = w.prefab();
    scene["nodes"][6]["translation"] = json!([7, 8, 9]);
    scene["nodes"][6]["rotation"] = json!([0, 0, 1, 0]);
    let options = json!({"kind":"box","nodes":[1,2,6],"min_thickness_m":2});
    let boxes = w.preset(&scene, options.clone(), true);
    let report = w.get("asset.mandrel.report.json");
    let collision = &report["collision"];
    assert_eq!(collision["options"], options);
    let world = &collision["world_colliders"];
    assert_eq!(world[0]["min_m"], json!([10, 0, 2]));
    assert_eq!(world[1]["min_m"], json!([4, 1, 2]));
    for i in 0..2 {
        assert_eq!(boxes[i]["node"], i + 1);
        assert_eq!(boxes[i]["translation"], json!([0, 0, 0]));
        assert_eq!(boxes[i]["half_extents"], json!([1, 1, 1]));
        assert_eq!(boxes[i]["type"], "box");
    }
    // The plate's local centre is not the node origin. The inverse half
    // turn restores both its positive offset and its box orientation.
    assert_eq!(world[2]["min_m"], json!([5, 6, 8]));
    assert_eq!(boxes[2]["translation"], json!([1, 1, 0]));
    assert_eq!(boxes[2]["rotation"], json!([0, 0, 1, 0]));
    let compound = w.preset(
        &scene,
        json!({"kind":"compound","nodes":[4],"max_parts":2}),
        true,
    );
    assert_eq!(compound.as_array().unwrap().len(), 2);
    assert_ne!(compound[0]["name"], compound[1]["name"]);
    assert_eq!(compound[0]["translation"], json!([-5, 0, 0]));
    assert_eq!(compound[1]["translation"], json!([5, 0, 0]));
    let failure = w.preset(
        &scene,
        json!({"kind":"compound","nodes":[4],"max_colliders":1}),
        false,
    );
    assert_eq!(failure["details"]["cause"]["required_colliders"], 2);
}

#[test]
fn sidecar_undoes_stretch_and_uses_capsule_cylinder_height() {
    let w = Work::new("rounded");
    let mut scene = w.prefab();
    let sphere = w.preset(&scene, json!({"kind":"sphere","nodes":[3]}), true);
    assert_eq!(sphere[0]["type"], "sphere");
    assert_eq!(sphere[0]["radius"], 13);
    assert_eq!(sphere[0]["scale"][1], decimal(25, 2));
    let capsule = w.preset(&scene, json!({"kind":"capsule","nodes":[3]}), true);
    let c = &capsule[0];
    assert_eq!(c["type"], "capsule");
    assert_eq!(c["height"], 24);
    assert_eq!(c["radius"], 5);
    // A half turn about Y+Z maps the protocol's Y to the fit's Z.
    assert_eq!(c["rotation"][0], 0);
    assert_eq!(c["rotation"][3], 0);
    assert_eq!(c["rotation"][1], c["rotation"][2]);
    assert_eq!(c["scale"][2], decimal(25, 2));
    scene["nodes"][3]["rotation"] = json!([0, 0, decimal(6, 1), decimal(8, 1)]);
    // Rolling the stretched node around Z still admits an exact capsule
    // (radial orientation is immaterial), but not the world-axis box.
    let rolled = w.preset(&scene, json!({"kind":"capsule","nodes":[3]}), true);
    assert_eq!(rolled[0]["height"], 24);
    assert_eq!(rolled[0]["scale"][1], c["scale"][1]);
    assert_eq!(rolled[0]["scale"][2], decimal(25, 2));
    let failure = w.preset(&scene, json!({"kind":"box","nodes":[3]}), false);
    assert_eq!(failure["code"], "unsupported_exchange");
    assert!(failure["message"].as_str().unwrap().contains("shear"));
}

#[test]
fn sidecar_mesh_descriptors_cannot_substitute_reduced_geometry() {
    let w = Work::new("references");
    let scene = w.prefab();
    for kind in ["convex_hull", "triangle_mesh"] {
        let items = w.preset(&scene, json!({"kind":kind,"nodes":[1,2]}), true);
        for (i, c) in items.as_array().unwrap().iter().enumerate() {
            assert_eq!(c["node"], i + 1);
            assert_eq!(c["type"], kind);
            assert_eq!(c["mesh"], 0);
            assert!(c.get("vertices_m").is_none());
        }
        let report = w.get("asset.mandrel.report.json");
        let measured = &report["collision"]["world_colliders"][0];
        assert_eq!(measured["simplified"], false);
        assert_eq!(volume6(measured), 6 * 16);
        let err = w.preset(
            &scene,
            json!({"kind":kind,"nodes":[1],"max_triangles":4}),
            false,
        );
        assert_eq!(err["code"], "unsupported_exchange");
        assert_eq!(err["details"]["cause"]["triangles"], 12);
    }
}

#[test]
fn export_binds_rigid_skin_to_the_animated_joint_not_the_mesh_node() {
    let w = Work::new("animated");
    let chain = ["base", "post", "arm", "wrist", "grip"];
    let joints: Vec<_> = chain
        .iter()
        .enumerate()
        .map(|(i, name)| {
            json!({
                "id":name,"parent":i.checked_sub(1).map(|p|chain[p]),"position":[i,0,0],"radius":1,
                "rotation":if i==4 {[0,0,60]} else {[0,0,0]}
            })
        })
        .collect();
    w.put("tool.json",&json!({
        "materials":[{"id":"metal","color":[150,90,50]}],
        "parts":[{"part_id":"handle","material":"metal","mount":"grip","translate":[5,0,0],
            "shape":{"type":"box","size":[2,2,2]}}],
        "skeleton":joints,
        "rigging":{"cycle":{"seconds":2,"frames":8,"tracks":{"grip":{"frequency":1,"phase_offset":0}}}}
    }));
    w.put("runtime.json", &json!({"collision":{"kind":"box"}}));
    w.run(
        &[
            "export",
            "tool.json",
            "-o",
            "asset.glb",
            "--preset",
            "strataweave",
            "--metadata",
            "runtime.json",
        ],
        true,
    );
    let sidecar = w.get("asset.swasset.json");
    let item = &sidecar["colliders"][0];
    w.run(&["convert", "asset.glb", "-o", "inspect.gltf"], true);
    let gltf = w.get("inspect.gltf");
    let grip = &gltf["skins"][0]["joints"][4];
    assert_eq!(
        gltf["animations"][0]["channels"][0]["target"]["node"],
        *grip
    );
    assert_eq!(item["node"], *grip);
    assert_eq!(item["translation"], json!([1, 0, 0]));
    let report = w.get("asset.mandrel.report.json");
    assert_eq!(
        report["collision"]["world_colliders"][0]["min_m"],
        json!([4, -1, -1])
    );
    assert_eq!(
        report["collision"]["bindings"][0]["default_pose_only"],
        false
    );
    w.put(
        "runtime.json",
        &json!({"collision":{"kind":"triangle_mesh"}}),
    );
    let failure = w.run(
        &[
            "export",
            "tool.json",
            "-o",
            "mesh.glb",
            "--preset",
            "strataweave",
            "--metadata",
            "runtime.json",
        ],
        false,
    );
    assert_eq!(failure["code"], "unsupported_exchange");
    assert!(failure["message"].as_str().unwrap().contains("skin"));
}
