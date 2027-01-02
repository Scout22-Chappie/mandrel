//! Physical-GPU comparison of the delivered MGB, historical GLB and reopened MGB.
//! The scene adapter below accepts only Meridian's exported glTF material contract.
//! No native project, authoring materials, bake directory or cached frame is read.
use super::*;
use crate::{
    cli::{Adapter, Focus, Options, Pass, View},
    maps::{Maps, NAMES},
    material::{Material, fingerprint},
    mesh::{Mesh, Triangle},
    scene::{Bounds, Part, Scene},
    skinning::Weights,
    uv,
};

const SIZE: u32 = 4096;
const SLOTS: usize = 17;
const TILE: usize = 128;
const GRID: usize = 5;

struct Bindings {
    materials: Vec<Material>,
    atlas: Vec<usize>,
    sets: Vec<uv::Set>,
    maps: Maps,
}

fn bindings(src: &Source) -> Result<Bindings> {
    let doc = &src.doc;
    assert_eq!(array(&doc["materials"])?.len(), SLOTS);
    assert_eq!(array(&doc["images"])?.len(), 6);
    assert_eq!(array(&doc["textures"])?.len(), 6);
    assert_eq!(
        doc["samplers"],
        json!([{
            "magFilter":9729, "minFilter":9987, "wrapS":33071, "wrapT":33071
        }])
    );
    let source = |info: &Value| -> Result<usize> {
        let index = number(&info["index"], "texture index")?;
        assert_eq!(
            info,
            &json!({"index":index}),
            "expected TEXCOORD_0 and unit scale"
        );
        let tex = &doc["textures"][index];
        assert_eq!(tex["sampler"], 0);
        number(&tex["source"], "image index")
    };
    let mut sets = Vec::new();
    let mut images = Vec::new();
    let mut triples = Vec::new();
    let mut materials = Vec::new();
    let mut atlas = Vec::new();
    for m in array(&doc["materials"])? {
        let id = m["name"].as_str().unwrap();
        let (_, set) = id.split_once('@').unwrap();
        let pbr = &m["pbrMetallicRoughness"];
        let triple = [
            source(&pbr["baseColorTexture"])?,
            source(&m["normalTexture"])?,
            source(&pbr["metallicRoughnessTexture"])?,
        ];
        assert_eq!(source(&m["occlusionTexture"])?, triple[2], "{id}: not ORM");
        // Resolve the actual sampler -> source -> bufferView chain. The names
        // verify the result; they never choose the PNG used for rendering.
        let index = if let Some(k) = triples.iter().position(|v| *v == triple) {
            k
        } else {
            let mut pngs = Vec::new();
            for (i, name) in triple.into_iter().zip(NAMES) {
                let image = &doc["images"][i];
                assert_eq!(image["mimeType"], "image/png");
                assert_eq!(image["name"], format!("{set}.{name}"));
                let view = &doc["bufferViews"][number(&image["bufferView"], "image view")?];
                assert_eq!(view["buffer"], 0);
                let start = offset(view)?;
                let len = number(&view["byteLength"], "PNG byte length")?;
                pngs.push(src.payload()[start..start + len].to_vec());
            }
            sets.push(uv::Set {
                id: set.into(),
                size: SIZE,
                padding: SIZE / 512,
            });
            images.push(pngs);
            triples.push(triple);
            sets.len() - 1
        };
        assert_eq!(sets[index].id, set);
        atlas.push(index);
        // The atlas already carries the final RGB, metallic and roughness.
        // The only non-unit glTF multiplier is the cornea's blend opacity.
        let opacity = match m.get("alphaMode") {
            None => {
                assert_eq!(pbr.as_object().unwrap().len(), 2);
                ONE
            }
            Some(mode) => {
                assert_eq!(mode, "BLEND");
                assert_eq!(pbr.as_object().unwrap().len(), 3);
                let rgba: [Q; 4] =
                    serde_json::from_value(pbr["baseColorFactor"].clone()).map_err(bad)?;
                assert_eq!(rgba[..3], [ONE; 3]);
                assert!(rgba[3] > ZERO && rgba[3] < ONE);
                rgba[3]
            }
        };
        assert_eq!(m.as_object().unwrap().len(), 4 + usize::from(opacity < ONE));
        materials.push(
            serde_json::from_value(json!({
                "id":id, "atlas":set, "color":[255,255,255], "metallic":1,
                "roughness":1, "opacity":opacity
            }))
            .map_err(bad)?,
        );
    }
    assert_eq!(sets.len(), 2);
    assert_eq!(
        triples
            .iter()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .len(),
        6
    );
    Ok(Bindings {
        materials,
        atlas,
        sets,
        maps: Maps::embedded_rgb8(images),
    })
}

