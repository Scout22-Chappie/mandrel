use super::*;
#[test]
fn exact_codes_and_odd_scanlines() {
    for kind in [Unorm8, Unorm16, Float16, Float32] {
        for n in [3, 4] {
            let mut pixels = vec![];
            for i in 0..35u32 {
                let mut p = match kind {
                    Float32 => [0x80000000, 1 + i, 0x7f7fffff - i, 0x3f000000 + i],
                    Float16 => [0x8000, i, 0x7bff - i, 0x3800 + i],
                    _ => [i, 2 * i, kind.one() - i, i * 5],
                };
                if n == 3 {
                    p[3] = kind.one()
                }
                pixels.push(p);
            }
            let img = Image {
                w: 7,
                h: 5,
                n,
                kind,
                origin: if kind.ext() == "exr" { [-4, 8] } else { [0, 0] },
                pixels,
            };
            let bytes = img.encode("base_color").unwrap();
            let decoded = Image::decode(&bytes).unwrap();
            assert_eq!(
                (
                    decoded.kind,
                    decoded.n,
                    decoded.w,
                    decoded.h,
                    decoded.origin
                ),
                (kind, n, 7, 5, img.origin)
            );
            assert_eq!(img.pixels, decoded.pixels);
            assert!(Image::decode(&bytes[..bytes.len() / 2]).is_err());
            if kind.ext() == "exr" {
                for i in 4..bytes.len() {
                    assert!(Image::decode(&bytes[..i]).is_err(), "{i}")
                }
            }
        }
    }
    for v in 0..=65535 {
        assert_eq!(Unorm16.encode(Unorm16.fixed(v).unwrap()), Some(v));
        if v & 0x7c00 != 0x7c00 && v != 0x8000 {
            assert_eq!(Float16.encode(Float16.fixed(v).unwrap()), Some(v))
        }
    }
}
#[test]
fn boundaries() {
    assert_eq!(Float32.encode(UNIT / 2 + 256), Some(0x3f000001));
    assert_eq!(Float32.encode(UNIT / 2 + 128), Some(0x3f000000));
    assert_eq!(Float32.encode(UNIT / 2 + 384), Some(0x3f000002));
    assert_eq!(Float16.encode(UNIT - UNIT / 4096), Some(0x3c00));
    assert_eq!(Float16.encode(128), Some(0));
    assert_eq!(Float16.encode(384), Some(2));
    assert_eq!(Float16.encode(65536 * UNIT), None);
    assert_eq!(Float32.fixed(1), None);
    assert_eq!(Float32.fixed(0x7f7fffff), None);
    for v in [0x7fc00000, 0xff800000, 0x7f800000] {
        let img = Image {
            w: 1,
            h: 1,
            n: 4,
            kind: Float32,
            origin: [0, 0],
            pixels: vec![[0, 0, v, 0]],
        };
        assert!(
            Image::decode(&img.encode("test").unwrap())
                .err()
                .unwrap()
                .message
                .contains("channel 2")
        )
    }
}
#[test]
fn full_scan_policy_and_budget() {
    let mut p = Policy::default();
    let mut data: Vec<_> = (0..65536)
        .map(|v| [UNIT * v / 65535, UNIT / 2, 0, UNIT])
        .collect();
    let choose = |p: &Policy, d: &[[i64; 4]]| p.select("base_color", d, 256, 4).unwrap().0;
    assert_eq!(choose(&p, &data), Unorm16);
    p.purpose = Purpose::Preview;
    assert_eq!(choose(&p, &data), Unorm8);
    data[65000][2] = -UNIT;
    assert_eq!(choose(&p, &data), Float16);
    data[65000][2] = 65536 * UNIT;
    assert_eq!(choose(&p, &data), Float32);
    p.mode = Some(Float16);
    assert!(p.select("base_color", &data, 256, 4).is_err());
    assert!(crate::maps::stripe(4096, Some(1)).is_err());
    assert!(crate::maps::stripe(4096, Some(512 * 1024 * 1024)).unwrap() < 4096);
    assert_eq!(crate::maps::stripe(4096, None).unwrap(), 4096);
}
#[test]
fn legacy_and_new_contracts() {
    let mut spec = json!({"materials":[{"id":"m","color":[40,50,60]}],"parts":[{"part_id":"box","shape":{"type":"box","size":[1,1,1]},"material":"m"}],"bake":{"resolution":256,"ao_samples":1,"ao_radius":1,"edge_width":1,"seed":7}});
    let parse = |v: &Value| crate::scene::Scene::parse(&serde_json::to_vec(v).unwrap());
    assert_eq!(parse(&spec).unwrap().bake.unwrap().bit_depth, 16);
    for depth in [8, 16] {
        spec["bake"]["bit_depth"] = json!(depth);
        assert_eq!(parse(&spec).unwrap().bake.unwrap().bit_depth, depth);
    }
    spec["bake"]["bit_depth"] = json!(32);
    assert!(parse(&spec).is_err());
    spec["bake"]["precision"] = json!({"mode":"float32"});
    assert!(parse(&spec).is_err());
    spec["bake"].as_object_mut().unwrap().remove("bit_depth");
    assert_eq!(
        parse(&spec).unwrap().bake.unwrap().precision.unwrap().mode,
        Some(Float32)
    );
    spec["bake"]["precision"] = json!({"mode":"auto","overrides":{"height_mm":"float32"}});
    assert!(parse(&spec).is_ok());
    spec["bake"]["precision"]["purpose"] = json!("preview");
    assert_eq!(
        parse(&spec).unwrap().maps_path(Path::new("scene.json")),
        Path::new("scene.preview.maps")
    );
    spec["bake"]["precision"]["mode"] = json!("float16");
    assert!(parse(&spec).is_err());
}
#[test]
fn linear_resolve_coverage() {
    let raw = [
        [0x40000000u32, 0, 0, 0x3f800000],
        [0, 0x3f000000, 0, 0x3f000000],
        [0; 4],
        [0; 4],
    ];
    let bytes: Vec<_> = raw
        .as_flattened()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    assert_eq!(
        crate::resolve::linear(&bytes, 1, 1, 2).unwrap(),
        vec![[(4 * UNIT + 1) / 3, UNIT / 3, 0, 3 * UNIT / 8]]
    );
}

