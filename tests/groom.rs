//! Round-trip both production presets. Verify image bytes and alpha
//! semantics on the material actually bound to each exported primitive.
#[path = "exact/compare.rs"]
mod compare;
use compare::Measure;
use serde_json::Value;
use std::{fs, path::Path, process::Command};

#[test]
fn crop_and_parted_embed_audited_rgba_and_mask() {
    let dir = Path::new("models/hair_01_groom_study");
    let work = Path::new("target/cli-tests")
        .join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        })
        .join("grooms");
    fs::create_dir_all(&work).unwrap();
    let mut keys = vec![];
    for (style, suffix) in [("crop", ""), ("parted", ".style-1")] {
        let file = work.join(format!("{style}.mgb"));
        let run = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .arg("export")
            .arg(dir.join("groom.json"))
            .arg("--set")
            .arg(format!("style={style}"))
            .arg("-o")
            .arg(&file)
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        let audit: Value = serde_json::from_slice(&run.stdout).unwrap();
        keys.push(audit["bake_key"].as_str().unwrap().to_owned());
        let checked = Command::new(env!("CARGO_BIN_EXE_mandrel"))
            .arg("check")
            .arg(dir.join("groom.json"))
            .arg("--set")
            .arg(format!("style={style}"))
            .output()
            .unwrap();
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        let audit: Value = serde_json::from_slice(&checked.stdout).unwrap();
        let scalp = &audit["quality_gate"]["textures"]["fiber"]["fiber"]["scalp"];
        assert!(scalp["coverage"]["crown"]["covered"].scaled(100) >= 96);
        assert!(scalp["coverage"]["occiput"]["covered"].scaled(100) >= 96);
        assert!(scalp["void_fraction"].scaled(100) > 15);
        let bytes = fs::read(&file).unwrap();
        let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let g: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
        let expected =
            fs::read(dir.join(format!("groom{suffix}.maps/fiber.base_color.png"))).unwrap();
        assert_eq!(expected[25], 6);
        assert_eq!(
            u32::from_be_bytes(expected[16..20].try_into().unwrap()),
            4096
        );
        let get = |arr: &str, v: &Value| &g[arr][v.as_u64().unwrap() as usize];
        let mut hair = 0;
        for mesh in g["meshes"].as_array().unwrap() {
            let id = mesh["name"].as_str().unwrap();
            let prim = &mesh["primitives"][0];
            let mat = get("materials", &prim["material"]);
            if id == "head" || id.starts_with("ear.") {
                assert!(mat["alphaMode"].is_null());
                continue;
            }
            assert_eq!(mat["alphaMode"], "MASK");
            assert_eq!(mat["doubleSided"], true);
            let numerator = (num_bigint::BigInt::from(38) << 128usize) + 50u32;
            assert_eq!(
                mat["alphaCutoff"],
                serde_json::json!({"$q128":(numerator/100u32).to_string()})
            );
            assert!(prim["attributes"]["TANGENT"].is_number());
            let tex = get(
                "textures",
                &mat["pbrMetallicRoughness"]["baseColorTexture"]["index"],
            );
            let img = get("images", &tex["source"]);
            let view = get("bufferViews", &img["bufferView"]);
            let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
            assert!(
                bytes[start..start + view["byteLength"].as_u64().unwrap() as usize] == expected[..]
            );
            hair += 1;
        }
        assert_eq!(hair, 7);
    }
    assert_ne!(keys[0], keys[1]);
}
