use super::*;
use crate::legacy_numeric::Measure;
use crate::{quality_gate, scene::Scene};
fn study() -> Value {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/models/hair_01_groom_study/groom.json"
    ))
    .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}
fn build(v: &Value) -> Result<Scene> {
    Scene::parse(&serde_json::to_vec(v).unwrap())
}
#[test]
fn seed_reproduces_ribbon_frames_and_rejects_invalid_ranges() {
    let mut s = study();
    s["grooms"] = json!([s["grooms"][1]]);
    let a = build(&s).unwrap();
    let b = build(&s).unwrap();
    let p = a.parts.last().unwrap();
    let q = b.parts.last().unwrap();
    assert_eq!(p.mesh.positions, q.mesh.positions);
    assert_eq!(p.mesh.triangles, q.mesh.triangles);
    for count in [0, 39, 121] {
        s["grooms"][0]["fibers"] = json!(count);
        assert_eq!(build(&s).err().unwrap().code, "invalid_groom");
    }
}
#[test]
fn reject_buried_root_and_bald_crown() {
    let mut v = study();
    let mut s = build(&v).unwrap();
    let a = quality_gate::geometry(&s).unwrap();
    let scalp = s.parts.iter().position(|p| p.id == "scalp").unwrap();
    assert!(
        a["hair"]["scalp"]["coverage"]["crown"]["covered"]
            .fixed_value()
            .unwrap()
            >= (crate::fixed::q(96) / crate::fixed::q(100))
    );
    for i in 0..3 {
        let ear = &s.parts[i];
        let center = if i == 0 {
            crate::fixed::V3::ZERO
        } else {
            ear.world.transform_point3(
                crate::fixed::V3::from_array([77, -10, -4].map(crate::fixed::q))
                    / crate::fixed::q(1000),
            )
        };
        let saved = s.parts[scalp].mesh.positions[ACROSS / 2];
        s.parts[scalp].mesh.positions[ACROSS / 2] = center;
        let err = geometry(&s).unwrap_err();
        assert_eq!(err.code, "hair_penetration");
        s.parts[scalp].mesh.positions[ACROSS / 2] = saved;
    }
    let growth = &mut v["grooms"][0]["growth"];
    for layer in growth["layers"].as_array_mut().unwrap() {
        layer["count"] = json!(3)
    }
    growth["whorl_locks"] = json!(0);
    assert_eq!(
        geometry(&build(&v).unwrap()).unwrap_err().code,
        "bald_groom"
    );
}
#[test]
fn opaque_sheet_is_not_a_groom() {
    let mut v = study();
    v["grooms"] = json!([v["grooms"][1]]);
    let s = build(&v).unwrap();
    let atlas = s.parts.last().unwrap().atlas;
    let size = s.uv.sets[atlas].size as usize;
    let mut mask = vec![255; 4 * size * size];
    assert_eq!(
        texture(&s, atlas, &mask).unwrap_err().code,
        "perfunctory_hair"
    );
    mask.fill(0);
    assert_eq!(
        texture(&s, atlas, &mask).unwrap_err().code,
        "perfunctory_hair"
    );
}