fn primitive(
    src: &Source,
    key: Key,
    palette: &[Affine],
    owner: usize,
    atlas: &[usize],
) -> Result<(Part, Vec<uv::Face>)> {
    let (_, primitive) = src.binding(key)?;
    let material = number(&primitive["material"], "primitive material")?;
    let id = src.doc["nodes"][key.node]["name"].as_str().unwrap();
    let mut g = src.geometry(key, &Changes::new())?;
    let attrs = src.attributes(key, g.points.len())?;
    assert_eq!(attrs.len(), 6, "{id}: unexpected attributes or morphs");
    let normals = &attrs["/attributes/NORMAL"];
    let tangents = &attrs["/attributes/TANGENT"];
    let uv = &attrs["/attributes/TEXCOORD_0"];
    normals.continuous(3)?;
    tangents.continuous(4)?;
    uv.continuous(2)?;
    let sets = stream::skin_sets(&attrs)?;
    assert_eq!(sets.len(), 1);
    let mut influences = Vec::with_capacity(4);
    let mut basis = Vec::with_capacity(g.points.len());
    for (i, point) in g.points.iter_mut().enumerate() {
        stream::influences(&sets, &[], None, i, &mut influences)?;
        let mut weights = Weights {
            joints: [0; 4],
            weights: [ZERO; 4],
        };
        for (k, &(j, w)) in influences.iter().enumerate() {
            assert!(j < palette.len(), "{id}: vertex {i} joint {j}");
            weights.joints[k] = j as u16;
            weights.weights[k] = w;
        }
        let m = weights.matrix(palette);
        // Studio positions and joint translations are mm; the native PBR
        // renderer takes metres. Keep imported split indices at every seam.
        *point = m.transform_point3(*point) / num(1000);
        let n = V3::from_slice(&normals.values(normals.row(i))?);
        let t = V4::from_slice(&tangents.values(tangents.row(i))?);
        let st = V2::from_slice(&uv.values(uv.row(i))?);
        let normal = (m.basis.inverse().transpose() * n).normalize();
        let tangent = m.transform_vector3(t.truncate()).normalize().extend(t.w);
        assert!(
            normal.is_finite() && tangent.is_finite() && t.w.abs() == ONE,
            "{id}: vertex {i}"
        );
        basis.push((normal, tangent, st));
    }
    let mut triangles = Vec::with_capacity(g.faces.len());
    let mut mapping = Vec::with_capacity(g.faces.len());
    let mut volume6 = ZERO;
    let mut aspect = ZERO;
    let mut worst_face = 0;
    for (i, face) in g.faces.into_iter().enumerate() {
        let [a, b, c] = face.map(|j| g.points[j]);
        let ratio = aspect_ratio([a, b, c]);
        assert!(ratio.is_finite(), "{id}: degenerate posed triangle {i}");
        if ratio > aspect {
            aspect = ratio;
            worst_face = i;
        }
        volume6 += a.dot(b.cross(c));
        triangles.push(Triangle {
            indices: face.map(|j| j as u32),
            normals: face.map(|j| basis[j].0),
            machined: false,
            panel: 0,
            feature: 0,
        });
        mapping.push(uv::Face {
            tangent: face.map(|j| basis[j].1),
            uv: face.map(|j| basis[j].2),
            island: 0,
        });
    }
    let part = Part {
        id: id.into(),
        owner,
        material,
        atlas: atlas[material],
        parent: None,
        local: Affine::IDENTITY,
        world: Affine::IDENTITY,
        normal_matrix: Matrix3::IDENTITY,
        parity: ONE,
        bounds: Bounds::from_points(g.points.iter().copied()),
        volume: volume6 / num(6),
        aspect,
        worst_face,
        mesh: Mesh {
            positions: g.points,
            triangles,
            ..Default::default()
        },
        cloth: None,
        decal: None,
        graduations: None,
        rotary: false,
        high: None,
        anchors: Default::default(),
        attach: None,
        machining: Default::default(),
        braid: None,
    };
    Ok((part, mapping))
}

