use crate::fixed::{Affine, ONE, Q, Rotation, V2, V3, V4, ZERO, q};
use crate::{
    error::{Error, Result},
    maps::{Maps, NAMES},
    material::linear,
    scene::{Bounds, Scene},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write, path::Path};

fn rigid_pose(local: Affine) -> (V4, V3) {
    let mut axes = local.basis.0.map(V3::normalize);
    if local.basis.determinant() < ZERO {
        axes[0] = -axes[0];
    }
    (Rotation(axes).quaternion(), local.origin)
}

pub fn export(scene: &Scene, path: &Path, maps: Option<&Maps>) -> Result<Value> {
    let _perf = crate::perf::span("export_ns");
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mgb") => {
            let encoding = crate::storage::Encoding::for_path(path)?;
            let bytes = binary(scene, maps, true, encoding)?;
            crate::precision::atomic(path, &bytes)?;
            Ok(
                json!({"output":path, "bytes":bytes.len(), "parts":scene.parts.len(), "format":if maps.is_some_and(|m|m.linear){"mandrel-binary-1-linear-1"}else{encoding.name()},"bake_key":maps.map(|m|&m.key)}),
            )
        }
        Some("mobj") => mobj(scene, path, maps),
        Some("glb" | "gltf" | "obj" | "ply" | "stl") => {
            let bytes = binary(scene, maps, true, crate::storage::Encoding::Mgb)?;
            crate::studio::exchange::package(bytes, path)?.publish()
        }
        _ => Err(Error::new(
            "invalid_output",
            "expected .mgb, .mobj, .glb, .gltf, .obj, .ply or .stl",
        )),
    }
}

// A single finish can be shared across independently packed assemblies.
// MGB and MMTL need one material binding for every used (finish, atlas) pair.
fn slots(scene: &Scene) -> Vec<(usize, usize, String)> {
    let mut slots = std::collections::BTreeSet::new();
    for p in &scene.parts {
        slots.insert((p.material, p.atlas));
    }
    slots
        .into_iter()
        .map(|(i, k)| {
            let id = &scene.materials[i].id;
            let name = if scene.uv.sets.len() == 1 {
                id.clone()
            } else {
                format!("{id}@{}", scene.uv.sets[k].id)
            };
            (i, k, name)
        })
        .collect()
}

