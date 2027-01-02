mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn anchored_perspective_uses_real_hardware_coverage_and_fixture_filter() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/interior-camera-test");
    fs::create_dir_all(&dir).unwrap();
    let scene = json!({
        "materials":[{"id":"panel","color":[128,137,144],"metallic":decimal(25,2),"roughness":decimal(41,2)},
                     {"id":"light","color":[250,231,212],"emissive":[255,175,98],"metallic":decimal(4,2),"roughness":decimal(43,2)}],
        "parts":[{"part_id":"liner","material":"panel","shape":{"type":"box","size":[2,2,decimal(1,1)]},
                    "anchors":{"eye":{"origin":[0,0,decimal(205,2)],"normal":[0,0,1],"tangent":[1,0,0]}}},
                 {"part_id":"lightbar","material":"light","translate":[0,decimal(81,2),decimal(62,2)],
                    "shape":{"type":"box","size":[decimal(7,1),decimal(9,2),decimal(12,2)]}}]
    });
    fs::write(dir.join("scene.json"), scene.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&dir)
            .args([
                "render",
                "scene.json",
                "--adapter",
                "hardware",
                "--view",
                "macro",
                "--size",
                "128",
                "--part",
                "liner",
                "--anchor",
                "eye",
                "-o",
                "eye.png",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let output = run(&[
        "--fov",
        "90",
        "--fixtures",
        "light",
        "--eye-offset",
        "-0.125,0,0",
    ]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["adapter"]["actual"], "hardware");
    assert_eq!(
        report["lighting"]["point_sources_xyz_length"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(report["views"][0]["camera"]["fov_y_deg"], decimal(900, 1));
    assert_eq!(report["views"][0]["camera"]["eye"][0], decimal(-125, 3));
    let pixels = report["foreground_pixels"].as_u64().unwrap();
    assert!((4096..4500).contains(&pixels));
    // A two metre square exactly two metres from the camera must stay
    // square on non-square targets. The light is outside this silhouette.
    for height in [80, 192] {
        let out = run(&[
            "--height",
            &height.to_string(),
            "--fov",
            "90",
            "--pass",
            "part_id",
            "--only",
            "liner",
        ]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let f: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(f["views"][0]["camera"]["tile"], json!([0, 0, 128, height]));
        assert_eq!(f["parts"]["liner"]["visible_pixels"], height * height / 4);
        let bytes = fs::read(dir.join("eye.png")).unwrap();
        assert_eq!(
            u32::from_be_bytes(bytes[20..24].try_into().unwrap()),
            height as u32
        );
    }
    for (args, code) in [
        (vec!["--height", "100"], "invalid_arguments"),
        (vec!["--fov", "60", "--height", "63"], "invalid_arguments"),
        (vec!["--fov", "0"], "invalid_arguments"),
        (vec!["--eye-offset", "1,2,3"], "invalid_arguments"),
        (
            vec!["--fov", "65", "--eye-offset", "1,2"],
            "invalid_arguments",
        ),
        (vec!["--fov", "65", "--span", "1"], "invalid_arguments"),
        (
            vec!["--fov", "65", "--fixtures", "panel"],
            "invalid_fixture",
        ),
        (
            vec!["--fov", "65", "--fixtures", "light", "--only", "liner"],
            "invalid_fixture",
        ),
    ] {
        let out = run(&args);
        assert!(!out.status.success());
        assert_eq!(
            serde_json::from_slice::<Value>(&out.stderr).unwrap()["error"]["code"],
            code
        );
    }
}

#[test]
fn hardware_eye_and_shadowed_downlights() {
    let adapter = "hardware";
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/cabin")
        .join(adapter)
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let mut room = serde_json::json!({
        "studio_yaw_deg":12,
        "materials":[{"id":"floor","color":[159,147,121],"roughness":decimal(58,2)},
        {"id":"bar","color":[240,236,225],"emissive":[255,201,142]}],
        "parts":[{"part_id":"ground","material":"floor","translate":[0,decimal(-5,2),0],"shape":{"type":"box","size":[8,decimal(1,1),8]}},
        {"part_id":"lamp","material":"bar","translate":[0,2,0],"shape":{"type":"box","size":[1,decimal(35,3),decimal(4,1)]}}]
    });
    let run = |doc: &serde_json::Value, light: &str| {
        std::fs::write(dir.join("room.json"), doc.to_string()).unwrap();
        std::process::Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .current_dir(&dir)
            .args([
                "render",
                "room.json",
                "--view",
                "macro",
                "--camera",
                "0,1,1,0,45",
                "--fov",
                "64",
                "--height",
                "128",
                "--size",
                "192",
                "--adapter",
                adapter,
                "--downlights",
                light,
                "-o",
                "test.png",
            ])
            .output()
            .unwrap()
    };
    let frame = |doc: &serde_json::Value| {
        let out = run(doc, "bar");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(
            report["views"][0]["camera"]["eye"],
            serde_json::json!([0, 1, 1])
        );
        assert_eq!(
            report["lighting"]["downlights"]["xyz_length"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let mut r = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(dir.join("test.png")).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut b = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut b).unwrap();
        assert_eq!((info.width, info.height), (192, 128));
        let k = (64 * 192 + 96) * info.color_type.samples();
        b[k]
    };
    let bright = frame(&room);
    // This baffle is above the camera, so only the light sees it.
    room["parts"].as_array_mut().unwrap().push(serde_json::json!({"part_id":"baffle","material":"floor","translate":[0,decimal(15,1),0],"shape":{"type":"box","size":[1,decimal(4,2),1]}}));
    assert!(frame(&room) + 12 < bright);
    room["parts"][2]["translate"] = serde_json::json!([2, decimal(15, 1), 0]);
    assert_eq!(frame(&room), bright);
    let error = run(&room, "floor");
    assert!(!error.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&error.stderr).unwrap()["error"]["code"],
        "invalid_fixture"
    );
}