fn posed(src: &Source, pose: &Pose, bindings: &mut Bindings, source_key: u64) -> Result<Scene> {
    let nodes = pose.nodes(src)?;
    let scene = &src.doc["scenes"][number(&src.doc["scene"], "scene")?];
    let roots = array(&scene["nodes"])?;
    let skin = &src.doc["skins"][0];
    assert_eq!(array(&src.doc["skins"])?.len(), 1);
    let palette = skin_palette(src, &nodes, &json!(0))?;
    assert_eq!(palette.len(), 62);
    let mut parts = Vec::new();
    let mut mapping = Vec::new();
    for n in roots {
        if n == &skin["skeleton"] {
            continue;
        }
        let node = number(n, "mesh node")?;
        assert_eq!(nodes[node]["skin"], 0);
        let mesh = number(&nodes[node]["mesh"], "mesh")?;
        assert_eq!(array(&src.doc["meshes"][mesh]["primitives"])?.len(), 1);
        let key = Key { node, primitive: 0 };
        let (part, faces) = primitive(src, key, &palette, parts.len(), &bindings.atlas)?;
        parts.push(part);
        mapping.push(faces);
    }
    assert_eq!(parts.len(), 71);
    assert_eq!(
        parts
            .iter()
            .map(|p| p.material)
            .collect::<BTreeSet<_>>()
            .len(),
        SLOTS
    );
    Ok(Scene {
        studio_yaw_deg: Some(num(24)),
        bounds: Bounds::from_points(parts.iter().flat_map(|p| [p.bounds.min, p.bounds.max])),
        bare: vec![false; parts.len()],
        parts,
        materials: std::mem::take(&mut bindings.materials),
        uv: uv::Atlas {
            sets: std::mem::take(&mut bindings.sets),
            parts: mapping,
            metrics: Vec::new(),
            total: Value::Null,
        },
        pose: crate::params::Pose::resolve(BTreeMap::new(), &BTreeMap::new())?,
        fingerprint: source_key,
        graph: Default::default(),
        local_maps: false,
        anatomy: None,
        facial_points: Default::default(),
        portrait: None,
        morphs: Default::default(),
        human: None,
        motion: None,
        grade: Some(crate::quality_gate::Grade::Character),
        regions: Default::default(),
        rig: None,
        bake: None,
        assembly: Value::Null,
        fits: Vec::new(),
    })
}

// Isolate all parts of each material, including those obscured in the full
// figure. Lock the framing to the master's pose; do not refit on reimport.
fn layout(scene: &Scene) -> Vec<Affine> {
    (0..SLOTS)
        .map(|i| {
            let b = Bounds::from_points(
                scene
                    .parts
                    .iter()
                    .filter(|p| p.material == i)
                    .flat_map(|p| [p.bounds.min, p.bounds.max]),
            );
            let center = V3::new(num(i % GRID) - num(2), num(2) - num(i / GRID), ZERO);
            let scale = num(9) / (num(10) * b.extent().max_element());
            Affine {
                basis: Matrix3::IDENTITY * scale,
                origin: center - (b.min + b.max) * (MID * scale),
            }
        })
        .collect()
}

