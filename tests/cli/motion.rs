use super::{compare::Measure, exact::decimal};
fn near(v: &Value, target: i128, scale: i128, tol: i128) -> bool {
    let actual = v.scaled(scale);
    actual > target - tol && actual < target + tol
}
use super::{read_png, rejection, run, work};
use serde_json::{Value, json};
use std::fs;

const GRIP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/05_parallel_servo_gripper/gripper.json"
);
fn save(test: &str, v: &Value) {
    fs::write(
        work(test).join("scene.json"),
        serde_json::to_vec(v).unwrap(),
    )
    .unwrap();
}
fn slide() -> Value {
    json!({
        "materials":[{"id":"m","color":[40,60,80]}],
        "parts":[
            {"part_id":"runner","material":"m","shape":{"type":"box","size":[decimal(12,5),decimal(2,3),decimal(2,3)]}},
            {"part_id":"stop","material":"m","translate":[decimal(37131,6),0,0],"shape":{"type":"box","size":[decimal(12,5),decimal(2,3),decimal(2,3)]}}
        ],
        "motion":{"param":"stroke","range":[0,1],"seconds":2,"frames":3,"precision_mm":decimal(2,3),
         "joints":[{"type":"prismatic","part":"runner","axis":[1,0,0],"travel":{"limits":[0,decimal(1,1)],"input":{"type":"driver","ratio":decimal(1,1)}}}]}
    })
}
#[test]
fn continuous_collision_between_keys_and_minimum_bound() {
    let test = "continuous";
    let mut s = slide();
    save(test, &s);
    for cmd in [
        &["inspect", "scene.json"][..],
        &["export", "scene.json", "-o", "unsafe.mgb"],
    ] {
        let e = rejection(test, cmd, "motion_collision");
        assert!(near(&e["error"]["details"]["t"], 37131, 100000, 121));
    }
    s["parts"][1]["translate"][1] = json!(decimal(231, 5));
    save(test, &s);
    let r = run(test, &["inspect", "scene.json"]);
    let m = &r["motion"];
    assert!(m["certified_intervals"].as_u64().unwrap() > 2);
    assert!(m["lower_bound"].scaled(1000000000) <= 310001);
    assert!(near(&m["min_dynamic_clearance"], 3100, 10000000, 21));
    s["motion"]["joints"][0]["travel"]["limits"][1] = json!(decimal(9, 2));
    save(test, &s);
    rejection(test, &["inspect", "scene.json"], "joint_limit");
}
#[test]
fn singular_unreachable_and_wrong_branch_length() {
    let test = "dead_center";
    let mut s = slide();
    s["parts"][1]["translate"] = json!([0, 0, 0]);
    for name in ["crank", "link"] {
        s["parts"].as_array_mut().unwrap().push(json!({"part_id":name,"material":"m",
            "shape":{"type":"box","size":[decimal(1,2),decimal(25,2),decimal(1,2)]},
            "anchors":{"a":{"origin":[0,0,0],"normal":[0,0,1]},"b":{"origin":[0,decimal(25,2),0],"normal":[0,0,1]}}}));
    }
    s["motion"]["closures"] = json!([{"anchors":["@stop:origin","@runner:origin"],"crank":"crank","rod":"link","angle_limits":[-180,180],"branch":1}]);
    for (x, code) in [
        (decimal(5, 1), "singular_joint"),
        (decimal(625, 3), "unreachable"),
    ] {
        s["parts"][0]["translate"] = json!([x, 0, 0]);
        save(test, &s);
        let e = rejection(test, &["inspect", "scene.json"], code);
        assert_eq!(e["error"]["details"]["pair"], json!(["crank", "link"]));
        assert_eq!(e["error"]["details"]["t"], decimal(0, 1));
    }
    s["parts"][0]["translate"] = json!([decimal(25, 2), 0, 0]);
    s["motion"]["closures"][0]["branch"] = json!(0);
    save(test, &s);
    rejection(test, &["inspect", "scene.json"], "invalid_motion");
    s["motion"]["closures"][0]["branch"] = json!(-1);
    s["motion"]["closures"][0]["parallel"] =
        json!({"pivot":"@stop:+x","outer":"other","carrier":"jaw"});
    for name in ["other", "jaw"] {
        let mut bar = s["parts"][2].clone();
        bar["part_id"] = json!(name);
        s["parts"].as_array_mut().unwrap().push(bar);
    }
    save(test, &s);
    rejection(test, &["inspect", "scene.json"], "closure_residual");
}
#[test]
fn cylindrical_spherical_and_gear_coupling() {
    let test = "gear";
    let mut s = slide();
    s["motion"]["joints"] = json!([
        {"type":"cylindrical","part":"runner","axis":[0,1,0],
         "angle":{"limits":[0,90],"input":{"type":"driver","ratio":90}},
         "travel":{"limits":[0,decimal(1,2)],"input":{"type":"screw","source":"runner.angle","lead":decimal(8,3)}}},
        {"type":"spherical","part":"stop","xyz":[
            {"limits":[-45,0],"input":{"type":"coupler","source":"runner.angle","ratio":decimal(-5,1)}},
            {"limits":[0,10],"input":{"type":"driver","ratio":10}},
            {"limits":[0,20],"input":{"type":"driver","ratio":20}}]}
    ]);
    save(test, &s);
    let r = run(test, &["inspect", "scene.json", "--set", "stroke=1"]);
    let a = &r["parts"][0]["world_matrix"];
    assert!(near(&a[13], 200000, 100000000, 1));
    assert!(near(&a[2], -1000000, 1000000, 1));
    let b = &r["parts"][1]["world_matrix"];
    // sin(-45 degrees) * cos(10 degrees), rounded to 18 places.
    assert!(near(
        &b[6],
        -696364240320018932,
        10i128.pow(18),
        10i128.pow(12)
    ));
    run(test, &["export", "scene.json", "-o", "gear.mgb"]);
    let data = fs::read(work(test).join("gear.mgb")).unwrap();
    assert_eq!(&data[..4], b"MGB\0");
    let end = 20 + u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
    let doc: Value = serde_json::from_slice(&data[20..end]).unwrap();
    let animation = &doc["animations"][0];
    assert!(!animation["channels"].as_array().unwrap().is_empty());
    let track = |v: &Value| &doc["accessors"][v.as_u64().unwrap() as usize];
    for sampler in animation["samplers"].as_array().unwrap() {
        let a = track(&sampler["input"]);
        let b = track(&sampler["output"]);
        assert_eq!(a["componentType"], 0x4d51);
        assert_eq!(b["componentType"], 0x4d51);
        assert_eq!(a["count"], 5);
        assert_eq!(b["count"], 5);
        let view = &doc["bufferViews"][a["bufferView"].as_u64().unwrap() as usize];
        let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
        for i in 0..5 {
            let at = start + i * 32;
            let t = num_bigint::BigInt::from_signed_bytes_le(&data[at..at + 32]);
            assert_eq!(t, num_bigint::BigInt::from(i) << 127usize);
        }
    }
}
#[test]
fn gripper_parallelism_and_shared_geometry() {
    let r = run("five", &["inspect", GRIP]);
    let m = &r["motion"];
    assert!(m["dynamic_pairs"].as_u64().unwrap() > 30000);
    assert!(m["lower_bound"].scaled(100000) > 11);
    assert!(m["max_closure_residual"].scaled(100000000) < 1);
    assert!(m["max_parallel_error_sin"].scaled(1000000000) < 1);
    for (i, x) in [76, 8].into_iter().enumerate() {
        assert!(near(&m["gauge"][i]["mm"], x * 1000, 1000, 1));
    }
    assert!(
        r["parts"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p.get("shared_with").is_some())
            .count()
            > 120
    );
    for set in r["uv"]["atlases"].as_object().unwrap().values() {
        assert_eq!(set["resolution"], 4096);
        assert!(set["px_per_mm"].scaled(1) >= 10);
    }
}
#[test]
fn carbon_cut_mask_relief_and_sequence_on_d3d() {
    let test = "ply_test";
    let mut s = slide();
    s["parts"][1]["translate"] = json!([decimal(5, 2), decimal(25, 3), 0]);
    s["parts"][0]["shape"] =
        json!({"type":"box","size":[decimal(24,3),decimal(16,3),decimal(6,3)]});
    s["parts"][0]["cuts"] = json!([{"id":"mill","datum":"+z","at":[0,0],"segments":32,"entry_chamfer":decimal(35,5),"min_wall":decimal(1,3),"tool":{"type":"slot","length":decimal(16,3),"width":decimal(8,3)}}]);
    s["materials"][0] = json!({"id":"m","color":[54,62,69],"roughness":decimal(34,2),"self_ao_only":true,
        "clearcoat":{"factor":decimal(93,2),"roughness":decimal(18,2)},
        "finish":{"id":"weave","pattern":"carbon","period_mm":decimal(11,1),"relief_mm":decimal(24,3),"roughness_variation":decimal(8,2)}});
    s["bake"] = json!({"bit_depth":8,"resolution":512,"seed":54,"ao_samples":2,"ao_radius":decimal(5,3),"edge_width":decimal(2,4)});
    s["parts"][1]["shape"] = json!({"type":"box","size":[decimal(3,3),decimal(4,3),decimal(4,3)]});
    save(test, &s);
    {
        let driver = super::rebuild::hardware(test, "scene.json");
        let m = run(test, &["bake", "scene.json", "--adapter", driver]);
        assert_eq!(m["adapter"]["actual"], driver);
        let coat = read_png(test, "scene.maps/clearcoat.png", 512);
        let mask = coat.as_chunks::<3>().0;
        // R stores final strength, not a unit mask. G is coat roughness.
        let full = ((93 * 255 + 50) / 100) as u8;
        let roughness = ((18 * 255 + 50) / 100) as u8;
        let orm = read_png(test, "scene.maps/orm.png", 512);
        let base = read_png(test, "scene.maps/base_color.png", 512);
        let mut levels = std::collections::BTreeSet::new();
        for (i, &[a, g, b]) in mask.iter().enumerate() {
            assert_eq!(b, 0);
            assert!(a <= full);
            if a != 0 {
                assert_eq!(g, roughness);
            }
            if a == 0 && orm[3 * i + 1] > 135 {
                levels.insert(base[3 * i]);
            }
        }
        assert!(levels.len() > 12);
        assert!(mask.iter().filter(|p| p[0] == full).count() > 10000);
        assert!(
            mask.iter()
                .filter(|p| p[0] > 0 && u32::from(p[0]) * 255 < 230 * u32::from(full))
                .count()
                > 100
        );
        let frame = run(
            test,
            &[
                "render",
                "scene.json",
                "--adapter",
                driver,
                "--view",
                "iso",
                "--size",
                "160",
                "--motion",
                "stroke:0:1:3",
                "-o",
                "sheet.png",
            ],
        );
        assert_eq!(frame["width"], 480);
        for tile in frame["frames"].as_array().unwrap() {
            assert_eq!(tile["adapter"]["actual"], driver);
            assert!(tile["foreground_pixels"].as_u64().unwrap() > 100);
        }
    }
}
#[test]
fn shared_boolean_cut_keeps_one_atlas_owner_and_mesh() {
    let test = "instances";
    let mut spec = json!({
        "bake":{"seed":19,"resolution":512,"ao_samples":1,"ao_radius":decimal(4,3),"edge_width":decimal(32,5)},
        "materials":[{"id":"m","color":[66,69,74],"self_ao_only":true,
            "clearcoat":{"factor":1,"roughness":decimal(14,2)},
            "finish":{"id":"f","pattern":"carbon","period_mm":decimal(15,1),"relief_mm":decimal(32,3),"roughness_variation":decimal(5,2)}}],
        "parts":[],
        "templates":{"plate":[{"part_id":"blank","material":"m",
            "shape":{"type":"box","size":[decimal(24,3),decimal(22,3),decimal(6,3)]},
            "subtract":[{"id":"cut","datum":"center","offset":[decimal(37,5),decimal(11,4),0],"rotate_deg":[90,0,0],
              "tool":{"type":"cylinder","radius":decimal(5,3),"height":decimal(11,3),"segments":24},
              "opens":["stock","stock"],"min_wall":decimal(1,3)}]}]},
        "instances":[{"id":"bracket","template":"plate","share_mesh":true,
             "array":{"type":"linear","count":3,"step":[decimal(38,3),0,0]}}]
    });
    save(test, &spec);
    let audit = run(test, &["inspect", "scene.json"]);
    let owner = &audit["parts"][0];
    assert_eq!(
        owner["uv"]["islands"].as_array().unwrap().len() as u64,
        audit["uv"]["islands"].as_u64().unwrap()
    );
    assert_eq!(audit["parts"][2]["shared_with"], owner["part_id"]);
    {
        let driver = super::rebuild::hardware(test, "scene.json");
        let m = run(test, &["bake", "scene.json", "--adapter", driver]);
        assert!(m["maps"]["clearcoat"]["bytes"].as_u64().unwrap() > 1000);
        assert_eq!(
            m["statistics"]["parts"]["bracket.01.blank"]["shared_with"],
            owner["part_id"]
        );
        run(test, &["export", "scene.json", "-o", "shared.mgb"]);
        let b = fs::read(work(test).join("shared.mgb")).unwrap();
        assert_eq!(&b[..4], b"MGB\0");
        let end = 20 + u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize;
        let g: Value = serde_json::from_slice(&b[20..end]).unwrap();
        assert_eq!(g["meshes"].as_array().unwrap().len(), 1);
        assert_eq!(g["nodes"].as_array().unwrap().len(), 3);
        assert!(
            g["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|node| node["mesh"] == 0)
        );
        assert_eq!(
            g["materials"][0]["extensions"]["KHR_materials_clearcoat"]["clearcoatTexture"]["index"],
            3
        );
    }
    spec["materials"][0]["self_ao_only"] = json!(false);
    save(test, &spec);
    rejection(test, &["inspect", "scene.json"], "invalid_instance");
}
