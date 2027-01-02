mod alignment_support;
use alignment_support::*;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn project() -> Value {
    serde_json::from_str(include_str!("../examples/surface/groove.json")).unwrap()
}
fn load(dir: &Path, p: &str) -> Value {
    serde_json::from_slice(&fs::read(dir.join(p)).unwrap()).unwrap()
}
fn command(dir: &Path, args: &[&str], ok: bool) -> Value {
    let start = std::time::Instant::now();
    let r = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let elapsed = start.elapsed().as_millis() as u64;
    println!("{args:?} {elapsed}ms");
    use std::io::Write;
    writeln!(
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(dir.join("timings.jsonl"))
            .unwrap(),
        "{}",
        json!({"args":args,"ms":elapsed,"ok":r.status.success()})
    )
    .unwrap();
    assert_eq!(
        r.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&r.stderr)
    );
    serde_json::from_slice(if ok { &r.stdout } else { &r.stderr }).unwrap()
}
fn store(dir: &Path, name: &str, v: &Value) {
    fs::write(dir.join(name), serde_json::to_vec_pretty(v).unwrap()).unwrap()
}
#[test]
fn projected_paths_and_geometry_identity() {
    let dir = fixture("ray");
    let mut doc = project();
    store(&dir, "native.json", &doc);
    let mut job = vec![json!({"op":"native_open","path":"native.json"})];
    job.extend_from_slice(&example()[..2]);
    job.extend([json!({"op":"redline_draw","reference":"front","part":"plate","role":"seam","id":"ink","closed":false,"required":true,"points_px":[[40,120],[280,120]]}),
    json!({"op":"redline_lock","ids":["ink"]}),
    json!({"op":"path_project","reference":"front","key":{"node":0,"primitive":0},"confirmed":true,"line":"ink","id":"trim"}),
    json!({"op":"path_material","id":"trim","radius_mm":1,"hardness":0,"path":"node.json"})]);
    let r = run(&dir, &job, true);
    assert_eq!(r[5]["gaps"].as_array().unwrap().len(), 2);
    let node = load(&dir, "node.json");
    assert_eq!(node["segments"].as_array().unwrap().len(), 2);
    doc["materials"][0]["graph"]["nodes"]["line"] = node;
    store(&dir, "transfer.json", &doc);
    command(&dir, &["inspect", "transfer.json"], true);
    doc["parts"][0]["shape"]["size"][0] = json!(1);
    store(&dir, "stale.json", &doc);
    assert_eq!(
        command(&dir, &["inspect", "stale.json"], false)["error"]["code"],
        "invalid_surface_stroke"
    );
}
#[test]
fn native_examples_and_invalid_segments() {
    let dir = fixture("native-stroke");
    for text in [
        include_str!("../examples/surface/groove.json"),
        include_str!("../examples/surface/paint-wear.json"),
        include_str!("../examples/surface/weld.json"),
    ] {
        fs::write(dir.join("plate.json"), text).unwrap();
        command(&dir, &["inspect", "plate.json"], true);
    }
    for (k, v) in [
        ("vertices", json!([2, 6, 82])),
        ("barycentric", json!([[1, 0, 0], [0, 1, 1]])),
    ] {
        let mut p = project();
        p["materials"][0]["graph"]["nodes"]["line"]["segments"][0][k] = v;
        store(&dir, "plate.json", &p);
        assert_eq!(
            command(&dir, &["inspect", "plate.json"], false)["error"]["code"],
            "invalid_surface_stroke"
        );
    }
}
#[cfg(feature = "hardware-tests")]
#[path = "exact/compare.rs"]
mod exact;
#[cfg(feature = "hardware-tests")]
mod gpu {
    use super::*;
    use exact::Measure;
    fn bake(dir: &Path, v: &Value) -> Value {
        store(dir, "groove.json", v);
        command(dir, &["bake", "groove.json", "--adapter", "hardware"], true);
        let manifest = load(dir, "groove.maps/manifest.json");
        assert_eq!(manifest["adapter"]["actual"], "hardware");
        println!("{} {}", manifest["adapter"], manifest["covered_texels"]);
        manifest
    }
    fn png(dir: &Path, name: &str) -> (usize, Vec<u8>) {
        let mut rd = png::Decoder::new(std::io::BufReader::new(
            fs::File::open(dir.join(name)).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut data = vec![0; rd.output_buffer_size().unwrap()];
        let out = rd.next_frame(&mut data).unwrap();
        (out.width as usize, data)
    }
    #[test]
    fn hardware_stroke_and_review() {
        let dir = fixture("surface-hardware");
        let mut v = project();
        let mut review: Vec<Value> =
            serde_json::from_str(include_str!("../examples/surface/review.json")).unwrap();
        for side in [2048, 4096] {
            v["bake"]["resolution"] = json!(side);
            let mut control = v.clone();
            control["materials"][0]["graph"]=serde_json::from_str(r#"{"nodes":{"constant":{"op":"scalar","value":0.12}},"outputs":{"metallic":"constant"}}"#).unwrap();
            bake(&dir, &control);
            let (_, baseline) = png(&dir, "groove.maps/orm.png");
            let m = bake(&dir, &v);
            let s = &m["statistics"]["seams"];
            assert!(s["samples"].as_u64().unwrap() > 0);
            assert_eq!(s["samples"], s["reload"]["samples"]);
            assert_eq!(s["metallic"]["max"], s["reload"]["metallic"]["max"]);
            let inspect = command(&dir, &["inspect", "groove.json"], true);
            let uv = &inspect["parts"][0]["uv"];
            let (w, orm) = png(&dir, "groove.maps/orm.png");
            let (_, owners) = png(&dir, "groove.maps/owners.png");
            let mut widths = vec![];
            for island in uv["islands"].as_array().unwrap() {
                let [x, y, a, b]: [usize; 4] =
                    serde_json::from_value(island["rect_px"].clone()).unwrap();
                let name = island["id"].as_str().unwrap();
                let front = matches!(name, "plate/uv0/4" | "plate/uv0/6");
                let mut span = 0;
                for i in x..x + a {
                    let mut count = 0;
                    for j in y..y + b {
                        let k = j * w + i;
                        if owners[4 * k] != 2 {
                            continue;
                        }
                        let value = orm[3 * k + 2];
                        if !front {
                            assert_eq!(value, baseline[3 * k + 2], "unexpected stroke on {name}")
                        }
                        if value >= 120 {
                            count += 1
                        }
                    }
                    span = span.max(count);
                }
                if front {
                    let density = uv["px_per_mm"].scaled(2);
                    assert!(
                        density >= span - 1 && density <= span + 1,
                        "{name} {span} {}",
                        uv["px_per_mm"]
                    );
                    widths.push(span);
                }
            }
            assert_eq!(widths.len(), 2);
            println!(
                "side={side} widths={widths:?}, px/mm={}, seam={}",
                uv["px_per_mm"], s["samples"]
            );
            store(
                &dir,
                &format!("plate-{side}.json"),
                &json!({"width_texels":widths,"density":uv["px_per_mm"],"manifest":m}),
            );
            assert!(
                s["metallic"]["max"].scaled(10) < 2,
                "discontinuity on mirrored island {}",
                s["metallic"]["max"]
            );
            command(
                &dir,
                &["export", "groove.json", "-o", &format!("plate-{side}.mgb")],
                true,
            );
            run(
                &dir,
                &[
                    json!({"op":"open","path":format!("plate-{side}.mgb")}),
                    json!({"op":"query","key":{"node":0,"primitive":0}}),
                ],
                true,
            );
            let cached = bake(&dir, &v);
            assert_eq!(cached["reused_atlases"], json!(["main"]));
            assert_eq!(m["maps"], cached["maps"]);
            if side == 2048 {
                run(&dir, &review, true);
                let first = load(&dir, "channels/review.json");
                assert!(
                    first["parts"]["plate"]["metallic"]["samples"]
                        .as_u64()
                        .unwrap()
                        > 0
                );
                let mut shifted = v.clone();
                let path = &mut shifted["materials"][0]["graph"]["nodes"]["line"];
                path["segments"]=serde_json::from_str(r#"[{"vertices":[2,6,7],"barycentric":[[0.5,0.45,0.05],[0.5,0,0.5]]},{"vertices":[2,7,3],"barycentric":[[0.5,0.5,0],[0.15,0.5,0.35]]}]"#).unwrap();
                let next = bake(&dir, &shifted);
                assert_eq!(next["reused_atlases"], json!([]));
                assert_ne!(next["maps"]["orm"], m["maps"]["orm"]);
                review[3]["directory"] = json!("shifted");
                review[3]["truth"] = json!({"metallic":"channels/metallic.png"});
                run(&dir, &review, true);
                let second = load(&dir, "shifted/review.json");
                let dx = &second["parts"]["plate"]["metallic"]["error"]["shift_px"][0];
                assert!(dx.scaled(1) >= 9 && dx.scaled(1) <= 11, "{dx}");
                assert_eq!(
                    fs::read(dir.join("channels/part_id.png")).unwrap(),
                    fs::read(dir.join("shifted/part_id.png")).unwrap()
                );
            }
        }
    }
    #[test]
    fn hardware_curved_mirror_and_local_cache() {
        let dir = fixture("curved");
        let mut doc = project();
        doc["bake"]["resolution"] = json!(512);
        doc["bake"]["atlas_resolutions"] = json!({"control":256});
        doc["bake"]["split_uv"] = json!({"plate":[{"faces":[0,1],"mirror_u":true}]});
        doc["parts"][0]["shape"] = serde_json::from_str(
            r#"{"type":"cylinder","radius":0.04,"height":0.06,"segments":32}"#,
        )
        .unwrap();
        doc["materials"][0]["graph"]["nodes"]["line"]["segments"] = serde_json::from_str(
            r#"[{"vertices":[0,32,33],"barycentric":[[0.8,0.2,0],[0.2,0.8,0]]}]"#,
        )
        .unwrap();
        doc["materials"].as_array_mut().unwrap().push(serde_json::from_str(r#"{"id":"check","atlas":"control","color":[90,80,70],"roughness":0.3,"self_ao_only":true,"graph":{"nodes":{"c":{"op":"color","srgb":[45,89,120]}},"outputs":{"base_color":"c"}}}"#).unwrap());
        doc["parts"].as_array_mut().unwrap().push(serde_json::from_str(r#"{"part_id":"control","material":"check","translate":[0.2,0,0],"shape":{"type":"box","size":[0.1,0.06,0.001]}}"#).unwrap());
        for side in [2048, 4096] {
            doc["bake"]["resolution"] = json!(side);
            let first = bake(&dir, &doc);
            store(&dir, &format!("curve-{side}.json"), &first);
            assert!(first["statistics"]["seams"]["samples"].as_u64().unwrap() > 0);
        }
        doc["bake"]["resolution"] = json!(512);
        let first = bake(&dir, &doc);
        assert!(first["statistics"]["seams"]["samples"].as_u64().unwrap() > 0);
        doc["materials"][0]["graph"]["nodes"]["line"]["radius_mm"] = json!(2);
        let second = bake(&dir, &doc);
        store(
            &dir,
            "curved-report.json",
            &json!({"before":first,"after":second}),
        );
        assert_eq!(second["reused_atlases"], json!(["control"]));
        assert_ne!(first["maps"]["orm"], second["maps"]["orm"]);
        assert_eq!(
            first["atlases"]["control"]["maps"],
            second["atlases"]["control"]["maps"]
        );
    }
    #[test]
    fn hardware_mirrored_seam_channels() {
        let dir = fixture("jumps");
        let mut doc = project();
        doc["bake"]["resolution"] = json!(512);
        doc["materials"][0]["graph"]=serde_json::from_str(r#"{"nodes":{
            "pos":{"op":"local_mm"},"x":{"op":"component","input":"pos","axis":"x"},"y":{"op":"component","input":"pos","axis":"y"},
            "ratio":{"op":"scalar","value":0.6},"rise":{"op":"multiply","a":"ratio","b":"x"},
            "side":{"op":"add","a":"y","b":"rise"},"t":{"op":"smooth","input":"side","range":[-0.00001,0.00001]},
            "a":{"op":"scalar","value":0.2},"b":{"op":"scalar","value":0.8},"r":{"op":"mix","a":"a","b":"b","mask":"t"},
            "n":{"op":"vector","value":[0,0,1]},"m":{"op":"vector","value":[0.5,0,0.8660254]},
            "v":{"op":"mix","a":"n","b":"m","mask":"t"},"c":{"op":"color","srgb":[54,73,80]}
        },"outputs":{"normal":"v","roughness":"r","metallic":"t","ao":"t","base_color":"c"}}"#).unwrap();
        let m = bake(&dir, &doc);
        let s = &m["statistics"]["seams"];
        store(&dir, "jump-report.json", s);
        assert!(
            s["roughness"]["max"].scaled(255) >= 151 && s["roughness"]["max"].scaled(255) <= 155
        );
        assert!(s["normal_deg"]["max"].scaled(1) >= 29 && s["normal_deg"]["max"].scaled(1) <= 31);
        for k in ["ao", "metallic"] {
            assert_eq!(s[k]["max"].scaled(1), 1)
        }
        assert_eq!(s["base_color"]["max"].scaled(1), 0);
        doc["materials"][0]["graph"]["nodes"]["m"]["value"] = json!([0, 0, 1]);
        let same = bake(&dir, &doc);
        store(&dir, "mirror-report.json", &same["statistics"]["seams"]);
        assert!(same["statistics"]["seams"]["normal_deg"]["max"].scaled(1) < 1);
        doc["bake"]["material_boundaries"] = json!({"plate":[[2,7]]});
        let excluded = bake(&dir, &doc);
        assert_eq!(excluded["statistics"]["seams"]["status"], "unmeasured");
    }

    #[test]
    fn hardware_rotated_print_scale() {
        let dir = fixture("orientation");
        for (name, src) in [
            (
                "oblique.json",
                include_str!("../examples/surface/oblique.json"),
            ),
            (
                "vertical.json",
                include_str!("../examples/surface/vertical.json"),
            ),
        ] {
            fs::write(dir.join(name), src).unwrap();
            let result = command(&dir, &["bake", name, "--adapter", "hardware"], true);
            assert_eq!(result["adapter"]["actual"], "hardware");
        }
        let commands: Vec<Value> =
            serde_json::from_str(include_str!("../examples/surface/review-angles.json")).unwrap();
        run(&dir, &commands, true);
        let base = load(&dir, "oblique/review.json");
        let rotated = load(&dir, "vertical/review.json");
        let a = &base["parts"]["plate"]["base_color"]["footprint"];
        let row = &rotated["parts"]["plate"]["base_color"];
        let b = &row["footprint"];
        assert_eq!(rotated["adapter"]["actual"], "hardware");
        assert_eq!(base["parts"]["plate"]["base_color"]["error"], "unmeasured");
        for (result, angle, pitch) in [(a, 37, 20), (b, 90, 24)] {
            assert_eq!(result["components"], 5, "{result}");
            assert!(
                result["axis_deg"].scaled(1) > angle - 1
                    && result["axis_deg"].scaled(1) < angle + 1,
                "{result}"
            );
            assert!(
                result["median_width_px"].scaled(1) >= 7
                    && result["median_width_px"].scaled(1) <= 9,
                "{result}"
            );
            assert!(
                result["median_pitch_px"].scaled(1) >= pitch - 1
                    && result["median_pitch_px"].scaled(1) <= pitch + 1,
                "{result}"
            );
        }
        let err = &row["error"];
        let ratio = &err["pattern"]["period_ratio"];
        assert!(
            ratio.scaled(100) >= 115 && ratio.scaled(100) <= 125,
            "{err}"
        );
        for (i, expected) in [(0, 10), (1, 4)] {
            let value = &err["shift_px"][i];
            assert!(
                value.scaled(2) >= 2 * expected - 1 && value.scaled(2) <= 2 * expected + 1,
                "{err}"
            );
        }
        assert_eq!(
            fs::read(dir.join("vertical/part_id.png")).unwrap(),
            fs::read(dir.join("oblique/part_id.png")).unwrap()
        );
    }
    #[test]
    fn hardware_rotated_lattice() {
        let dir = fixture("lattice");
        fs::write(
            dir.join("dots.json"),
            include_bytes!("../examples/surface/dots.json"),
        )
        .unwrap();
        let result = command(&dir, &["bake", "dots.json", "--adapter", "hardware"], true);
        assert_eq!(result["adapter"]["actual"], "hardware");
        let mut commands: Vec<Value> =
            serde_json::from_str(include_str!("../examples/surface/review.json")).unwrap();
        commands[0]["path"] = json!("dots.json");
        commands[3]["pattern_colors"] =
            json!({"base_color":{"background_rgb":[40,38,30],"ink_rgb":[40,198,205]}});
        run(&dir, &commands, true);
        let r = load(&dir, "channels/review.json");
        let pattern = &r["parts"]["plate"]["base_color"]["footprint"];
        assert_eq!(pattern["axis_source"], "lattice", "{pattern}");
        assert!(pattern["axis_deg"].scaled(1) > 36 && pattern["axis_deg"].scaled(1) < 38);
        for direction in ["along", "across"] {
            let pitch = &pattern["profiles"][direction]["pitch_px"];
            assert!(pitch.scaled(1) >= 21 && pitch.scaled(1) <= 23, "{pattern}");
        }
    }
    #[test]
    fn hardware_right_angle_distance() {
        let dir = fixture("fold");
        let mut v = project();
        v["bake"]["resolution"] = json!(1024);
        v["parts"][0]["shape"]["size"] = serde_json::from_str("[0.02,0.02,0.02]").unwrap();
        v["materials"][0]["graph"]=serde_json::from_str(r#"{"nodes":{"ink":{"op":"surface_stroke","part":"plate","radius_mm":3,"hardness":0.5,"segments":[{"vertices":[2,6,7],"barycentric":[[0.75,0.2,0.05],[0.25,0.7,0.05]]}]}},"outputs":{"metallic":"ink"}}"#).unwrap();
        let m = bake(&dir, &v);
        let inspect = command(&dir, &["inspect", "groove.json"], true);
        let uv = &inspect["parts"][0]["uv"];
        let (w, orm) = png(&dir, "groove.maps/orm.png");
        let (_, owner) = png(&dir, "groove.maps/owners.png");
        let panel = uv["islands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "plate/uv0/3")
            .unwrap();
        let [x, y, a, b]: [usize; 4] = serde_json::from_value(panel["rect_px"].clone()).unwrap();
        // The atlas can rotate a square chart. Only the profile
        // perpendicular to the common edge crosses the stroke.
        let ink = |k: usize| i128::from(owner[4 * k] == 2 && orm[3 * k + 2] >= 128);
        let horizontal = (x..x + a).map(|u| ink((y + b / 2) * w + u)).sum::<i128>();
        let vertical = (y..y + b).map(|v| ink(v * w + x + a / 2)).sum::<i128>();
        assert_eq!(horizontal.min(vertical), 0);
        let width = horizontal.max(vertical);
        let density = &uv["px_per_mm"];
        store(
            &dir,
            "fold.json",
            &json!({"expected_mm":2,"radius_mm":3,"distance_to_hinge_mm":1,"uv_profiles":[horizontal,vertical],"width_texels":width,"density":density,"shader":m["statistics"]["compute"]}),
        );
        assert!(
            density.scaled(2) >= width - 1 && density.scaled(2) <= width + 1,
            "{width} texels at {density} px/mm"
        );
    }
    #[test]
    fn hardware_linear_master_4096() {
        let dir = fixture("master4k");
        fs::write(
            dir.join("linear-4k.json"),
            include_bytes!("../examples/surface/linear-4k.json"),
        )
        .unwrap();
        let cmd = ["bake", "linear-4k.json", "--adapter", "hardware"];
        let result = command(&dir, &cmd, true);
        store(&dir, "master.json", &result);
        assert_eq!(result["adapter"]["actual"], "hardware");
        assert_eq!(result["resolution"], 4096);
        let stats = &result["statistics"];
        assert!(stats["covered_texels"].as_u64().unwrap() > 0);
        assert_eq!(stats["seams"]["domain"], "gpu_linear");
        assert_eq!(stats["seams"]["reload"]["domain"], "linear_reload");
        for c in [
            "base_color",
            "normal_deg",
            "roughness",
            "metallic",
            "ao",
            "height_mm",
        ] {
            assert!(stats["seams"][c]["samples"].as_u64().unwrap() > 0);
            assert_eq!(stats["seams"][c], stats["seams"]["reload"][c], "{c}");
        }
        for c in ["base_color", "normal", "orm", "height_mm"] {
            assert_eq!(result["maps"][c]["sample"], "float32");
            assert_eq!(result["maps"][c]["max_error_q32"], 0);
        }
        for (k, f) in stats["readback"].as_object().unwrap() {
            let bytes = fs::metadata(dir.join("linear-4k.maps").join(f.as_str().unwrap()))
                .unwrap()
                .len();
            assert_eq!(bytes, 4096 * 4096 * if k == "coverage" { 4 } else { 16 });
        }
        // Float32 transfer words are monotonically ordered for nonnegative
        // metallic values. The analytic half-height is (0.12+0.82)/2.
        let input = |name: &str| {
            fs::read(
                dir.join("linear-4k.maps")
                    .join(stats["readback"][name].as_str().unwrap()),
            )
            .unwrap()
        };
        let raw = input("orm");
        let coverage = input("coverage");
        let inspect = command(&dir, &["inspect", "linear-4k.json"], true);
        let uv = &inspect["parts"][0]["uv"];
        let mut widths = vec![];
        let mut back = None;
        let mut tested = 0usize;
        for island in uv["islands"].as_array().unwrap() {
            let [x, y, a, b]: [usize; 4] =
                serde_json::from_value(island["rect_px"].clone()).unwrap();
            let front = matches!(
                island["id"].as_str().unwrap(),
                "plate/uv0/4" | "plate/uv0/6"
            );
            let mut width = 0i128;
            for u in x..x + a {
                let mut count = 0i128;
                for v in y..y + b {
                    let k = v * 4096 + u;
                    if coverage[k * 4 + 3] >> 4 == 0 {
                        continue;
                    }
                    tested += 1;
                    let code = u32::from_le_bytes(raw[16 * k + 8..16 * k + 12].try_into().unwrap());
                    if front {
                        count += i128::from(code >= 0x3ef0a3d7)
                    } else {
                        assert_eq!(code, *back.get_or_insert(code))
                    }
                }
                width = width.max(count);
            }
            if front {
                let expected = uv["px_per_mm"].scaled(2);
                assert!(expected >= width - 1 && expected <= width + 1);
                widths.push(width);
            }
        }
        assert_eq!(widths.len(), 2);
        assert!(back.unwrap().abs_diff(0x3df5c28f) <= 1);
        assert_eq!(stats["covered_texels"], tested);
        store(
            &dir,
            "width.json",
            &json!({"texels":tested,"density":uv["px_per_mm"],"width_texels":widths,"nonfront_metallic_word":back}),
        );
        drop(raw);
        drop(coverage);
        // Evidence must always re-dispatch. Ordinary cacheability is
        // tested on a separate revision without changing the master.
        assert_eq!(result["reused_atlases"], json!([]));
        let repeated = command(&dir, &cmd, true);
        store(&dir, "repeated.json", &repeated);
        assert_eq!(repeated["reused_atlases"], json!([]));
        assert_eq!(stats["readback"], repeated["statistics"]["readback"]);
        assert_eq!(result["maps"], repeated["maps"]);
        let export = command(
            &dir,
            &["export", "linear-4k.json", "-o", "linear-4k.mgb"],
            true,
        );
        store(&dir, "export.json", &export);
        let commands: Vec<Value> =
            serde_json::from_str(include_str!("../examples/surface/review-master.json")).unwrap();
        run(&dir, &commands, true);
        for p in [
            "part_id",
            "base_color",
            "tangent_normal",
            "roughness",
            "metallic",
            "ao",
            "shaded",
        ] {
            let a = fs::read(dir.join(format!("disk/{p}.png"))).unwrap();
            let b = fs::read(dir.join(format!("embedded/{p}.png"))).unwrap();
            assert!(a == b, "{p} differs after MGB reload");
        }
        let report = load(&dir, "embedded/review.json");
        assert_eq!(report["adapter"]["actual"], "hardware");
        assert!(
            report["parts"]["plate"]["shaded"]["samples"]
                .as_u64()
                .unwrap()
                > 0
        );

        let mut ordinary = load(&dir, "linear-4k.json");
        ordinary["bake"]["precision"]["evidence"] = json!(false);
        store(&dir, "ordinary.json", &ordinary);
        let cache_cmd = ["bake", "ordinary.json", "--adapter", "hardware"];
        let cold = command(&dir, &cache_cmd, true);
        store(&dir, "ordinary-cold.json", &cold);
        let hit = command(&dir, &cache_cmd, true);
        store(&dir, "ordinary-hit.json", &hit);
        assert_eq!(cold["reused_atlases"], json!([]));
        assert_eq!(hit["reused_atlases"], json!(["main"]));
        for (name, m) in result["maps"].as_object().unwrap() {
            assert_eq!(m["fingerprint"], cold["maps"][name]["fingerprint"]);
            assert_eq!(m["fingerprint"], hit["maps"][name]["fingerprint"]);
        }
    }
}

#[cfg(feature = "hardware-tests")]
#[test]
fn hardware_fragmented_faint_print() {
    use exact::Measure;
    let dir = fixture("faint");
    let mut doc: Value =
        serde_json::from_str(include_str!("../examples/surface/vertical.json")).unwrap();
    let nodes = &mut doc["materials"][0]["graph"]["nodes"];
    nodes["ink"]["srgb"] = json!([125, 136, 138]);
    nodes["paper"]["srgb"] = json!([124, 136, 138]);
    doc["materials"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"screen","color":[24,30,38]}));
    // Two narrow openings, each containing only two complete marks. All
    // occlusion is real geometry rendered by the same locked camera.
    let screens:Value=serde_json::from_str(r#"[
    {"part_id":"north","material":"screen","translate":[0,0.018,0.005],"shape":{"type":"box","size":[0.1,0.024,0.002]}},
    {"part_id":"south","material":"screen","translate":[0,-0.020,0.005],"shape":{"type":"box","size":[0.1,0.020,0.002]}},
    {"part_id":"bar","material":"screen","translate":[0.005,0,0.008],"shape":{"type":"box","size":[0.012,0.06,0.002]}},
    {"part_id":"east","material":"screen","translate":[0.0425,0,0.008],"shape":{"type":"box","size":[0.015,0.06,0.002]}},
    {"part_id":"west","material":"screen","translate":[-0.038,0,0.008],"shape":{"type":"box","size":[0.024,0.06,0.002]}}
    ]"#).unwrap();
    doc["parts"]
        .as_array_mut()
        .unwrap()
        .extend_from_slice(screens.as_array().unwrap());
    let mut job: Vec<Value> =
        serde_json::from_str(include_str!("../examples/surface/review-angles.json")).unwrap();
    job.truncate(4);
    for (name, count) in [("faint", 5), ("pair", 2)] {
        doc["materials"][0]["graph"]["nodes"]["marks"]["count"] = json!([1, count]);
        if count == 2 {
            doc["materials"][0]["graph"]["nodes"]["frame"]["origin"] = json!([-13, -2, 0]);
        }
        store(&dir, "print.json", &doc);
        let r = command(&dir, &["bake", "print.json", "--adapter", "hardware"], true);
        assert_eq!(r["adapter"]["actual"], "hardware");
        job[0]["path"] = json!("print.json");
        job[3]["directory"] = json!(name);
        run(&dir, &job, true);
        let report = load(&dir, &format!("{name}/review.json"));
        let plate = &report["parts"]["plate"]["base_color"];
        println!("{dir:?} {} {plate}", report["adapter"]);
        assert_eq!(report["adapter"]["actual"], "hardware");
        assert!(plate["samples"].as_u64().unwrap() < 6000);
        let f = &plate["footprint"];
        if count == 5 {
            assert_eq!(f["contrast_squared_rgb8"], 1);
            assert_eq!(f["axis_deg"].scaled(1), 90);
            assert_eq!(f["median_width_px"].scaled(1), 8);
            assert_eq!(f["median_pitch_px"].scaled(1), 24);
            assert_eq!(f["profiles"]["across"]["pooled_visible_pairs"], true);
        } else {
            assert!(f["median_pitch_px"].is_null());
        }
    }
}
