//! Compare fresh geometry (not the reference values themselves) against
//! the registered raster samples and the requested relaxed mouth dimensions.
#[path = "exact/compare.rs"]
mod compare;
use compare::{Amount, Measure};
use serde_json::Value;
fn square(x: Amount) -> Amount {
    x.clone() * x
}
use std::{fs, path::Path, process::Command};

#[test]
fn scanline_calibration_and_blink_retention() {
    let dir = Path::new("models/head_01_east_asian_portrait");
    let photo: Value =
        serde_json::from_slice(&fs::read(dir.join("photo_pixels.json")).unwrap()).unwrap();
    let pupils = &photo["close_pupils"];
    let delta = |i: usize| pupils[1][i].scaled(100000) - pupils[0][i].scaled(100000);
    let norm2 = square(delta(0)) + square(delta(1));
    let px = &photo["close_px_mm"];
    assert!(px.scaled(1) > 0);
    assert!(square(px.scaled(6300000 - 1)) < norm2 && norm2 < square(px.scaled(6300000 + 1)));
    let out = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .arg("check")
        .arg(dir.join("portrait.json"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    for side in ["L", "R"] {
        let eye = &json["quality_gate"]["anatomy"][side];
        let aperture = eye["lid_top_mm"].scaled(10) - eye["lid_bottom_mm"].scaled(10);
        assert!(
            (Amount::from(73)..=Amount::from(76)).contains(&aperture),
            "{side} aperture in tenths {aperture:?}"
        );
    }
    let lower_lid = &json["quality_gate"]["facial_curvature"]["infraorbital"];
    assert!(lower_lid["peak_per_mm"].scaled(100) < 16);
    assert!(lower_lid["p99_per_mm"].scaled(100) < 10);
    let face = &json["quality_gate"]["anatomy"];
    for (key, min, max) in [
        ("brow_lid", 130, 145),
        ("mouth", 450, 465),
        ("upper_lip", 80, 85),
        ("lower_lip", 95, 105),
        ("ala", 385, 400),
    ] {
        let measured = face["features"][key]["measured_mm"].scaled(10);
        assert!(measured >= min && measured <= max);
    }
    let angle = face["mandible"]["angle_deg"].scaled(1);
    assert!((Amount::from(26)..=Amount::from(30)).contains(&angle));
    assert!(face["blink_area"]["minimum_ratio"].scaled(5) > 1);
    let sample = |id: &str, y: &Amount| {
        photo[id]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p[0].scaled(-1) == *y)
            .unwrap()[1]
            .scaled(1)
    };
    // Twice the original millimetres avoids dividing contour pairs.
    for (key, limit) in [("front", 4i128), ("profile", 7)] {
        let rows = face["contours"][key].as_array().unwrap();
        assert_eq!(rows.len(), if key == "front" { 9 } else { 14 });
        let mut sum = Amount::from(0);
        for row in rows {
            let y = row["y_mm"].scaled(1);
            let target = if key == "front" {
                sample("front_right", &y) - sample("front_left", &y)
            } else {
                photo["iris_z_mm"].scaled(2) + sample("right", &y) - sample("left", &y)
            };
            let bias = row["target_mm"].scaled(2) - target.clone();
            assert!(square(bias * 50000.into()) < 1);
            let error = row["measured_mm"].scaled(2) - target;
            assert!(square(error.clone()) < 14 * 14);
            sum = sum + square(error);
        }
        assert!(
            sum < limit * limit * rows.len() as i128,
            "{key} squared residual sum {sum:?}"
        );
    }
}

#[test]
fn exported_portrait_matches_photo_traces_and_cervical_sections() {
    let dir = Path::new("models/head_01_east_asian_portrait");
    let result = Command::new("node")
        .arg(dir.join("compare.cjs"))
        .arg("--check")
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value =
        serde_json::from_slice(&fs::read(dir.join("comparison.json")).unwrap()).unwrap();
    let projected = &report["O4C"]["projected"];
    for view in ["left", "right", "front"] {
        for k in [
            "upper",
            "lower",
            "brow_top",
            "brow_base",
            "tip",
            "nasal_base",
            "mouth",
            "ear",
        ] {
            let fit = &projected[view]["features"][k];
            assert!(!fit["model"].as_array().unwrap().is_empty());
            assert_eq!(
                fit["delta_mm"].as_array().unwrap().len(),
                fit["reference"].as_array().unwrap().len()
            );
        }
        if view != "front" {
            let throat = &projected[view]["contours"][view];
            assert!(throat["reference"].as_array().unwrap().len() >= 60);
            assert!(throat["rms_mm"].scaled(1) < 5);
        }
    }
    for side in ["-1", "1"] {
        let floor = &projected["concha"][side];
        assert_eq!(floor["samples"], 130);
        assert!(
            floor["min_mm"].scaled(1) > 0,
            "conchal floor on {side}: {floor}"
        );
    }
    let widths = projected["neck_width"].as_array().unwrap();
    assert!(widths.len() >= 35);
    let sum = widths
        .iter()
        .map(|r| square(r["width_error_mm"].scaled(1)))
        .reduce(|a, b| a + b)
        .unwrap();
    assert!(
        sum < 16 * widths.len() as i128,
        "neck squared residual sum {sum:?}"
    );
}