// Text mesh coordinates, normals, UVs and material channels all use
// the same exact signed numerator as the binary scene.
fn numerator(x: Q) -> num_bigint::BigInt {
    num_bigint::BigInt::from_signed_bytes_le(&x.0.to_le_bytes())
}
fn mobj(scene: &Scene, path: &Path, maps: Option<&Maps>) -> Result<Value> {
    let mtl_path = path.with_extension("mmtl");
    let mut obj = format!(
        "MOBJ 1 128\nmtllib {}\n",
        mtl_path
            .file_name()
            .expect("MTL filename")
            .to_string_lossy()
    );
    let mut mtl = String::from(if maps.is_some_and(|m| m.linear) {
        "MMTL 2 128\nspace linear_srgb\n"
    } else {
        "MMTL 1 128\n"
    });
    let map_dir = path.with_extension("maps");
    let label = map_dir.file_name().expect("map folder").to_string_lossy();
    if let Some(maps) = maps {
        maps.copy_obj_maps(&map_dir, scene)?;
    }
    let slots = slots(scene);
    for (index, (i, k, name)) in slots.iter().enumerate() {
        let m = &scene.materials[*i];
        if index != 0 {
            mtl.push('\n');
        }
        writeln!(mtl, "newmtl {name}").unwrap();
        if m.opacity < crate::fixed::ONE {
            writeln!(mtl, "d {}", numerator(m.opacity)).unwrap();
        }
        if let Some(maps) = maps {
            let u = numerator(ONE);
            writeln!(mtl, "Kd {u} {u} {u}\nPm {u}\nPr {u}\nKe {u} {u} {u}").unwrap();
            for (op, name) in [
                ("map_Kd", "base_color"),
                ("map_Bump", "normal"),
                ("map_Pr", "roughness"),
                ("map_Pm", "metallic"),
                ("map_Ka", "ao"),
                ("map_Ke", "emissive"),
            ] {
                let set = &scene.uv.sets[*k];
                let file = if maps.linear {
                    maps.meta(set, name)["file"]
                        .as_str()
                        .ok_or_else(|| crate::precision::bad(format!("missing MMTL map {name}")))?
                        .to_owned()
                } else {
                    set.file(name)
                };
                writeln!(mtl, "{op} {label}/{file}").unwrap();
            }
            if maps.linear {
                for name in [
                    "clearcoat",
                    "anisotropy",
                    "opacity",
                    "height_mm",
                    "geometry",
                    "orm",
                ] {
                    if let Some(file) = maps.meta(&scene.uv.sets[*k], name)["file"].as_str() {
                        writeln!(mtl, "map_{name} {label}/{file}").unwrap();
                    }
                }
            }
        } else {
            let [r, g, b] = m.linear().map(numerator);
            let [er, eg, eb] = linear(m.emissive).map(numerator);
            writeln!(
                mtl,
                "Kd {r} {g} {b}\nPm {}\nPr {}\nKe {er} {eg} {eb}",
                numerator(m.metallic),
                numerator(m.roughness)
            )
            .unwrap();
        }
    }
    let mut next_uv = 1;
    let mut vertex = 1;
    let mut next_normal = 1;
    for (p, uvs) in scene.parts.iter().zip(&scene.uv.parts) {
        let mat = slots
            .binary_search_by_key(&(p.material, p.atlas), |s| (s.0, s.1))
            .unwrap();
        writeln!(obj, "o {}\nusemtl {}", p.id, slots[mat].2).unwrap();
        for v in p.positions() {
            writeln!(
                obj,
                "v {} {} {}",
                numerator(v.x),
                numerator(v.y),
                numerator(v.z)
            )
            .unwrap();
        }
        let mut normals = BTreeMap::new();
        let mut coords = BTreeMap::new();
        for (tri, face) in p.mesh.triangles.iter().zip(uvs) {
            let [t, u, v] = face.uv.map(|uv| {
                *coords.entry(uv.to_array()).or_insert_with(|| {
                    writeln!(obj, "vt {} {}", numerator(uv.x), numerator(ONE - uv.y)).unwrap();
                    next_uv += 1;
                    next_uv - 1
                })
            });
            let [a, b, c] = tri.indices.map(|i| vertex + i);
            let [x, y, z] = tri.normals.map(|n| {
                *normals.entry(n.to_array()).or_insert_with(|| {
                    let v = (p.normal_matrix * n).normalize();
                    writeln!(
                        obj,
                        "vn {} {} {}",
                        numerator(v.x),
                        numerator(v.y),
                        numerator(v.z)
                    )
                    .unwrap();
                    next_normal += 1;
                    next_normal - 1
                })
            });
            if p.parity < ZERO {
                writeln!(obj, "f {a}/{t}/{x} {c}/{v}/{z} {b}/{u}/{y}").unwrap();
            } else {
                writeln!(obj, "f {a}/{t}/{x} {b}/{u}/{y} {c}/{v}/{z}").unwrap();
            }
        }
        vertex += p.mesh.positions.len() as u32;
    }
    crate::precision::atomic(&mtl_path, mtl.as_bytes())?;
    crate::precision::atomic(path, obj.as_bytes())?;
    Ok(
        json!({"output":path, "materials":mtl_path, "parts":scene.parts.len(), "format":"mandrel-text-1"}),
    )
}