#[test]
fn linear_png_reentry_and_acescg() {
    use crate::fixed::{ONE, V3, ZERO};
    let src = Image {
        w: 1,
        h: 1,
        n: 4,
        origin: [0, 0],
        kind: Unorm16,
        pixels: vec![[32768, 1, 65535, 12345]],
    };
    let bytes = src.encode("base_color").unwrap();
    let path = std::env::temp_dir().join(format!(
        "mandrel-linear-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    atomic(&path, &bytes).unwrap();
    let ((_, _, pixels, _), kind, linear) = crate::sample::image(&path, false, None, None).unwrap();
    fs::remove_file(path).unwrap();
    assert_eq!(kind, Unorm16);
    assert!(linear);
    assert_eq!(pixels[0], src.pixels[0].map(|x| q(x) / q(65535)));
    assert_eq!(Space::Acescg.linear(V3::splat(ONE)), V3::splat(ONE));
    let red = Space::Acescg.linear(V3::new(ONE, ZERO, ZERO));
    assert!(red.x > ONE && red.y < ZERO && red.z < ZERO);
}
#[test]
fn explicit_diagnostics_and_packed_conflicts() {
    let policy: Policy = serde_json::from_value(
        json!({"mode":"auto","overrides":{"roughness":"float32","ao":"unorm8"}}),
    )
    .unwrap();
    assert!(policy.validate().is_err());
    let forced: Policy =
        serde_json::from_value(json!({"mode":"float16","allow_lossy_master":true})).unwrap();
    assert!(
        forced
            .select("height_mm", &[[1, 0, 0, UNIT]], 1, 1)
            .is_err()
    );
    let data = [[UNIT, 0, 0, UNIT], [UNIT * 65536, 0, 0, UNIT]];
    let err = forced.select("emissive", &data, 2, 4).unwrap_err();
    assert_eq!(err.details.unwrap()[2]["xyc"], json!([1, 0, 0]));
    let strict = Policy {
        max_error: Some(q(0)),
        ..Policy::default()
    };
    assert_eq!(
        strict
            .select("roughness", &[[UNIT / 2 + 256, 0, 0, UNIT]], 1, 1)
            .unwrap()
            .0,
        Float32
    )
}
