use super::{binding_audit, read_png, rejection, run, work};
use super::{
    compare::{Amount, Measure},
    exact::decimal,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fs};

fn write(test: &str, name: &str, v: &Value) {
    fs::write(work(test).join(name), serde_json::to_vec(v).unwrap()).unwrap();
}

pub(super) fn hardware(test: &str, spec: &str) -> &'static str {
    let probe = run(
        test,
        &[
            "render",
            spec,
            "--adapter",
            "hardware",
            "--pass",
            "part_id",
            "--size",
            "64",
            "-o",
            "probe.png",
        ],
    );
    check_driver(&probe, "hardware");
    "hardware"
}

fn check_driver(frame: &Value, driver: &str) {
    assert_eq!(frame["adapter"]["actual"], driver);
    assert_eq!(frame["adapter"]["requested"], driver);
    assert_eq!(frame["adapter"]["debug_layer"], cfg!(debug_assertions));
    assert!(!frame["adapter"]["name"].as_str().unwrap().is_empty());
}

fn seat(test: &str) -> &'static str {
    let file = "seat.json";
    write(
        test,
        file,
        &json!({"params":{"a":decimal(1,2),"b":{"default":0,"min":-2,"max":2}},
        "materials":[{"id":"steel","color":[128,140,144]}],
        "parts":[{"part_id":"seat","material":"steel","shape":{"type":"box","size":["=a",decimal(2,2),"=0.03+b/1000"]}}]}),
    );
    file
}

#[test]
fn cli_parameters_and_signed_planes_reject_malformed_input() {
    let test = "parameter_args";
    let file = seat(test);
    let r = run(
        test,
        &["inspect", file, "--set", "b=-1.25", "--set", "a=0.015"],
    );
    assert_eq!(r["params"], json!({"a":decimal(15,3),"b":decimal(-125,2)}));
    for (s, e) in [
        ("a=NaN", "invalid_arguments"),
        ("n=0", "unknown_parameter"),
        ("b=2.01", "parameter_range"),
        ("a", "invalid_arguments"),
        ("a=1=2", "invalid_arguments"),
    ] {
        rejection(test, &["inspect", file, "--set", s], e);
    }
    rejection(
        test,
        &["inspect", file, "--set", "a=0.1", "--set", "a=0.2"],
        "invalid_arguments",
    );
    rejection(
        test,
        &["inspect", file, "--clip", "1,0,0,0"],
        "invalid_arguments",
    );
    rejection(
        test,
        &["render", file, "--clip", "0,0,0,1", "-o", "bad.png"],
        "invalid_clip",
    );
}

#[test]
fn hardware_clip_rejects_empty_frame() {
    let test = "empty_frame";
    let file = seat(test);
    rejection(
        test,
        &[
            "render",
            file,
            "--clip",
            "1,0,0,-1",
            "-o",
            "empty.png",
            "--adapter",
            "hardware",
            "--size",
            "96",
        ],
        "empty_frame",
    );
}

