//! Intermediate coilover poses are geometry regressions, not assets.
//! The two delivered poses still go through CLI inspect with full map checks.
use crate::{quality_gate, scene::Scene};
use std::{fs, path::Path};

#[test]
fn coilover_geometry_series() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let input = root.join("models/04_coilover_suspension/coilover.json");
    let out = root.join(if cfg!(debug_assertions) {
        "target/travel/debug"
    } else {
        "target/travel/release"
    });
    fs::create_dir_all(&out).unwrap();
    for quarters in (0..=100).step_by(2).chain([1, 99]) {
        let stroke = crate::fixed::q(quarters) / crate::fixed::q(4);
        let scene = Scene::load(&input, &[("stroke_mm".into(), stroke)].into()).unwrap();
        let gate = quality_gate::geometry(&scene).unwrap();
        assert_eq!(gate["grade"], "production");
        assert_eq!(scene.assembly["full_assembly"], true);
        assert_eq!(scene.assembly["interferences"], 0);
        assert_eq!(scene.assembly["assertions"].as_array().unwrap().len(), 132);
        assert_eq!(scene.parts.len(), 119);
        let mut r = scene.report();
        for part in r["parts"].as_array_mut().unwrap() {
            part.as_object_mut().unwrap().retain(|key, _| {
                matches!(
                    key.as_str(),
                    "part_id"
                        | "anchors"
                        | "machining"
                        | "route"
                        | "manifold"
                        | "outward"
                        | "watertight"
                )
            });
        }
        fs::write(
            out.join(format!("{quarters}.json")),
            serde_json::to_vec(&r).unwrap(),
        )
        .unwrap();
    }
}
