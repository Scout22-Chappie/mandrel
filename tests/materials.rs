//! Dynamic hybrid fixtures. No installed models or external programs.
mod exact;
use exact::decimal;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
// Compare the reported decimal to an exact rational without first rounding
// the threshold or the measurement to the host's numeric format.
fn compare(v: &Value, n: i64, d: u32) -> std::cmp::Ordering {
    use num_bigint::BigInt;
    let text = v.as_number().unwrap().to_string();
    let (dec, exponent) = text
        .split_once(['e', 'E'])
        .map_or((text.as_str(), 0), |(a, b)| (a, b.parse::<i32>().unwrap()));
    let (whole, frac) = dec.split_once('.').unwrap_or((dec, ""));
    let raw = format!("{whole}{frac}").parse::<BigInt>().unwrap();
    let scale = frac.len() as i32 - exponent;
    (raw * d * BigInt::from(10).pow((-scale).max(0) as u32))
        .cmp(&(BigInt::from(n) * BigInt::from(10).pow(scale.max(0) as u32)))
}
fn dir(name: &str) -> PathBuf {
    let d = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/materials")
        .join(std::process::id().to_string())
        .join(name);
    fs::create_dir_all(&d).unwrap();
    d
}
fn cli(d: &Path, args: &[&str], ok: bool) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(d)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        o.status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(if ok { &o.stdout } else { &o.stderr }).unwrap()
}
struct Rpc(Child, BufReader<std::process::ChildStdout>);
impl Rpc {
    fn request(&mut self, method: &str, p: Value) -> Value {
        writeln!(
            self.0.stdin.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0","id":9,"method":method,"params":p})
        )
        .unwrap();
        let mut line = String::new();
        self.1.read_line(&mut line).unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["id"], 9);
        v["result"].clone()
    }
    fn call(&mut self, name: &str, a: Value, ok: bool) -> Value {
        let v = self.request("tools/call", json!({"name":name,"arguments":a}));
        assert_eq!(v["isError"], !ok, "{name}: {}", v["structuredContent"]);
        v["structuredContent"].clone()
    }
}
fn project() -> Value {
    json!({"materials":[
 {"id":"surface","atlas":"sheet","self_ao_only":true,"color":[90,80,70],"roughness":decimal(6,1),
 "graph":{"nodes":{"p":{"op":"local_mm"},"noise":{"op":"noise","coord":"p","period":8,"seed":11},"color":{"op":"gradient","input":"noise","stops":[[0,[20,25,35]],[1,[205,143,66]]]}},"outputs":{"base_color":"color"}}},
 {"id":"ink","atlas":"print","self_ao_only":true,"color":[50,60,70],"roughness":decimal(2,1),"metallic":decimal(81,2),
 "graph":{"nodes":{"ink":{"op":"color","srgb":[20,130,170]},"a":{"op":"scalar","value":decimal(65,2)}},"outputs":{"base_color":"ink","opacity":"a","emissive":"ink"}}}],
 "bake":{"resolution":256,"seed":12,"ao_samples":1,"ao_radius":decimal(2,2),"edge_width":decimal(1,3)},
 "templates":{"panel":[{"part_id":"plate","shape":{"type":"box","size":[decimal(8,2),decimal(9,2),decimal(2,2)],"bevel":{"radius":decimal(6,3),"segments":5}},"material":"surface"}]},
 "instances":[{"id":"left","template":"panel","share_mesh":true},{"id":"right","template":"panel","share_mesh":true,"translate":[decimal(1,1),0,0]}],
 "parts":[{"part_id":"tag","material":"ink","translate":[0,decimal(12,2),0],"shape":{"type":"box","size":[decimal(8,2),decimal(9,2),decimal(2,2)]}}]})
}
fn write(d: &Path, v: &Value) {
    fs::write(d.join("art.json"), v.to_string()).unwrap()
}
#[test]
fn invalid_graphs_and_formal_evidence() {
    let d = dir("negative");
    for (v, code) in [
        (json!({"op":"invert","input":"color"}), "graph_cycle"),
        (json!({"op":"scalar","value":1}), "graph_type"),
        (json!({"op":"luma","input":"unknown"}), "missing_node"),
        (
            json!({"op":"wave","input":"noise","period":0}),
            "invalid_graph",
        ),
    ] {
        let mut doc = project();
        doc["materials"][0]["graph"]["nodes"]["color"] = v;
        write(&d, &doc);
        let e = cli(&d, &["inspect", "art.json"], false);
        assert_eq!(e["error"]["code"], code, "{e}");
    }
    let mut doc = project();
    doc["grade"] = json!("production");
    doc["templates"]["panel"][0]["shape"]["bevel"]["segments"] = json!(12);
    doc["parts"][0]["shape"] = doc["templates"]["panel"][0]["shape"].clone();
    doc["bake"]["resolution"] = json!(1024);
    write(&d, &doc);
    let e = cli(&d, &["check", "art.json"], false);
    assert_eq!(e["error"]["code"], "perfunctory_materials", "{e}");
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("unstructured")
    );
    doc["templates"]["panel"][0]["shape"] = json!({"type":"heightfield","size":[1,1],"thickness":decimal(1,2),"amplitude":decimal(1,2),"samples":vec![vec![0;100];100]});
    doc["parts"] = json!([]);
    write(&d, &doc);
    let e = cli(&d, &["check", "art.json"], false);
    assert_eq!(e["error"]["code"], "perfunctory_geometry", "{e}");
}
#[test]
fn stdio_definition_instance_and_transaction() {
    let d = dir("session");
    write(&d, &project());
    let mut child = Command::new(env!("CARGO_BIN_EXE_mandrel"))
        .current_dir(&d)
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let out = child.stdout.take().unwrap();
    let mut rpc = Rpc(child, BufReader::new(out));
    rpc.request("initialize", json!({}));
    let start = rpc.call("load", json!({"path":"art.json"}), true);
    rpc.call("checkpoint", json!({"name":"before"}), true);
    rpc.call(
        "material_edit",
        json!({"material":"ink","node":"a","value":{"op":"invert","input":"a"}}),
        false,
    );
    let graph = |r: &mut Rpc| {
        r.call("material_graph", json!({"material":"ink"}), true)["material"]["graph"]["nodes"]["a"]
            ["value"]
            .clone()
    };
    assert!(compare(&graph(&mut rpc), 65, 100).is_eq());
    rpc.call(
        "material_edit",
        json!({"material":"ink","node":"a","value":{"op":"scalar","value":decimal(25,2)}}),
        true,
    );
    assert!(compare(&graph(&mut rpc), 1, 4).is_eq());
    rpc.call("undo", json!({}), true);
    let changed=rpc.call("scene_edit",json!({"scope":"template","template":"panel","id":"plate","field":"translate","value":[0,decimal(1,2),0]}),true);
    for i in [1, 2] {
        assert_ne!(
            changed["parts"][i]["world_matrix"],
            start["parts"][i]["world_matrix"]
        );
    }
    let placed = rpc.call(
        "scene_edit",
        json!({"scope":"instance","id":"right","translate":[decimal(18,2),0,0]}),
        true,
    );
    assert_eq!(
        changed["parts"][1]["world_matrix"],
        placed["parts"][1]["world_matrix"]
    );
    assert_ne!(
        changed["parts"][2]["world_matrix"],
        placed["parts"][2]["world_matrix"]
    );
    let one = rpc.call(
        "scene_edit",
        json!({"scope":"instance","id":"right","slot":"surface","material":"ink"}),
        true,
    );
    assert_eq!(one["parts"][1]["material"], "surface");
    assert_eq!(one["parts"][2]["material"], "ink");
    rpc.call("save", json!({"path":"edited.json"}), true);
    let undo = rpc.call("undo", json!({"name":"before"}), true);
    assert_eq!(undo["parts"], start["parts"]);
    assert_eq!(
        rpc.call("load", json!({"path":"edited.json"}), true)["parts"],
        one["parts"]
    );
    drop(rpc.0.stdin.take());
    assert!(rpc.0.wait().unwrap().success());
}
#[test]
fn hardware_paint_alpha_and_cache() {
    let adapter = "hardware";
    let d = dir(&format!("render-{adapter}"));
    fs::write(
        d.join("tile.rhai"),
        "let a=[]; for i in 0..256 {a.push([(i%16)/16.0,0.2,0.4]);} #{width:16,height:16,linear:a}",
    )
    .unwrap();
    cli(&d, &["swatch", "tile.rhai", "-o", "tile.png"], true);
    assert_eq!(fs::read(d.join("tile.png")).unwrap()[24], 16);
    let mut v = project();
    v["materials"][0]["graph"] = json!({"nodes":{"p":{"op":"local_mm"},"src":{"op":"image","path":"tile.png","delight":true,"quilt":{"size":32,"patch":8,"seed":7}},"base":{"op":"sample","image":"src","coord":"p","period":60,"triplanar":true},"stroke":{"op":"stroke","coord":"p","points":[[-30,0,10],[0,30,10],[0,-30,10],[30,0,10]],"radius":5,"hardness":decimal(8,1),"cubic":true},"ink":{"op":"color","srgb":[243,42,13]},"height":{"op":"scalar","value":decimal(25,2)}},"outputs":{"base_color":"base"},"layers":[{"id":"paint","mask":"stroke","blend":"mix","channels":{"base_color":"ink","height_mm":"height"}}]});
    let bake = |v: &Value| {
        write(&d, v);
        cli(&d, &["bake", "art.json", "--adapter", adapter], true)
    };
    let a = bake(&v);
    let bytes = fs::read(d.join("art.maps/manifest.json")).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    fn integers(v: &Value) {
        match v {
            Value::Number(n) => assert!(n.is_u64() || n.is_i64()),
            Value::Array(entries) => entries.iter().for_each(integers),
            Value::Object(fields) => fields.values().for_each(integers),
            _ => {}
        }
    }
    integers(&saved);
    assert!(saved["settings"]["ao_radius"]["$q128"].is_string());
    v["instances"][1]["translate"] = json!([decimal(17, 2), 0, 0]);
    let b = bake(&v);
    assert_eq!(a["key"], b["key"]);
    assert_eq!(b["reused_atlases"].as_array().unwrap().len(), 2);
    v["materials"][1]["graph"]["nodes"]["a"]["value"] = json!(decimal(38, 2));
    let c = bake(&v);
    assert_eq!(c["reused_atlases"], json!(["sheet"]));
    assert_ne!(
        a["atlases"]["print"]["maps"]["base_color"],
        c["atlases"]["print"]["maps"]["base_color"]
    );
    cli(
        &d,
        &[
            "render",
            "art.json",
            "--adapter",
            adapter,
            "--size",
            "128",
            "-o",
            "frame.png",
        ],
        true,
    );
    cli(&d, &["export", "art.json", "-o", "asset.mgb"], true);
    let bytes = fs::read(d.join("asset.mgb")).unwrap();
    assert_eq!(&bytes[..4], b"MGB\0");
    let doc: Value = serde_json::from_slice(
        &bytes[20..20 + u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize],
    )
    .unwrap();
    integers(&doc);
    assert!(
        doc["materials"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["alphaMode"] == "BLEND" && m["emissiveTexture"].is_object())
    );
}
#[test]
fn marked_views_contours_holdout_and_projection() {
    let d = dir("photo");
    let mut src = project();
    // Actual hardware projection source. No test image included in the checkout.
    src["materials"] = json!([{"id":"ochre","color":[166,103,63]}]);
    src["parts"] = json!([{"part_id":"source","material":"ochre","shape":{"type":"box","size":[decimal(12,2),decimal(12,2),decimal(5,2)]}}]);
    for k in ["instances", "templates", "bake"] {
        src.as_object_mut().unwrap().remove(k);
    }
    src["studio_yaw_deg"] = json!(15);
    write(&d, &src);
    cli(
        &d,
        &[
            "render",
            "art.json",
            "--view",
            "front",
            "--size",
            "128",
            "--adapter",
            "hardware",
            "-o",
            "marked.png",
        ],
        true,
    );
    let camera = json!({"target_mm":[0,0,0],"principal_px":[64,64],"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"calibrated":true,"lens":{"kind":"ortho","px_per_mm":1}});
    let mut side = camera.clone();
    side["yaw_deg"] = json!(90);
    let mut job = json!({"part_id":"source","vertices":{"tip":0,"far":5},"metric_scale_known":true,"radius_mm":20,"prior_px_per_mm":decimal(1,2),"max_offset_mm":15,
      "views":[{"id":"a","image":"marked.png","camera":camera,"marks":{"tip":{"pixel":[54,74],"weight":1},"far":null}},
        {"id":"b","image":"marked.png","camera":side,"marks":{"tip":{"pixel":[51,74],"normal":[1,0],"weight":1}}},
        {"id":"c","image":"marked.png","holdout":true,"camera":side,"marks":{"tip":{"pixel":[51,74],"weight":1}}}]});
    let cage = json!({"positions":[[decimal(-2,2),decimal(-2,2),decimal(2,2)],[decimal(2,2),decimal(-2,2),decimal(2,2)],[decimal(2,2),decimal(2,2),decimal(2,2)],[decimal(-2,2),decimal(2,2),decimal(2,2)],[decimal(-2,2),decimal(-2,2),decimal(-2,2)],[decimal(2,2),decimal(-2,2),decimal(-2,2)],[decimal(2,2),decimal(2,2),decimal(-2,2)],[decimal(-2,2),decimal(2,2),decimal(-2,2)]],
    "faces":[[0,[0,1,2,3]],[1,[7,6,5,4]],[2,[1,5,6,2]],[3,[4,5,1,0]],[4,[3,2,6,7]],[5,[0,3,7,4]]],"levels":2});
    src["parts"][0]["shape"] = json!({"type":"subdiv","cage":cage});
    write(&d, &src);
    let run = |v: &Value, ok| {
        fs::write(d.join("input.json"), v.to_string()).unwrap();
        cli(&d, &["fit", "art.json", "input.json", "-o", "fit.json"], ok)
    };
    let joint = run(&job, true);
    assert_eq!(joint["landmarks"]["tip"]["full_rank"], true);
    assert!(compare(&joint["observations"]["c"]["rms_px"], 2, 1000).is_lt());
    job["views"][1]["holdout"] = json!(true);
    let mono = run(&job, true);
    assert_eq!(mono["landmarks"]["tip"]["full_rank"], false);
    assert!(compare(&mono["observations"]["c"]["rms_px"], 1, 10).is_gt());
    let saved = fs::read(d.join("fit.json")).unwrap();
    job["views"][0]["marks"]["tip"]["pixel"] = json!([130, 8]);
    assert_eq!(run(&job, false)["error"]["code"], "invalid_fit");
    assert_eq!(saved, fs::read(d.join("fit.json")).unwrap());
    src["bake"] = project()["bake"].clone();
    src["materials"][0]["graph"] = json!({"nodes":{"base":{"op":"color","srgb":[10,20,30]},"ref":{"op":"image","path":"marked.png","delight":true},"projected":{"op":"photo_blend","base":"base","views":[{"image":"ref","camera":camera,"gain":[1,1,1],"weight":1}]}},"outputs":{"base_color":"projected"}});
    write(&d, &src);
    let m = cli(&d, &["bake", "art.json", "--adapter", "hardware"], true);
    assert!(m["statistics"]["covered_texels"].as_u64().unwrap() > 1000);
    for (view, expected) in [("front", true), ("back", false)] {
        cli(
            &d,
            &[
                "render",
                "art.json",
                "--view",
                view,
                "--pass",
                "base_color",
                "--adapter",
                "hardware",
                "--size",
                "128",
                "-o",
                "frame.png",
            ],
            true,
        );
        let mut r = png::Decoder::new(std::io::BufReader::new(
            fs::File::open(d.join("frame.png")).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut bytes = vec![0; r.output_buffer_size().unwrap()];
        let info = r.next_frame(&mut bytes).unwrap();
        let i = (64 * 128 + 64) * info.color_type.samples();
        assert_eq!(
            bytes[i] > bytes[i + 2],
            expected,
            "{view} {:?}",
            &bytes[i..i + 3]
        );
    }
}
#[test]
fn rhai_graph_function_matches_embedded_project() {
    let d = dir("rhai");
    let shader = r#"
 fn relief(spacing){
    #{nodes:#{p:#{op:"local_mm"},x:#{op:"component",input:"p",axis:"x"},
      ribs:#{op:"wave",input:"x",period:spacing},
      h:#{op:"polynomial",input:"ribs",coefficients:[0,0.04,0.12]}},
      outputs:#{height_mm:"h"}}
 }
 part(#{part_id:"chip",material:"m",shape:#{type:"box",size:[0.2,0.12,0.04]}});
 #{materials:[#{id:"m",color:[13,24,35],graph:relief(6.5)}],
 bake:#{resolution:256,seed:9,ao_samples:1,ao_radius:0.02,edge_width:0.001}}
 "#;
    fs::write(d.join("tile.rhai"), shader).unwrap();
    let direct = cli(&d, &["inspect", "tile.rhai"], true);
    write(&d, &json!({"parts":[{"type":"script","path":"tile.rhai"}]}));
    let embedded = cli(&d, &["inspect", "art.json"], true);
    assert_eq!(direct["graphs"]["m"]["nodes"], 4);
    assert_eq!(direct["graphs"], embedded["graphs"]);
    assert_eq!(
        direct["sampling"]["parts"]["chip"]["bands"]["ribs"]["feature_mm"],
        decimal(65, 1)
    );
}

#[test]
fn spot_follows_the_emitting_part_and_preserves_unlit_pixels() {
    let d = dir("spot");
    let mut doc = json!({"studio_yaw_deg":12,
        "materials":[{"id":"paper","color":[128,116,92],"roughness":decimal(65,2)},
        {"id":"light","emissive":[255,204,120],"color":[230,220,210]}],
        "parts":[{"part_id":"target","material":"paper","shape":{"type":"box","size":[decimal(38,2),decimal(38,2),decimal(2,2)]}},
        {"part_id":"source","material":"light","shape":{"type":"box","size":[decimal(1,2),decimal(1,2),decimal(1,2)]},"translate":[0,decimal(6,2),decimal(18,2)],"rotate_deg":[90,0,0]}]});
    write(&d, &doc);
    let render = |spot: &str, ok| {
        let mut args = vec![
            "render",
            "art.json",
            "--adapter",
            "hardware",
            "--view",
            "macro",
            "--camera",
            "0,0,0,0,0",
            "--span",
            "0.4",
            "--size",
            "160",
            "-o",
            "frame.png",
        ];
        if !spot.is_empty() {
            args.extend(["--spot", spot])
        }
        cli(&d, &args, ok)
    };
    for (opt, code) in [
        ("source,40,15,1", "invalid_arguments"),
        ("source,5,25,NaN", "invalid_arguments"),
        ("none,4,30,1", "missing_part"),
        ("target,4,30,1", "invalid_fixture"),
    ] {
        assert_eq!(render(opt, false)["error"]["code"], code);
    }
    let read = || {
        let mut r = png::Decoder::new(BufReader::new(fs::File::open(d.join("frame.png")).unwrap()))
            .read_info()
            .unwrap();
        let mut b = vec![0; r.output_buffer_size().unwrap()];
        let stride = r.next_frame(&mut b).unwrap().color_type.samples();
        [88, 140].map(|x| b[(56 * 160 + x) * stride])
    };
    render("", true);
    let off = read();
    let report = render("source,8,24,0.12", true);
    let on = read();
    assert_eq!(report["lighting"]["spot"]["shadows"], false);
    assert!(on[0] > off[0] + 10, "{on:?} {off:?}");
    assert_eq!(on[1], off[1]);
    doc["parts"][1]["rotate_deg"] = json!([-90, 0, 0]);
    write(&d, &doc);
    render("source,8,24,0.12", true);
    assert_eq!(read(), off);
}

#[test]
fn saved_distributions_separate_paint_and_metal() {
    let d = dir("distributions");
    let mut v = project();
    v["grade"] = json!("production");
    v["templates"]["panel"][0]["shape"]["bevel"]["segments"] = json!(12);
    v["parts"][0]["shape"] = v["templates"]["panel"][0]["shape"].clone();
    for (i, metallic) in [decimal(0, 1), decimal(9, 1)].into_iter().enumerate() {
        let m = &mut v["materials"][i];
        m["atlas"] = json!("finish");
        m["metallic"] = json!(metallic);
        m["graph"] = json!({"nodes":{
            "p":{"op":"local_mm"},"x":{"op":"component","axis":"x","input":"p"},
            "ribs":{"op":"wave","input":"x","period":9},
            "ao":{"op":"curve","input":"ribs","points":[[0,decimal(82,2)],[1,1]]},
            "gloss":{"op":"curve","input":"ribs","points":[[0,decimal(24,2)],[1,decimal(48,2)]]},
            "depth":{"op":"scalar","value":decimal(15,2)},"h":{"op":"multiply","a":"ribs","b":"depth"},
            "stripe":{"op":"gradient","input":"ribs","stops":[[0,[130,60,31]],[1,[203,148,73]]]}
        },"outputs":{"base_color":"stripe","height_mm":"h","roughness":"gloss","ao":"ao"}});
    }
    write(&d, &v);
    cli(&d, &["bake", "art.json", "--adapter", "hardware"], true);
    let raw = cli(&d, &["check", "art.json", "--adapter", "hardware"], true);
    assert!(raw["quality_gate"]["gpu"]["sets"][0]["quality"].is_object());
    let r = cli(&d, &["check", "art.json"], true);
    let stats = &r["quality_gate"]["textures"]["finish"]["distributions"];
    assert!(compare(&stats["left.plate"]["metallic_ge_half_fraction"], 0, 1).is_eq());
    assert!(compare(&stats["tag"]["metallic_ge_half_fraction"], 1, 1).is_eq());
    assert!(compare(&stats["tag"]["roughness_std"], 5, 100).is_gt());
    assert!(compare(&stats["tag"]["metallic_mean"], 88, 100).is_gt());
}

#[test]
fn mixed_scale_islands_need_real_coverage() {
    let d = dir("scale");
    let mut doc = json!({"materials":[{"id":"alloy","color":[138,124,100]}],
    "parts":[{"part_id":"deck","material":"alloy","shape":{"type":"box","size":[decimal(16,1),decimal(14,2),decimal(16,1)]}},
             {"part_id":"shelf","material":"alloy","translate":[0,decimal(4,1),0],"shape":{"type":"box","size":[decimal(18,2),decimal(2,3),decimal(15,2)]}}],
    "bake":{"resolution":256,"seed":17,"ao_samples":1,"ao_radius":decimal(1,1),"edge_width":decimal(2,3)}});
    let bake = |doc: &Value, ok| {
        write(&d, doc);
        cli(&d, &["bake", "art.json", "--adapter", "hardware"], ok)
    };
    let first = bake(&doc, false);
    assert_eq!(first["error"]["code"], "uncovered_island", "{first}");
    doc["bake"]["min_chart_px"] = json!(decimal(12, 1));
    let done = bake(&doc, true);
    assert!(done["covered_texels"].as_u64().unwrap() > 1000);
    doc["bake"]["min_chart_px"] = json!(-1);
    assert_eq!(bake(&doc, false)["error"]["code"], "invalid_bake");
}