#[test]
fn hardware_section_uses_the_true_open_bore_and_clip_halfspace() {
    let test = "clip";
    let file = "sleeve.json";
    write(
        test,
        file,
        &json!({"materials":[{"id":"steel","color":[89,106,121],"metallic":decimal(85,2),"roughness":decimal(4,1)}],
      "parts":[{"part_id":"sleeve","material":"steel","shape":{"type":"cylinder","radius":decimal(1,2),"height":decimal(4,2),"segments":64,"wall":decimal(2,3)}},
               {"part_id":"above","material":"steel","translate":[0,decimal(13,3),0],"shape":{"type":"box","size":[decimal(6,3),decimal(6,3),decimal(6,3)]}}]}),
    );
    {
        let driver = hardware(test, file);
        let render = |pass: &str, plane: &str, from: &str| {
            let frame = run(
                test,
                &[
                    "render",
                    file,
                    "--adapter",
                    driver,
                    "--clip",
                    plane,
                    "--pass",
                    pass,
                    "--view",
                    "macro",
                    "--part",
                    "sleeve",
                    "--anchor",
                    "center",
                    "--from",
                    from,
                    "--span",
                    "0.024",
                    "--size",
                    "301",
                    "-o",
                    "slice.png",
                ],
            );
            check_driver(&frame, driver);
            let section = &frame["sections"]["sleeve"];
            // sin(pi/32), rounded to eighteen decimal places.
            let area = 32i128 * 98_017_140_329_560_602 * (100 - 64);
            assert_eq!(section["contours"], 2);
            let delta = section["area_mm2"].scaled(10i128.pow(18)) - Amount::from(area);
            assert!(delta > -10i128.pow(15) && delta < 10i128.pow(15));
            assert!(frame["sections"].get("above").is_none());
            (frame, read_png(test, "slice.png", 301))
        };
        let (frame, id) = render("part_id", "0,2,0,0.006", "top");
        let rgb = |p: &[u8], x: usize| <[u8; 3]>::try_from(&p[(150 * 301 + x) * 3..][..3]).unwrap();
        assert_eq!(rgb(&id, 150), [0; 3]);
        assert_eq!(
            rgb(&id, 263),
            serde_json::from_value::<[u8; 3]>(frame["parts"]["sleeve"]["color_rgb8"].clone())
                .unwrap()
        );
        assert_eq!(frame["parts"]["above"]["visible_pixels"], 0);
        assert!((17200..18500).contains(&frame["foreground_pixels"].as_u64().unwrap()));
        let (_, lit) = render("shaded", "0,1,0,0.003", "top");
        let [r, g, b] = rgb(&lit, 263);
        assert!(r > g && g > b, "unlit cap on {driver}: {r} {g} {b}");
        let (back, remaining) = render("part_id", "0,-1,0,-0.003", "bottom");
        assert!(back["parts"]["above"]["visible_pixels"].as_u64().unwrap() > 5300);
        assert_ne!(rgb(&remaining, 150), [0; 3]);
    }
}

#[test]
fn clearcoat_changes_the_specular_lobe_but_not_base_color_or_geometry() {
    let test = "coat";
    let mut v = json!({"materials":[{"id":"composite","color":[33,43,49],"metallic":decimal(19,2),"roughness":decimal(51,2)}],
        "parts":[{"part_id":"ball","material":"composite","shape":{"type":"sphere","segments":64,"rings":32,"radius":decimal(3,2)}}]});
    write(test, "bare.json", &v);
    v["materials"][0]["clearcoat"] = json!({"factor":decimal(95,2),"roughness":decimal(12,2)});
    write(test, "coat.json", &v);
    {
        let driver = hardware(test, "bare.json");
        let render = |name: &str, pass: &str| {
            let r = run(
                test,
                &[
                    "render",
                    name,
                    "--view",
                    "front",
                    "--pass",
                    pass,
                    "--adapter",
                    driver,
                    "--size",
                    "256",
                    "-o",
                    "ball.png",
                ],
            );
            check_driver(&r, driver);
            read_png(test, "ball.png", 256)
        };
        for pass in ["base_color", "normal"] {
            assert!(render("bare.json", pass) == render("coat.json", pass));
        }
        let bare = render("bare.json", "shaded");
        let coat = render("coat.json", "shaded");
        let differences = bare
            .iter()
            .zip(&coat)
            .map(|(&a, &b)| i16::from(b) - i16::from(a))
            .collect::<Vec<_>>();
        assert!(
            differences.iter().filter(|&&q| q > 8).count() > 1000,
            "missing coat lobe on {driver}"
        );
        assert!(
            differences.iter().any(|&q| q < -1),
            "missing base attenuation on {driver}"
        );
    }
}