pub fn binary(
    scene: &Scene,
    maps: Option<&Maps>,
    animate: bool,
    encoding: crate::storage::Encoding,
) -> Result<Vec<u8>> {
    let slots = slots(scene);
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes: Vec<Value> = Vec::new();
    let mut roots = Vec::new();
    let mut children = vec![Vec::new(); scene.parts.len()];
    for (i, p) in scene.parts.iter().enumerate() {
        match p.parent {
            Some(parent) => children[parent].push(i),
            None => roots.push(i),
        }
    }
    for (i, p) in scene.parts.iter().enumerate() {
        // Absorb a reflected basis into the mesh and conjugate each local
        // transform. All exported nodes then use positive determinant TRS,
        // including children of mirrored subassemblies.
        let flip = V3::new(p.parity, ONE, ONE);
        let parent_flip = p.parent.map_or(Affine::IDENTITY, |j| {
            Affine::from_scale(V3::new(scene.parts[j].parity, ONE, ONE))
        });
        let local = parent_flip * p.local * Affine::from_scale(flip);
        let mut node = json!({"name":p.id,"extras":{"part_id":p.id}});
        if scene.motion.as_ref().is_some_and(|r| r.moving.contains(&i)) {
            let (q, t) = rigid_pose(local);
            node["rotation"] = json!(q.normalize().to_array());
            node["translation"] = json!(t);
        } else if local != Affine::IDENTITY {
            node["matrix"] = json!(local.to_cols_array());
        }
        if !children[i].is_empty() {
            node["children"] = json!(children[i]);
        }
        if scene.rig.is_some() {
            node["skin"] = json!(0);
        }
        if p.owner != i {
            node["mesh"] = nodes[p.owner]["mesh"].clone();
            nodes.push(node);
            continue;
        }
        let mesh_index = meshes.len();
        node["mesh"] = json!(mesh_index);
        nodes.push(node);
        let mut split = BTreeMap::new();
        let mut source = Vec::new();
        let mut vertices: Vec<(V3, V3, V2, V4)> = Vec::new();
        let mut indices = Vec::with_capacity(p.mesh.triangles.len() * 3);
        for (tri, face) in p.mesh.triangles.iter().zip(&scene.uv.parts[i]) {
            for k in if p.parity < ZERO {
                [0, 2, 1]
            } else {
                [0, 1, 2]
            } {
                let (v, n) = (tri.indices[k], tri.normals[k]);
                let index = split
                    .entry((v, face.island, face.uv[k].to_array(), n.to_array()))
                    .or_insert_with(|| {
                        if scene.rig.is_some() || scene.morphs.contains_key(&p.id) {
                            source.push(v as usize);
                        }
                        vertices.push((
                            p.mesh.positions[v as usize] * flip,
                            n * flip,
                            face.uv[k],
                            face.tangent[k] * flip.extend(p.parity),
                        ));
                        (vertices.len() - 1) as u32
                    });
                indices.push(*index);
            }
        }
        let bounds = Bounds::from_points(p.mesh.positions.iter().map(|v| *v * flip));
        let start = bin.len();
        for (v, n, uv, t) in &vertices {
            for x in v
                .to_array()
                .into_iter()
                .chain(n.to_array())
                .chain(uv.to_array())
                .chain(t.to_array())
            {
                encoding.store(&mut bin, x);
            }
        }
        let view = views.len();
        views.push(
            json!({"buffer":0, "byteOffset":start, "byteLength":bin.len()-start,
                           "byteStride":12*encoding.width(),"target":34962}),
        );
        let start = bin.len();
        let narrow = scene.rig.is_some() && vertices.len() <= u16::MAX as usize;
        for &index in &indices {
            if narrow {
                bin.extend((index as u16).to_le_bytes());
            } else {
                bin.extend(index.to_le_bytes());
            }
        }
        views.push(
            json!({"buffer":0, "byteOffset":start, "byteLength":bin.len()-start,"target":34963}),
        );
        let pos = accessors.len();
        accessors.push(
            json!({"bufferView":view, "componentType":encoding.kind(), "count":vertices.len(),
                              "type":"VEC3", "min":bounds.min,"max":bounds.max}),
        );
        accessors.push(
            json!({"bufferView":view, "byteOffset":3*encoding.width(), "componentType":encoding.kind(),
                              "count":vertices.len(), "type":"VEC3"}),
        );
        accessors.push(
            json!({"bufferView":view,"byteOffset":6*encoding.width(),"componentType":encoding.kind(),
            "count":vertices.len(),"type":"VEC2"}),
        );
        accessors.push(
            json!({"bufferView":view,"byteOffset":8*encoding.width(),"componentType":encoding.kind(),
            "count":vertices.len(),"type":"VEC4"}),
        );
        accessors.push(
            json!({"bufferView":view+1, "componentType":if narrow{5123}else{5125},
                              "count":indices.len(), "type":"SCALAR"}),
        );
        let mat = slots
            .binary_search_by_key(&(p.material, p.atlas), |s| (s.0, s.1))
            .unwrap();
        meshes.push(json!({"name":p.id, "primitives":[{
            "attributes":{"POSITION":pos,"NORMAL":pos+1,"TEXCOORD_0":pos+2,"TANGENT":pos+3}, "indices":pos+4, "material":mat
        }]}));
        if let Some(targets) = scene.morphs.get(&p.id) {
            let m = &mut meshes[mesh_index];
            m["extras"]["targetNames"] = json!(targets.iter().map(|t| &t.name).collect::<Vec<_>>());
            m["weights"] = json!(vec![0u32; targets.len()]);
            let mut arrays = vec![];
            for t in targets {
                let mut attrs = json!({});
                for (kind, data) in [("POSITION", &t.dp), ("NORMAL", &t.dn)] {
                    let off = bin.len();
                    for (k, &j) in source.iter().enumerate() {
                        let v = if let ("NORMAL", Some(m)) = (kind, t.rotation) {
                            m * (vertices[k].1 * flip)
                        } else {
                            data[j]
                        };
                        for x in (v * flip).to_array() {
                            encoding.store(&mut bin, x)
                        }
                    }
                    let mut acc = json!({"bufferView":views.len(),"componentType":encoding.kind(),"count":source.len(),"type":"VEC3"});
                    if kind == "POSITION" {
                        let b = Bounds::from_points(source.iter().map(|&j| data[j] * flip));
                        acc["min"] = json!(b.min);
                        acc["max"] = json!(b.max);
                    }
                    views.push(json!({"buffer":0,"target":34962,"byteOffset":off,"byteLength":bin.len()-off}));
                    attrs[kind] = json!(accessors.len());
                    accessors.push(acc);
                }
                arrays.push(attrs);
            }
            m["primitives"][0]["targets"] = json!(arrays);
        }
        if let Some(rig) = &scene.rig {
            let start = bin.len();
            let small = rig.joints.len() <= 256;
            let offset = if small { 4 } else { 8 };
            for v in source {
                let w = &rig.weights[i][v];
                let weights = w.packed();
                for (joint, value) in w.joints.into_iter().zip(weights) {
                    let joint = if value == 0 { 0 } else { joint };
                    if small {
                        bin.push(joint as u8);
                    } else {
                        bin.extend(joint.to_le_bytes());
                    }
                }
                for x in weights {
                    bin.extend(x.to_le_bytes());
                }
            }
            let view = views.len();
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":bin.len()-start,"byteStride":offset+8,"target":34962}));
            for (name, start, component) in [
                ("JOINTS_0", 0, if small { 5121 } else { 5123 }),
                ("WEIGHTS_0", offset, 5123),
            ] {
                meshes[mesh_index]["primitives"][0]["attributes"][name] = json!(accessors.len());
                accessors.push(json!({"bufferView":view,"byteOffset":start,"componentType":component,"normalized":start!=0,"type":"VEC4","count":vertices.len()}));
            }
        }
    }
    // Atlas strides vary. Only surfaces with a nonzero emission program
    // reference the fourth map, even when they share a set with dark parts.
    let mut offsets = Vec::new();
    let mut flow_slots = BTreeMap::new();
    let mut mask_slots = BTreeMap::new();
    let mut images = Vec::new();
    let mut textures = Vec::new();
    if let Some(maps) = maps {
        // Reserve large EXR payloads once. Geometric growth past the
        // fifth 4096-square plane otherwise commits another GiB.
        if maps.linear {
            let planes: usize = maps
                .images
                .iter()
                .flatten()
                .chain(maps.coats.iter().flatten())
                .map(|p| p.len().next_multiple_of(4))
                .sum();
            let heights: usize = scene
                .uv
                .sets
                .iter()
                .filter_map(|set| maps.meta(set, "height_mm")["bytes"].as_u64())
                .map(|n| (n as usize).next_multiple_of(4))
                .sum();
            bin.reserve_exact(planes + heights);
        }
        for (k, set) in maps.images.iter().enumerate() {
            offsets.push(images.len());
            let count = if maps.linear {
                5
            } else if scene.emissive(k) {
                4
            } else {
                3
            };
            for i in (0..count).chain((set.len() == 6).then_some(5)) {
                let png = &set[i];
                if i == 5 {
                    flow_slots.insert(k, images.len());
                }
                let name = if maps.images.len() == 1 {
                    NAMES[i].into()
                } else {
                    format!("{}.{}", scene.uv.sets[k].id, NAMES[i])
                };
                textures.push(json!({"source":images.len(),"sampler":0}));
                images.push(json!({"name":name,"bufferView":views.len(),"mimeType":"image/png"}));
                if maps.linear {
                    let semantic = if i == 5 { "anisotropy" } else { NAMES[i] };
                    maps.describe(images.last_mut().unwrap(), &scene.uv.sets[k], semantic, png);
                }
                views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}));
                bin.extend_from_slice(png);
                bin.resize(bin.len().next_multiple_of(4), 0);
            }
            if maps.linear
                && let Some(bytes) = maps.auxiliary(&scene.uv.sets[k], "height_mm")?
            {
                let mut image = json!({"name":format!("{}.height_mm",scene.uv.sets[k].id),"bufferView":views.len()});
                maps.describe(&mut image, &scene.uv.sets[k], "height_mm", &bytes);
                textures.push(json!({"source":images.len(),"sampler":0}));
                images.push(image);
                views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":bytes.len()}));
                bin.extend(bytes);
                bin.resize(bin.len().next_multiple_of(4), 0);
            }
            if let Some(png) = &maps.coats[k] {
                mask_slots.insert(k, images.len());
                textures.push(json!({"source":images.len(),"sampler":0}));
                images.push(json!({"name":format!("{}.clearcoat",scene.uv.sets[k].id),"bufferView":views.len(),"mimeType":"image/png"}));
                if maps.linear {
                    maps.describe(
                        images.last_mut().unwrap(),
                        &scene.uv.sets[k],
                        "clearcoat",
                        png,
                    );
                }
                views.push(json!({"buffer":0,"byteOffset":bin.len(),"byteLength":png.len()}));
                bin.extend_from_slice(png);
                bin.resize(bin.len().next_multiple_of(4), 0);
            }
        }
    }
    let mut coated = false;
    let mut sheen = false;
    let mut ior = false;
    let materials: Vec<_> = slots
        .iter()
        .map(|(i, k, name)| {
            let m = &scene.materials[*i];
            let mut mat = if maps.is_some() {
                let offset = offsets[*k];
                let mut mat = json!({"name":name, "pbrMetallicRoughness":{
                "baseColorTexture":{"index":offset}, "metallicRoughnessTexture":{"index":offset+2}},
                "normalTexture":{"index":offset+1},"occlusionTexture":{"index":offset+2}});
                if m.emits() {
                    mat["emissiveTexture"] = json!({"index":offset+3});
                    mat["emissiveFactor"] = json!([1,1,1]);
                }
                mat
            } else {
                let [r, g, b] = m.linear();
                json!({"name":m.id,"emissiveFactor":linear(m.emissive),
                "pbrMetallicRoughness":{"baseColorFactor":[r,g,b,1],
                "metallicFactor":m.metallic,"roughnessFactor":m.roughness}})
            };
            if m.directional() && maps.is_some() {
                mat["extensions"]["KHR_materials_anisotropy"] =
                    json!({"anisotropyStrength":1,"anisotropyTexture":{"index":flow_slots[k]}});
            }
            if m.coated() {
                let ext=&mut mat["extensions"]["KHR_materials_clearcoat"];
                if maps.is_some(){
                    let index=mask_slots[k];
                    *ext=json!({"clearcoatFactor":1,"clearcoatRoughnessFactor":1,
                        "clearcoatTexture":{"index":index},"clearcoatRoughnessTexture":{"index":index}});
                }else{
                    let c=m.clearcoat.as_ref().unwrap();
                    *ext=json!({"clearcoatFactor":c.factor,"clearcoatRoughnessFactor":c.roughness});
                }
                coated = true;
            }
            if let Some(f) = &m.finish
                && matches!(
                    f.pattern,
                    crate::material::Pattern::Jersey | crate::material::Pattern::CottonTwill
                )
            {
                let color = if matches!(f.pattern, crate::material::Pattern::Jersey) {
                    [37,37,39].map(|v|q(v)/q(100))
                } else {
                    [51,53,57].map(|v|q(v)/q(1000))
                };
                mat["extensions"]["KHR_materials_sheen"] =
                    json!({"sheenColorFactor":color,"sheenRoughnessFactor":m.roughness});
                sheen = true;
            }
            if let Some(f) = &m.finish
                && matches!(
                    f.pattern,
                    crate::material::Pattern::Cornea
                        | crate::material::Pattern::BeastEye
                        | crate::material::Pattern::Dermis
                )
            {
                let index = if matches!(
                    f.pattern,
                    crate::material::Pattern::Cornea | crate::material::Pattern::BeastEye
                ) {
                    q(1376)/q(1000)
                } else {
                    q(1402)/q(1000)
                };
                mat["extensions"]["KHR_materials_ior"] = json!({"ior":index});
                ior = true;
            }
            if m.fiber() {
                mat["alphaMode"] = json!("MASK");
                mat["alphaCutoff"] = json!(q(38)/q(100));
                mat["doubleSided"] = json!(true);
            }
            if let Some(r) = &m.refraction {
                mat["extensions"]["KHR_materials_ior"] = json!({"ior":r.ior});
                ior = true;
            }
            if m.translucent() {
                let [r, g, b] = if maps.is_some(){[crate::fixed::ONE;3]}else{m.linear()};
                mat["alphaMode"] = json!("BLEND");
                mat["pbrMetallicRoughness"]["baseColorFactor"] = json!([r, g, b, m.opacity]);
            }
            mat
        })
        .collect();
    let animation = if let Some(rig) = &scene.motion {
        rig.scan(&scene.parts)?;
        let [a, b] = rig.range;
        let n = rig.frames;
        let count = 2 * n - 1;
        let mut poses = Vec::new();
        for k in 0..n {
            let t = if k == n - 1 {
                b
            } else {
                a.lerp(b, crate::fixed::q(k) / crate::fixed::q(n - 1))
            };
            poses.push(rig.transforms(&scene.parts, t)?);
        }
        let mut track = |kind: &str, values: &[Q]| {
            let offset = bin.len();
            for &x in values {
                encoding.store(&mut bin, x);
            }
            let mut acc = json!({"bufferView":views.len(),"componentType":encoding.kind(),"type":kind,"count":count});
            if kind == "SCALAR" {
                acc["min"] = json!([0]);
                acc["max"] = json!([values[count - 1]]);
            }
            views.push(json!({"buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset}));
            accessors.push(acc);
            accessors.len() - 1
        };
        let time = track(
            "SCALAR",
            &(0..count)
                .map(|k| rig.seconds * q(k) / q(count - 1))
                .collect::<Vec<_>>(),
        );
        let mut samplers = vec![];
        let mut channels = vec![];
        for &i in &rig.moving {
            let mut rotations = vec![];
            let mut translations = vec![];
            let mut prev = V4::new(ZERO, ZERO, ZERO, ONE);
            for frame in (0..n).chain((0..n - 1).rev()) {
                let (q, p) = rigid_pose(poses[frame][i]);
                let q = q.normalize();
                prev = if q.dot(prev) < ZERO { -q } else { q };
                rotations.extend(prev.to_array());
                translations.extend(p.to_array());
            }
            for (path, kind, values, width) in [
                ("rotation", "VEC4", rotations, 4),
                ("translation", "VEC3", translations, 3),
            ] {
                if values.chunks_exact(width).all(|v| v == &values[..width]) {
                    continue;
                }
                let output = track(kind, &values);
                channels.push(json!({"sampler":samplers.len(),"target":{"node":i,"path":path}}));
                samplers.push(json!({"input":time,"output":output,"interpolation":"LINEAR"}));
            }
        }
        if channels.is_empty() {
            return Err(Error::new("invalid_animation", "all channels constant"));
        }
        Some(json!({"name":rig.param,"channels":channels,"samplers":samplers}))
    } else {
        None
    };
    let mut doc = json!({
        "asset":{"version":"2.0","generator":crate::PRODUCT},
        "scene":0, "scenes":[{"nodes":roots}], "nodes":nodes, "meshes":meshes,
        "materials":materials, "buffers":[{"byteLength":bin.len()}],
        "bufferViews":views, "accessors":accessors
    });
    if let Some(a) = animation {
        doc["animations"] = json!([a]);
    }
    if coated {
        doc["extensionsUsed"] = json!(["KHR_materials_clearcoat"]);
    }
    if sheen {
        if !coated {
            doc["extensionsUsed"] = json!([]);
        }
        doc["extensionsUsed"]
            .as_array_mut()
            .unwrap()
            .push(json!("KHR_materials_sheen"));
    }
    if ior {
        if !coated && !sheen {
            doc["extensionsUsed"] = json!([]);
        }
        doc["extensionsUsed"]
            .as_array_mut()
            .unwrap()
            .push(json!("KHR_materials_ior"));
    }
    if !flow_slots.is_empty() {
        if !ior && !sheen && !coated {
            doc["extensionsUsed"] = json!([]);
        }
        doc["extensionsUsed"]
            .as_array_mut()
            .unwrap()
            .push(json!("KHR_materials_anisotropy"));
    }
    if !scene.pose.values.is_empty() {
        doc["scenes"][0]["extras"]["params"] = json!(scene.pose.values);
    }
    if let Some(maps) = maps {
        if maps.linear {
            doc["asset"]["textureContract"] = json!({"version":1,"required":"linear_maps","key":maps.key,"adapter":maps.adapter()});
        }
        doc["images"] = json!(images);
        doc["textures"] = json!(textures);
        doc["samplers"] = json!([{"magFilter":9729,"minFilter":9987,"wrapS":33071,"wrapT":33071}]);
    }
    if let Some(rig) = &scene.rig {
        rig.export(&mut doc, &mut bin, animate, encoding);
    }
    if animate {
        crate::morph::export(scene, &mut doc, &mut bin, encoding);
    }
    let mut json = encoding.header(doc)?;
    json.resize(json.len().next_multiple_of(4), b' ');
    let length = u32::try_from(28 + json.len() + bin.len())
        .map_err(|_| Error::new("mgb_too_large", "MGB length exceeds 32 bits"))?;
    // Move the BIN chunk in place instead of building a second copy
    // of the entire master alongside the source maps and BIN.
    let payload = bin.len();
    let prefix = 28 + json.len();
    bin.reserve_exact(prefix);
    bin.resize(length as usize, 0);
    bin.copy_within(0..payload, prefix);
    bin[..4].copy_from_slice(encoding.magic());
    bin[4..8].copy_from_slice(&encoding.version().to_le_bytes());
    bin[8..12].copy_from_slice(&length.to_le_bytes());
    bin[12..16].copy_from_slice(&(json.len() as u32).to_le_bytes());
    bin[16..20].copy_from_slice(b"JSON");
    bin[20..prefix - 8].copy_from_slice(&json);
    bin[prefix - 8..prefix - 4].copy_from_slice(&(payload as u32).to_le_bytes());
    bin[prefix - 4..prefix].copy_from_slice(b"BIN\0");
    Ok(bin)
}

/// Geometry-only exchange. Store exactly the evaluated pose, including
/// reflected instances. Re-evaluate topology on bytes reopened from disk.
pub fn nanometres(scene: &Scene, path: &Path, limit: u32) -> Result<Value> {
    use crate::{
        fixed::{ZERO, q},
        integer::{self, Asset, FORMAT},
    };
    let mut asset = Asset {
        format: FORMAT.into(),
        parts: Vec::with_capacity(scene.parts.len()),
    };
    for part in &scene.parts {
        let positions = part
            .mesh
            .positions
            .iter()
            .map(|&v| part.world.transform_point3(v) * q(1_000_000_000))
            .collect();
        let faces = part.mesh.triangles.iter().map(|t| {
            let mut f = t.indices;
            if part.parity < ZERO {
                f.swap(1, 2)
            }
            f
        });
        asset.parts.push(integer::model::quantize(
            part.id.clone(),
            scene.materials[part.material].color,
            positions,
            faces,
            limit,
        )?);
    }
    asset.inspect()?;
    let bytes = serde_json::to_vec(&asset).expect("lattice geometry");
    let mut checks = vec![];
    integer::publish(&[(path, &bytes)], || {
        let actual: Asset = integer::read(path)?;
        if actual != asset {
            return Err(Error::new(
                "post_save_mismatch",
                "reloaded integer scene differs",
            ));
        }
        checks = actual.inspect()?;
        Ok(())
    })?;
    Ok(
        json!({"format":FORMAT,"output":path,"bytes":bytes.len(),"geometry_only":true,"reloaded":true,
              "max_error_pm":limit,"parts":asset.parts.len(),"measurements":checks}),
    )
}
