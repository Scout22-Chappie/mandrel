use super::{compare::Measure, exact::decimal};
use super::{read_png, rejection, run, work};
use serde_json::{Value, json};
use std::fs;

#[test]
fn sewn_cotton_on_d3d11_and_warp() {
    let test = "cotton";
    let sample: Value = serde_json::from_slice(
        &fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/models/cloth_01_draped_outfit/outfit.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let mut cloth = sample["cloth"][1].clone();
    cloth.as_object_mut().unwrap().remove("transition");
    cloth["colliders"] = json!([]);
    cloth["seams"] = json!([{"a":["left","right",0,12],"b":["right","left",0,12]}]);
    cloth["pins"] = json!([["left", "top", 0, 8], ["right", "top", 0, 8]]);
    let panel = |id: &str, x: i32| {
        json!({"id":id,"grid":[8,12],"size_mm":[64,96],"rows":[
            {"at":0,"rail":[[x,-48,0],[x+64,-48,0]]},
            {"at":12,"rail":[[x,48,0],[x+64,48,0]]}
        ]})
    };
    cloth["panels"] = json!([panel("left", -64), panel("right", 0)]);
    let scene = json!({"params":sample["params"],"parts":[],"cloth":[cloth],
        "materials":[sample["materials"][2]],
        "bake":{"resolution":512,"seed":155,"ao_samples":2,"ao_radius":decimal(25,3),"edge_width":decimal(1,3)}});
    fs::write(
        work(test).join("cotton.json"),
        serde_json::to_vec(&scene).unwrap(),
    )
    .unwrap();
    rejection(
        test,
        &["inspect", "cotton.json", "--set", "pose=0.5"],
        "invalid_pose",
    );
    let r = run(test, &["inspect", "cotton.json", "--set", "pose=t_pose"]);
    assert_eq!(r["params"]["pose"], decimal(1, 0));
    assert_eq!(r["parts"][0]["cloth"]["sewn_pairs"], 13);
    assert_eq!(r["total"]["watertight"], true);
    // Lengthen both pinned upper edges without changing the paper. The
    // geometry is watertight but cannot be dressed within the cotton limit.
    let mut stretched = scene.clone();
    for panel in stretched["cloth"][0]["panels"].as_array_mut().unwrap() {
        for row in panel["rows"].as_array_mut().unwrap() {
            for point in row["rail"].as_array_mut().unwrap() {
                point[0] = decimal(i128::from(point[0].as_i64().unwrap()) * 122, 2);
            }
        }
    }
    fs::write(
        work(test).join("pulled.json"),
        serde_json::to_vec(&stretched).unwrap(),
    )
    .unwrap();
    let fail = rejection(test, &["inspect", "pulled.json"], "excessive_cloth_strain");
    assert!(fail["error"]["details"]["main"]["peak"].scaled(10) > 1);
    for driver in ["hardware", "warp"] {
        let b = run(test, &["bake", "cotton.json", "--adapter", driver]);
        assert_eq!(b["adapter"]["actual"], driver);
        for pass in ["shaded", "tangent_normal", "uv_checker"] {
            let r = run(
                test,
                &[
                    "render",
                    "cotton.json",
                    "--set",
                    "pose=relaxed_stand",
                    "--view",
                    "front",
                    "--pass",
                    pass,
                    "--adapter",
                    driver,
                    "--size",
                    "512",
                    "-o",
                    "probe.png",
                ],
            );
            assert_eq!(r["adapter"]["actual"], driver);
            assert!(r["foreground_pixels"].as_u64().unwrap() > 40000);
            let frame = read_png(test, "probe.png", 512);
            let (lo, hi) = frame
                .as_chunks::<3>()
                .0
                .iter()
                .enumerate()
                .filter(|(i, _)| (175..337).contains(&(i % 512)) && (175..337).contains(&(i / 512)))
                .map(|(_, c)| c[0])
                .fold((255u8, 0u8), |(min, max), v| (min.min(v), max.max(v)));
            assert!(hi - lo > 4, "{driver}/{pass}: {lo}..{hi}");
        }
    }
}