#[test]
fn hardware_pose_bakes_keep_shared_emissive_and_omit_black_atlases() {
    let test = "variant_bake";
    let spec = "stack.json";
    let dir = work(test);
    let v = json!({"params":{"stroke_mm":{"default":0,"min":0,"max":25}},
        "bake":{"target_px_per_mm":5,"seed":44,"edge_width":decimal(32,5),"ao_radius":decimal(3,3),"ao_samples":2,
                "atlas_resolutions":{"mixed":512,"trim":256}},
        "materials":[{"id":"coat","color":[40,53,67],"metallic":decimal(36,2),"roughness":decimal(4,1),"clearcoat":{"factor":decimal(85,2),"roughness":decimal(17,2)},
            "finish":{"id":"twill","pattern":"carbon","period_mm":decimal(12,1),"relief_mm":decimal(31,3),"roughness_variation":decimal(13,2)}},
            {"id":"light","color":[210,141,76],"emissive":[205,91,32]}],
        "parts":[{"part_id":"arm","material":"coat","atlas":"link","shape":{"type":"loft","segments":5,"steps":5,"sections":[
            {"y":decimal(-42,3),"size":[decimal(22,3),decimal(17,3)],"radius":decimal(4,3)},{"y":0,"size":[decimal(35,3),decimal(17,3)],"radius":decimal(3,3)},
            {"y":"=0.042-stroke_mm/1000","size":[decimal(26,3),decimal(17,3)],"radius":decimal(3,3)}]}},
          {"part_id":"lens","material":"light","atlas":"mixed","translate":[decimal(35,3),0,0],"shape":{"type":"box","size":[decimal(14,3),decimal(14,3),decimal(13,3)]}},
          {"part_id":"cap","material":"coat","atlas":"mixed","translate":[decimal(35,3),decimal(-25,3),0],"shape":{"type":"box","size":[decimal(18,3),decimal(2,2),decimal(15,3)]}},
          {"part_id":"foot","material":"coat","atlas":"trim","translate":[decimal(-4,2),0,0],"shape":{"type":"box","size":[decimal(24,3),decimal(46,3),decimal(17,3)]}}]});
    write(test, spec, &v);
    {
        let driver = hardware(test, spec);
        let base = run(test, &["bake", spec, "--adapter", driver]);
        check_driver(&base, driver);
        let short = run(
            test,
            &["bake", spec, "--adapter", driver, "--set", "stroke_mm=24"],
        );
        check_driver(&short, driver);
        assert_ne!(base["key"], short["key"]);
        assert_eq!(short["maps_dir"], "stack.stroke_mm-24.maps");
        assert_eq!(short["atlases"]["link"]["resolution"], 1024);
        assert_eq!(short["atlases"]["mixed"]["resolution"], 512);
        assert_eq!(short["atlases"]["trim"]["resolution"], 256);
        let frame = run(
            test,
            &[
                "render",
                spec,
                "--set",
                "stroke_mm=24",
                "--adapter",
                driver,
                "--clip",
                "0,0,1,0",
                "--view",
                "front",
                "--size",
                "321",
                "-o",
                "short.png",
            ],
        );
        check_driver(&frame, driver);
        assert_eq!(frame["bake_key"], short["key"]);
        assert!(frame["sections"]["arm"]["area_mm2"].scaled(1) > 1200);
        let full = run(
            test,
            &["export", spec, "-o", "full.mgb", "--set", "stroke_mm=0"],
        );
        assert_eq!(full["bake_key"], base["key"]);
        let asset = run(
            test,
            &["export", spec, "--set", "stroke_mm=24", "-o", "short.mgb"],
        );
        assert_eq!(asset["bake_key"], short["key"]);
        let bytes = fs::read(dir.join("short.mgb")).unwrap();
        let end = 20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
        let doc: Value = serde_json::from_slice(&bytes[20..end]).unwrap();
        assert_eq!(doc["scenes"][0]["extras"]["params"]["stroke_mm"], 24);
        assert_eq!(doc["extensionsUsed"], json!(["KHR_materials_clearcoat"]));
        let images = doc["images"].as_array().unwrap();
        let names = images
            .iter()
            .map(|image| image["name"].as_str().unwrap())
            .collect::<BTreeSet<_>>();
        let mut expected = BTreeSet::from(["mixed.emissive".to_owned()]);
        for atlas in ["link", "mixed", "trim"] {
            for channel in ["base_color", "normal", "orm", "clearcoat"] {
                expected.insert(format!("{atlas}.{channel}"));
            }
        }
        assert_eq!(images.len(), names.len());
        assert!(
            names
                .iter()
                .copied()
                .eq(expected.iter().map(String::as_str))
        );
        let image = |binding: &Value| {
            let texture = &doc["textures"][binding["index"].as_u64().unwrap() as usize];
            &images[texture["source"].as_u64().unwrap() as usize]
        };
        for mat in doc["materials"].as_array().unwrap() {
            let name = mat["name"].as_str().unwrap();
            let atlas = name.split_once('@').unwrap().1;
            let pbr = &mat["pbrMetallicRoughness"];
            for (binding, channel) in [
                (&pbr["baseColorTexture"], "base_color"),
                (&pbr["metallicRoughnessTexture"], "orm"),
                (&mat["normalTexture"], "normal"),
                (&mat["occlusionTexture"], "orm"),
            ] {
                assert_eq!(image(binding)["name"], format!("{atlas}.{channel}"));
            }
            if name == "light@mixed" {
                assert_eq!(image(&mat["emissiveTexture"])["name"], "mixed.emissive");
                assert!(mat.get("extensions").is_none());
            } else {
                assert!(mat.get("emissiveTexture").is_none());
                let coat = &mat["extensions"]["KHR_materials_clearcoat"];
                assert_eq!(coat["clearcoatFactor"], 1);
                assert_eq!(coat["clearcoatRoughnessFactor"], 1);
                assert_eq!(coat["clearcoatTexture"], coat["clearcoatRoughnessTexture"]);
                let mask = image(&coat["clearcoatTexture"]);
                assert_eq!(mask["name"], format!("{atlas}.clearcoat"));
                let view = &doc["bufferViews"][mask["bufferView"].as_u64().unwrap() as usize];
                let start = end + 8 + view["byteOffset"].as_u64().unwrap() as usize;
                let png = &bytes[start..start + view["byteLength"].as_u64().unwrap() as usize];
                let mut decoder = png::Decoder::new(std::io::Cursor::new(png))
                    .read_info()
                    .unwrap();
                let mut raw = vec![0; decoder.output_buffer_size().unwrap()];
                let info = decoder.next_frame(&mut raw).unwrap();
                assert_eq!(
                    (info.color_type, info.bit_depth),
                    (png::ColorType::Rgb, png::BitDepth::Sixteen)
                );
                // The authored 0.85 / 0.17 factors now live in R/G, rounded to UNORM16.
                let code = |p: u32| (((65535 * p + 50) / 100) as u16).to_be_bytes();
                let [r, s] = code(85);
                let [g, t] = code(17);
                let active = [r, s, g, t, 0, 0];
                let pixels = raw.as_chunks::<6>().0;
                assert!(pixels.contains(&active));
                assert!(pixels.iter().all(|p| *p == active || *p == [0; 6]));
            }
        }
    }
}