// Compare the actual post-resolve frames. Reversing submission order
// must not change what is visible through another lock.
#[test]
fn coverage_is_depth_tested_and_reproducible_on_both_devices() {
    use crate::{
        cli::{Adapter, Options, Pass, View},
        maps::Maps,
        render::Renderer,
    };
    let file = std::path::Path::new("models/hair_01_groom_study/groom.json");
    let mut s = Scene::load(file, &crate::params::Values::new()).unwrap();
    let maps = Maps::load(&s, &s.maps_path(file)).unwrap();
    let mut devices = vec![];
    for adapter in [Adapter::Hardware, Adapter::Warp] {
        let opts = Options {
            adapter,
            pass: Pass::Shaded,
            view: View::Front,
            size: 320,
            focus: Default::default(),
            motion: None,
            clip: None,
            only: vec!["scalp".into()],
            through_glass: false,
        };
        let render = |scene: &Scene| {
            let mut r = Renderer::new(scene, &opts, Some(&maps)).unwrap();
            assert!(r.gpu.info.actual == adapter);
            r.draw(Pass::Shaded).unwrap();
            let out = r.readback().unwrap();
            r.draw(Pass::Shaded).unwrap();
            assert_eq!(
                out.iter()
                    .zip(r.readback().unwrap())
                    .filter(|(a, b)| **a != *b)
                    .count(),
                0
            );
            out
        };
        let image = render(&s);
        let fractional = image
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| (1..255).contains(&px[3]))
            .count();
        assert!(fractional > 500, "{fractional} fractionally covered pixels");
        let i = s.parts.iter().position(|p| p.id == "scalp").unwrap();
        s.parts[i].mesh.triangles.reverse();
        s.uv.parts[i].reverse();
        let reverse = render(&s);
        let different = reverse.iter().zip(&image).filter(|(a, b)| a != b).count();
        eprintln!(
            "{}: {different} RGBA channel differences after reversal",
            if adapter == Adapter::Hardware {
                "hardware"
            } else {
                "warp"
            }
        );
        assert!(
            different < image.len() / 1000,
            "{different} changed channels on reversal"
        );
        s.parts[i].mesh.triangles.reverse();
        s.uv.parts[i].reverse();
        devices.push(image);
    }
    let mae = devices[0]
        .iter()
        .zip(&devices[1])
        .map(|(a, b)| u128::from(a.abs_diff(*b)))
        .sum::<u128>();
    assert!(
        mae <= 2 * devices[0].len() as u128,
        "hardware vs WARP RGBA8 mean deviation {mae}/{}",
        devices[0].len()
    );
}

#[test]
fn long_guides_on_a_sculpted_support() {
    let mut scene = json!({
        "grade":"production",
        "bake":{"resolution":1024,"seed":42,"ao_samples":2,"ao_radius":crate::exact::decimal(2,2),"edge_width":crate::exact::decimal(1,3)},
        "materials":[{"id":"Gypsum","color":[162,152,148],"roughness":crate::exact::decimal(9,1)},
        {"id":"Ink","atlas":"fiber","color":[53,42,38],"roughness":crate::exact::decimal(5,1),
        "finish":{"id":"locks","pattern":"fiber","period_mm":crate::exact::decimal(9,2),"relief_mm":crate::exact::decimal(9,3),"roughness_variation":crate::exact::decimal(2,1)}}]
    });
    scene["parts"] = json!([{"part_id":"head","material":"Gypsum","shape":{
       "type":"sdf","bounds_mm":[[-22,-22,-22],[22,22,22]],"cell_mm":crate::exact::decimal(15,1),"edge_mm":crate::exact::decimal(177,2),
       "field":{"type":"ellipsoid","center":[0,0,0],"radii":[17,17,17]}
    }}]);
    scene["instances"] = json!([]);
    let guides = [-1, 1].map(|x| {
        json!({
            "root":[x*5,0,-16],"bend":[x*9,-48,-34],
            "tip":[x*17,-213,-27],"width_mm":7
        })
    });
    scene["grooms"] = json!([{"part_id":"fall","colliders":["head"],"material":"Ink","fullness":crate::exact::decimal(79,2),
        "steps":48,"seed":452,"fibers":120,"growth":{"type":"strip","count":12,"spread_mm":crate::exact::decimal(12,1),"guides":guides}
    }]);
    let s = build(&scene).unwrap();
    let qa = quality_gate::geometry(&s).unwrap();
    assert_eq!(qa["hair"]["fall"]["fibers"], 1440);
    assert_eq!(qa["sculpt"]["self_checks"], 1);
    assert!(s.parts[1].bounds.extent().y > crate::fixed::q(21) / crate::fixed::q(100));
}
