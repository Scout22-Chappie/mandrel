#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
use serde_json::Value;
use std::{path::Path, process::Command};

#[test]
fn warden_has_a_complete_audited_cycle_and_single_file_tracks() {
    let dir = Path::new("models/char_03_draconic_warden");
    let run = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("check")
        .arg(dir.join("warden.json"))
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let doc: Value = serde_json::from_slice(&run.stdout).unwrap();
    let gate = &doc["quality_gate"];
    let a = &gate["anatomy"];
    assert_eq!(a["archetype"], "non_human");
    assert_eq!(a["illegal_penetrations"], 0);
    assert!(a["poses"].as_array().unwrap().len() >= 50);
    for side in ["L", "R"] {
        let m = &a["membranes"][format!("veil.{side}")];
        let range = &m["radial_clearance_mm"];
        assert!(range[0].scaled(100) >= 5 && range[1].scaled(10) <= 35);
        assert!(m["max_edge_altitude_ratio"].scaled(1) <= 14);
        assert!(
            m["area_ratio_range"][0].scaled(100) >= 55
                && m["area_ratio_range"][1].scaled(100) <= 165
        );
    }
    for (part, base) in [
        ("saddle.L", "core"),
        ("saddle.R", "core"),
        ("belt.L", "core"),
        ("belt.R", "core"),
        ("breast", "core"),
        ("bracer", "arm"),
        ("greave.L", "leg.L"),
        ("greave.R", "leg.R"),
    ] {
        let fit = a["seats"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["part"] == part && v["base"] == base)
            .unwrap();
        assert!(fit["samples"].as_u64().unwrap() >= 384);
        assert!(fit["peak_p85_mm"].scaled(1) <= fit["max_mm"].scaled(1));
    }
    let panels = gate["cloth"].as_object().unwrap();
    assert!(panels.len() >= 3);
    for panel in panels.values() {
        assert!(panel["strain"]["main"]["peak"].scaled(10) < 1);
        assert!(
            panel["contact_projections"]
                .as_object()
                .unwrap()
                .iter()
                .any(|(n, k)| n.starts_with("leg.") && k.as_u64().unwrap() > 0)
        );
    }
    let eyes = a["closed"].as_array().unwrap();
    assert!(
        eyes.len() >= 4
            && eyes
                .iter()
                .all(|r| r["visible"] == 0 && r["rays"].as_u64().unwrap() > 1000)
    );
    assert!(
        a["seats"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["peak_gap_mm"].scaled(1) <= 4)
    );
    assert!(gate["cloth"]["standard"]["peak_tension_strain"].scaled(10) < 1);
    assert!(gate["cloth"]["standard"]["strain"]["main"]["peak"].scaled(100) < 10);
    assert_eq!(a["bindings"]["shutter"]["mount"], "elbow");
    let chain = a["bindings"]["caudal"]["influences"].as_array().unwrap();
    assert!(
        chain.len() >= 10
            && chain
                .iter()
                .all(|k| k == "root" || k.as_str().unwrap().starts_with("fan"))
    );
    for name in ["warden", "bind"] {
        let b = std::fs::read(dir.join(format!("{name}.glb"))).unwrap();
        assert_eq!(&b[..4], b"glTF");
        let end = u32::from_le_bytes(b[12..16].try_into().unwrap()) as usize + 20;
        let gltf: Value = serde_json::from_slice(&b[20..end]).unwrap();
        assert_eq!(
            gltf["skins"][0]["joints"].as_array().unwrap().len() as u64,
            a["joints"]
        );
        if name == "bind" {
            assert!(gltf.get("animations").is_none());
            continue;
        }
        let channels = gltf["animations"][0]["channels"].as_array().unwrap();
        for eye in ["amber.L", "amber.R"] {
            let node = gltf["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .position(|n| n["name"] == eye)
                .unwrap();
            assert!(
                channels
                    .iter()
                    .any(|c| c["target"]["path"] == "weights" && c["target"]["node"] == node)
            );
        }
        for path in ["rotation", "translation", "weights"] {
            assert!(channels.iter().any(|c| c["target"]["path"] == path))
        }
        for ext in [
            "KHR_materials_sheen",
            "KHR_materials_clearcoat",
            "KHR_materials_ior",
        ] {
            assert!(
                gltf["extensionsUsed"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|x| x == ext)
            )
        }
        assert!(
            gltf["images"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["bufferView"].is_number())
        );
        assert!(
            gltf["materials"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["name"] == "gill@hide" && m["emissiveTexture"]["index"].is_number())
        );
        assert!(
            gltf["materials"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m["alphaMode"] == "MASK")
        );
    }
}