fn capture(scene: &Scene, maps: &Maps, path: &Path, sheet: bool) -> Result<(Value, Vec<u8>)> {
    let (size, y, span) = if sheet {
        ((TILE * GRID) as u32, ZERO, num(GRID))
    } else {
        (512, num(95) / num(100), num(32) / num(15))
    };
    let opts = Options {
        adapter: Adapter::Hardware,
        pass: Pass::Shaded,
        view: View::Front,
        size,
        focus: Focus {
            camera: Some([ZERO, y, ZERO, ZERO, ZERO]),
            span: Some(span),
            ..Default::default()
        },
        motion: None,
        clip: None,
        only: Vec::new(),
        through_glass: false,
    };
    let (mut info, rgba) = crate::frame::capture(scene, path, &opts, Some(maps))?;
    assert_eq!(info["adapter"]["actual"], "hardware");
    assert_eq!(info["lighting"]["hdr"], "procedural_studio");
    assert_eq!(info["lighting"]["brdf"], "Cook-Torrance GGX");
    crate::studio::clay::png(path, [size as usize; 2], &rgba)?;
    info["readback_fingerprint"] = json!(format!("{:016x}", fingerprint(&rgba)));
    if sheet {
        let mut coverage = [0u32; SLOTS];
        for (i, px) in rgba.as_chunks::<4>().0.iter().enumerate() {
            if px[3] != 0 {
                let (x, y) = (i % size as usize, i / size as usize);
                coverage[y / TILE * GRID + x / TILE] += 1;
            }
        }
        for (mat, pixels) in scene.materials.iter().zip(coverage) {
            assert!(pixels > 0, "{} has no visible PBR fragments", mat.id);
        }
        info["tile_size"] = json!(TILE);
        info["material_pixels"] = json!(coverage);
    }
    Ok((info, rgba))
}

fn difference(a: &[u8], b: &[u8]) -> Value {
    assert_eq!(a.len(), b.len());
    let mut changed = 0;
    let mut maximum = 0;
    let mut absolute = [0u64; 4];
    let mut foreground = 0;
    for (a, b) in a.as_chunks::<4>().0.iter().zip(b.as_chunks::<4>().0) {
        foreground += usize::from(a[3] != 0 || b[3] != 0);
        if a != b {
            changed += 1;
            for c in 0..4 {
                let delta = a[c].abs_diff(b[c]);
                maximum = maximum.max(delta);
                absolute[c] += u64::from(delta);
            }
        }
    }
    json!({"pixels":changed, "max_code_delta":maximum, "sum_abs_rgba":absolute,
        "foreground_union":foreground, "pixel_exact":changed==0})
}