const COILOVER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/04_coilover_suspension/coilover.json"
);

// Distance unit for this test is exactly the original 10^-7 metre bound.
const UNITS: i128 = 10_000_000;
fn coords(part: &Value, anchor: &str) -> [Amount; 3] {
    std::array::from_fn(|i| part["anchors"][anchor]["origin"][i].scaled(UNITS))
}
fn dist2(a: &[Amount; 3], b: &[Amount; 3]) -> Amount {
    a.iter()
        .zip(b)
        .map(|(x, y)| {
            let diff = x.clone() - y.clone();
            diff.clone() * diff
        })
        .reduce(|x, y| x + y)
        .unwrap()
}
fn close_length(squared: Amount, want: i128) {
    assert!(want >= 0);
    assert!((want == 0 || squared > (want - 1).pow(2)) && squared < (want + 1).pow(2));
}
fn close(actual: Amount, want: i128) {
    assert!(
        actual > want - 1 && actual < want + 1,
        "{actual:?} vs {want}"
    );
}
#[test]
fn coilover_stroke_keeps_one_connected_assembly_and_rebuilds_the_export() {
    let test = "stroke";
    let mut keys = BTreeSet::new();
    let mut previous = None;
    for (mm, nv, nt) in [(0i64, 302714, 605672), (24i64, 302153, 604550)] {
        let pose = format!("stroke_mm={mm}");
        let r = run(test, &["inspect", COILOVER, "--set", &pose]);
        assert_eq!(r["params"]["stroke_mm"], mm);
        assert_eq!(r["total"]["vertices"], nv);
        assert_eq!(r["total"]["triangles"], nt);
        for k in [
            "degenerate_triangles",
            "inconsistent_edges",
            "invalid_normals",
            "non_watertight_edges",
        ] {
            assert_eq!(r["total"][k], 0);
        }
        assert_eq!(r["uv"]["degenerate_triangles"], 0);
        assert_eq!(r["uv"]["overlap_ratio"], 0);
        assert!(r["uv"]["px_per_mm"].scaled(1) > 10);
        assert_eq!(r["assembly"]["full_assembly"], true);
        assert_eq!(r["assembly"]["interferences"], 0);
        assert_eq!(r["assembly"]["assertions"].as_array().unwrap().len(), 132);
        let contacts = r["assembly"]["contacts"].as_array().unwrap();
        assert_eq!(contacts.len(), 129);
        let mut connected = BTreeSet::from(["rocker"]);
        let mut pending = vec!["rocker"];
        while let Some(id) = pending.pop() {
            for q in contacts {
                let ids = q["parts"].as_array().unwrap();
                if ids.iter().any(|x| x == id) {
                    for x in ids {
                        let other = x.as_str().unwrap();
                        if connected.insert(other) {
                            pending.push(other);
                        }
                    }
                }
            }
        }
        assert_eq!(connected.len(), 119);
        assert_eq!(r["assembly"]["ports"].as_array().unwrap().len(), 8);
        for a in r["assembly"]["ports"].as_array().unwrap() {
            assert_eq!(a["origin_error"], 0);
            assert!(a["normal_error"].scaled(UNITS) <= 1);
        }
        assert_eq!(r["machining"]["feature_count"], 145);
        assert!(r["machining"]["minimum_wall"].scaled(UNITS) > 7990);
        let fits = r["machining"]["fits"].as_array().unwrap();
        assert_eq!(fits.len(), 27);
        for f in fits {
            let d = f["radial_clearance"].scaled(1);
            assert!(d >= f["min_clearance"].scaled(1) && d <= f["max_clearance"].scaled(1));
            assert!(f["engagement"].scaled(1) >= f["min_engagement"].scaled(1));
        }
        let parts = r["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 119);
        for p in parts {
            assert!(connected.contains(p["part_id"].as_str().unwrap()));
            assert!(p["manifold"] == true && p["outward"] == true && p["watertight"] == true);
            if let Some(features) = p["machining"]["features"].as_array() {
                for f in features {
                    assert!(f["remaining_wall"].scaled(1) >= f["min_wall"].scaled(1));
                }
            }
        }
        let p = |id: &str| parts.iter().find(|p| p["part_id"] == id).unwrap();
        let point = |id: &str| coords(p(id), "origin");
        let length = |id: &str| dist2(&coords(p(id), "top"), &coords(p(id), "bottom"));
        let s = i128::from(mm) * 10000;
        assert!(p("rocker")["uv"]["stretch_max"].scaled(10) < 17);
        assert_eq!(
            p("rocker")["machining"]["features"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        close_length(
            dist2(&point("main.axle"), &coords(p("rocker"), "rock.center")),
            3520000 - s,
        );
        close_length(dist2(&point("slider.axle"), &point("push.eye")), 3120000);
        close_length(dist2(&point("push.eye"), &coords(p("rocker"), "rod")), 0);
        close_length(
            dist2(&point("main.axle"), &point("valve.piston")),
            1410000 - s,
        );
        close_length(length("rod.immersed"), 682000 + s);
        close_length(length("rod.exposed"), 770000 - s);
        let ratio_den = 236i128.pow(2);
        let piston = point("ifp.core")[1].clone() * Amount::from(ratio_den);
        let expected = 1710000 * ratio_den - s * 95i128.pow(2);
        assert!(piston > expected - ratio_den && piston < expected + ratio_den);
        let coil = &p("coil.main")["route"];
        assert_eq!(coil["turns"], 8);
        close(coil["wire_diameter"].scaled(UNITS), 110000);
        close(coil["span"].scaled(UNITS), 1900000 - s);
        assert!(coil["axial_clearance"].scaled(UNITS) > 16000);
        let hose = &p("line.hose")["route"];
        close(hose["length"].scaled(UNITS), 3870000);
        assert!(hose["minimum_bend_radius"].scaled(UNITS) >= 410000);
        let state = (
            r["params"]["rocker_deg"].scaled(1),
            point("slider.axle")[1].clone(),
            coil["pitch"].scaled(UNITS),
            hose["tangent_lengths"][0].scaled(UNITS),
            coords(p("line.hose"), "start"),
        );
        if let Some((deg, y, pitch, lead, start)) = previous {
            assert!(state.0 < deg - Amount::from(13) && state.1 > y + Amount::from(260000));
            assert!(state.2 < pitch - Amount::from(30000) && state.3 > lead + Amount::from(30000));
            assert!(dist2(&state.4, &start) > 17000i128.pow(2));
        }
        previous = Some(state);
        let stats = run(
            test,
            &["export", COILOVER, "--set", &pose, "-o", "rebuild.mgb"],
        );
        assert!(keys.insert(stats["bake_key"].as_str().unwrap().to_owned()));
        let bytes = fs::read(work(test).join("rebuild.mgb")).unwrap();
        let doc = binding_audit(
            &bytes,
            &[4096, 2048, 4096, 2048, 4096, 4096, 4096, 4096, 2048],
            b"MGB\0",
            1,
        );
        let saved = doc["scenes"][0]["extras"]["params"].as_object().unwrap();
        let params = r["params"].as_object().unwrap();
        assert_eq!(
            saved.keys().collect::<Vec<_>>(),
            params.keys().collect::<Vec<_>>()
        );
        for (name, value) in params {
            if saved[name].get("$q128").is_some() {
                let scaled = value.scaled(1);
                let raw = saved[name].scaled(1);
                let unit = Amount::from((
                    num_bigint::BigInt::from(1),
                    num_bigint::BigInt::from(1) << 129usize,
                ));
                assert!(
                    scaled >= raw.clone() - unit.clone() && scaled <= raw + unit,
                    "{name}"
                );
            } else {
                assert_eq!(saved[name], *value, "{name}");
            }
        }
        assert_eq!(doc["nodes"].as_array().unwrap().len(), 119);
        let carbon = doc["materials"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "twill@carbon")
            .unwrap();
        let coat = &carbon["extensions"]["KHR_materials_clearcoat"];
        let mask = coat["clearcoatTexture"]["index"].as_u64().unwrap() as usize;
        assert_eq!(doc["images"][mask]["name"], "carbon.clearcoat");
        close(coat["clearcoatFactor"].scaled(UNITS), 9400000);
        close(coat["clearcoatRoughnessFactor"].scaled(UNITS), 1600000);
    }
    rejection(
        test,
        &["inspect", COILOVER, "--set", "stroke_mm=26"],
        "parameter_range",
    );
}

#[test]
fn coilover_hydraulic_sections_show_the_working_parts_on_hardware() {
    let test = "hydraulic_sections";
    {
        let driver = hardware(test, super::LAMP);
        for (pose, target, anchor, span, clip, expected) in [
            (
                "stroke_mm=0",
                "valve.piston",
                "valves",
                "0.070",
                "0,0,1,0",
                &[
                    "valve.piston",
                    "valve.glide",
                    "rod.immersed",
                    "valve.spool",
                    "rod.needle",
                    "comp.shim0",
                    "comp.shim1",
                    "comp.shim2",
                    "comp.shim3",
                    "comp.shim4",
                    "reb.shim0",
                    "reb.shim1",
                    "reb.shim2",
                    "reb.shim3",
                    "reb.shim4",
                ][..],
            ),
            (
                "stroke_mm=24",
                "ifp.core",
                "cut",
                "0.072",
                "0,0,1,-0.04",
                &[
                    "ifp.core",
                    "ifp.gas_seal",
                    "ifp.oil_seal",
                    "reservoir.shell",
                ][..],
            ),
            (
                "stroke_mm=24",
                "reservoir.head",
                "section",
                "0.091",
                "0,0,1,-0.04",
                &[
                    "comp.needle",
                    "reb.needle",
                    "comp.bias",
                    "reb.bias",
                    "comp.orifice",
                    "reb.orifice",
                    "union.in.boss",
                ][..],
            ),
        ] {
            let r = run(
                test,
                &[
                    "render",
                    COILOVER,
                    "--adapter",
                    driver,
                    "--pass",
                    "part_id",
                    "--set",
                    pose,
                    "--clip",
                    clip,
                    "--view",
                    "macro",
                    "--part",
                    target,
                    "--anchor",
                    anchor,
                    "--span",
                    span,
                    "--size",
                    "481",
                    "-o",
                    "sections.png",
                ],
            );
            check_driver(&r, driver);
            let png = read_png(test, "sections.png", 481);
            for id in expected {
                let p = &r["parts"][*id];
                let rgb: [u8; 3] = serde_json::from_value(p["color_rgb8"].clone()).unwrap();
                let counted = png.as_chunks::<3>().0.iter().filter(|&&v| v == rgb).count();
                assert_eq!(p["visible_pixels"], counted);
                assert!(counted > 48, "{driver} {id} has only {counted} pixels");
                assert!(r["sections"][*id]["area_mm2"].scaled(10) > 1, "{id}");
            }
        }
        for pose in ["stroke_mm=0", "stroke_mm=24"] {
            let r = run(
                test,
                &[
                    "render",
                    COILOVER,
                    "--adapter",
                    driver,
                    "--view",
                    "front",
                    "--size",
                    "480",
                    "--set",
                    pose,
                    "-o",
                    "assembly.png",
                ],
            );
            check_driver(&r, driver);
            assert!(
                r["views"][0]["nonblack_foreground_pixels"]
                    .as_u64()
                    .unwrap()
                    > 25000
            );
            assert_eq!(r["lighting"]["brdf"], "Cook-Torrance GGX");
            assert!(r["bake_key"].is_string());
        }
    }
}
