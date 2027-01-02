//! End-to-end assembly test. Rebuild the paper simulation, not a saved report.
#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
use serde_json::Value;
use std::process::Command;

#[test]
fn clothed_portrait_has_live_hands_and_bilateral_shoe_contact() {
    let result = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .args([
            "check",
            "models/char_02_human_reference/human.json",
            "--set",
            "pose=stand",
            "--pose",
            "idle",
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let json: Value = serde_json::from_slice(&result.stdout).unwrap();
    let q = &json["quality_gate"];
    assert_eq!(q["grade"], "character");
    assert!(q["anatomy"]["body"]["joints"].as_u64().unwrap() >= 62);
    assert_eq!(q["sculpt"]["penetrations"], 0);
    for side in ["L", "R"] {
        assert_eq!(
            q["anatomy"]["body"][side]["flexion"]
                .as_array()
                .unwrap()
                .len(),
            4
        );
        let gap =
            &q["hair"]["scalp"]["contacts"][format!("arm_{side}")]["clearance_mm_capped_at_2"];
        assert!(gap.scaled(1) > 0);
    }
    for id in ["tee", "trousers"] {
        let cloth = &q["cloth"][id];
        assert!(cloth["strain"]["main"]["peak"].scaled(100) < 10);
        assert!(
            cloth["paper_faces"]
                .as_object()
                .unwrap()
                .values()
                .map(|count| count.as_u64().unwrap())
                .sum::<u64>()
                > 1000
        );
    }
    assert!(
        q["cloth"]["tee"]["transition"]["swept_intervals"]
            .as_u64()
            .unwrap()
            > 0
    );
    let pants = &q["cloth"]["trousers"];
    for shoe in ["pair.00", "pair.01"] {
        for support in ["tongue", "roll"] {
            let id = format!("{shoe}.{support}");
            assert!(pants["contact_projections"][&id].as_u64().unwrap() > 0);
            assert!(pants["clearance_mm_capped_at_50"][&id].scaled(1) > 0);
        }
    }
}