#[test]
#[ignore = "requires the local Meridian delivery and reopened file from acceptance/exchange.py"]
fn full_material_roundtrip() -> Result<()> {
    let work = PathBuf::from(
        std::env::var_os("MANDREL_EXCHANGE_DIR").expect("run acceptance/exchange.py"),
    );
    let master = Path::new("models/meridian/meridian.mgb");
    let mut report = json!({});
    let mut layouts = BTreeMap::new();
    let mut frames: BTreeMap<_, Vec<u8>> = BTreeMap::new();
    for (label, path) in [
        ("native", master.to_owned()),
        ("reference", master.with_extension("glb")),
        ("roundtrip", work.join("reopened.mgb")),
    ] {
        let src = Source::open(&path)?;
        let mut data = bindings(&src)?;
        let doc = &src.doc;
        let channels = array(&doc["animations"][0]["channels"])?.len();
        assert_eq!(channels, 49);
        // Repacking changes bufferView numbers, not the image bindings.
        let names: Vec<_> = array(&doc["images"])?.iter().map(|v| &v["name"]).collect();
        let materials = json!({"materials":doc["materials"],"atlas_indices":data.atlas,
            "images":names,"map_key":data.maps.key,"size":[SIZE,SIZE],"bits":8});
        if label == "native" {
            report["bindings"] = materials;
        } else {
            assert_eq!(
                materials, report["bindings"],
                "{label}: embedded material bindings"
            );
        }
        let source_key = fingerprint(&src.bytes);
        report[label] = json!({"input":path,"animation_channels":channels,
            "decoded_container_fingerprint":format!("{source_key:016x}"),
            "joints":array(&doc["skins"][0]["joints"])?.len()});
        for (name, animation, time_s) in [("bind", None, ZERO), ("action", Some(0), ONE)] {
            let pose = Pose { animation, time_s };
            let mut scene = posed(&src, &pose, &mut data, source_key)?;
            let parts: Vec<_> = scene
                .parts
                .iter()
                .map(|p| {
                    json!({
                        "id":p.id,"material":p.material,"atlas":p.atlas,
                        "vertices":p.mesh.positions.len(),"triangles":p.mesh.triangles.len()
                    })
                })
                .collect();
            if label == "native" && name == "bind" {
                report["parts"] = Value::Array(parts);
            } else {
                assert_eq!(&parts, report["parts"].as_array().unwrap());
            }
            report[label][name] = json!({"pose":pose});
            for (view, sheet) in [("front", false), ("materials", true)] {
                if sheet {
                    let transforms = layouts.entry(name).or_insert_with(|| layout(&scene));
                    for p in &mut scene.parts {
                        let world = transforms[p.material];
                        p.world = world;
                        p.normal_matrix = world.basis.inverse().transpose();
                        p.bounds.min = world.transform_point3(p.bounds.min);
                        p.bounds.max = world.transform_point3(p.bounds.max);
                    }
                }
                let png = work.join(format!("pbr-{name}-{label}-{view}.png"));
                let (info, rgba) = capture(&scene, &data.maps, &png, sheet)?;
                if report["adapter"].is_null() {
                    report["adapter"] = info["adapter"].clone();
                }
                assert_eq!(info["adapter"], report["adapter"]);
                println!(
                    "{} {} {}",
                    png.display(),
                    info["adapter"]["name"],
                    info["foreground_pixels"]
                );
                report[label][name][view] = info;
                if label == "roundtrip" {
                    for base in ["native", "reference"] {
                        let other = frames.remove(&(base, name, view)).unwrap();
                        let delta = difference(&other, &rgba);
                        println!("{name} {view} {base} vs roundtrip {delta}");
                        report["differences"][name][view][base] = delta;
                    }
                } else {
                    frames.insert((label, name, view), rgba);
                }
            }
            data.materials = scene.materials;
            data.sets = scene.uv.sets;
        }
    }
    output(
        &work.join("pbr.json"),
        &serde_json::to_vec_pretty(&report).map_err(bad)?,
    )?;
    for name in ["bind", "action"] {
        for view in ["front", "materials"] {
            let delta = &report["differences"][name][view];
            assert_eq!(delta["reference"]["pixels"], 0, "{name} {view}: {delta}");
            // At most one code per foreground channel on average vs Q127.128.
            let native = &delta["native"];
            let sum: u64 = array(&native["sum_abs_rgba"])?
                .iter()
                .map(|v| v.as_u64().unwrap())
                .sum();
            assert!(
                sum <= 4 * native["foreground_union"].as_u64().unwrap(),
                "{name} {view}: {native}"
            );
        }
    }
    for label in ["native", "reference", "roundtrip"] {
        assert_ne!(
            report[label]["bind"]["front"]["readback_fingerprint"],
            report[label]["action"]["front"]["readback_fingerprint"],
            "{label}: unchanged pose"
        );
    }
    Ok(())
}
