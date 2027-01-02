use super::*;
use crate::fixed::{q as num, *};
use crate::quality_gate::{geometry, texture};

fn specimen() -> Value {
    let chain = ["base", "fin", "aux", "sweep", "tip"];
    let bones: Vec<_> = chain
        .iter()
        .enumerate()
        .map(|(i, k)| {
            json!({
                "id":k,"position":[crate::fixed::q(i)/crate::fixed::q(10),0,0],"parent":i.checked_sub(1).map(|j|chain[j]),
                "radius":crate::exact::decimal(8,2),"rotation":if i>=3{[0,10,0]}else{[0,0,0]}
            })
        })
        .collect();
    json!({"archetype":"non_human","grade":"character","anatomy":{"appendages":["a","b","c","d"],
    "seats":[{"part":"armor","base":"trunk","max_mm":3}]},
    "skeleton":bones,"regions":{"torso":{"part_id":"trunk"},"head":{"part_id":"armor"}},
    "rigging":{"domains":{"tail":["sweep","tip"]},"cycle":{"seconds":2,"frames":12,"tracks":{
        "sweep":{"phase_offset":0,"frequency":1},"tip":{"phase_offset":crate::exact::decimal(25,2),"frequency":1}}}},
    "materials":[{"id":"plate","color":[46,72,87]}],
    "parts":[
        {"part_id":"trunk","material":"plate","mount":"base","shape":{"type":"box","size":[crate::exact::decimal(1,1),crate::exact::decimal(1,1),crate::exact::decimal(1,1)]}},
        {"part_id":"armor","material":"plate","translate":[0,crate::exact::decimal(101,3),0],"mount":"base","shape":{"type":"box","size":[crate::exact::decimal(1,1),crate::exact::decimal(1,1),crate::exact::decimal(1,1)]}},
        {"part_id":"tail","material":"plate","domain":"tail","translate":[crate::exact::decimal(61,3),0,0],"shape":{"type":"box","size":[crate::exact::decimal(2,2),crate::exact::decimal(2,2),crate::exact::decimal(2,2)]}}
    ]})
}
fn load(v: &Value) -> Result<Scene> {
    Scene::parse(&serde_json::to_vec(v).unwrap())
}
#[test]
fn mounts_and_scoped_capsules_keep_nearby_joints_out() {
    let mut v = specimen();
    let s = load(&v).unwrap();
    let r = s.rig.unwrap();
    for w in &r.weights[1] {
        assert_eq!(w.packed(), [65535, 0, 0, 0]);
        assert_eq!(w.joints[0], 0)
    }
    for w in &r.weights[2] {
        assert_eq!(w.packed().map(u32::from).iter().sum::<u32>(), 65535);
        for (&id, &q) in w.joints.iter().zip(&w.weights) {
            assert!(q == ZERO || matches!(id, 3 | 4))
        }
    }
    v["parts"][1]["mount"] = json!("lost");
    assert_eq!(load(&v).err().unwrap().code, "invalid_rig");
    v["parts"][1]["mount"] = json!("base");
    v["rigging"]["domains"]["tail"] = json!([]);
    assert_eq!(load(&v).err().unwrap().code, "invalid_rig");
}
#[test]
fn delayed_wave_wraps_and_bad_frequency_fails() {
    let mut v = specimen();
    let s = load(&v).unwrap();
    let r = s.rig.unwrap();
    assert_eq!(r.transforms(ZERO), r.transforms(ONE));
    let m = r.transforms(ONE / q(4));
    assert_ne!(m[3], Affine::IDENTITY);
    assert_eq!(m[3], m[4]);
    assert_ne!(r.transforms(MID)[3], r.transforms(MID)[4]);
    v["rigging"]["cycle"]["tracks"]["tip"]["frequency"] = json!(4);
    assert_eq!(load(&v).err().unwrap().code, "invalid_rig");
}
#[test]
fn loose_and_crossed_plate_are_distinct_failures() {
    let mut v = specimen();
    for (y, code) in [
        (crate::exact::decimal(108, 3), "floating_mount"),
        (crate::exact::decimal(88, 3), "assembly_interference"),
    ] {
        v["parts"][1]["translate"][1] = json!(y);
        let s = load(&v).unwrap();
        assert_eq!(
            s.anatomy.as_ref().unwrap().audit(&s).unwrap_err().code,
            code
        );
    }
}
#[test]
fn moving_component_cannot_detach_between_seat_checks() {
    let mut v = specimen();
    v["parts"][2]["mount"] = json!("fin");
    v["parts"][2].as_object_mut().unwrap().remove("domain");
    v["rigging"]["cycle"]["tracks"]["fin"] =
        json!({"phase_offset":0,"frequency":1,"translation":[crate::exact::decimal(21,3),0,0]});
    let s = load(&v).unwrap();
    let e = s.anatomy.as_ref().unwrap().audit(&s).unwrap_err();
    assert_eq!(e.code, "floating_mount");
    assert_eq!(e.part_id.as_deref(), Some("tail"));
    assert!(e.message.contains("Some("));
}
#[test]
fn missing_limbs_or_bare_box_character_rejected() {
    let s = load(&specimen()).unwrap();
    assert_eq!(geometry(&s).unwrap_err().code, "perfunctory_geometry");
    let mut a = s.anatomy.as_ref().unwrap().appendages.clone();
    a.pop();
    let mut v = specimen();
    v["anatomy"]["appendages"] = json!(a);
    let s = load(&v).unwrap();
    assert_eq!(
        s.anatomy
            .as_ref()
            .unwrap()
            .require_regions(&s, &mut vec![])
            .unwrap_err()
            .code,
        "perfunctory_geometry"
    );
}
#[test]
fn vein_map_must_vary_within_owned_texels() {
    let mut v = specimen();
    v["bake"] = json!({"resolution":2048,"seed":1,"ao_samples":3,"ao_radius":crate::exact::decimal(2,2),"edge_width":crate::exact::decimal(2,3)});
    v["materials"][0]["finish"] = json!({"id":"pulse","pattern":"veins","period_mm":8,"relief_mm":crate::exact::decimal(6,1),"roughness_variation":crate::exact::decimal(12,2)});
    assert_eq!(
        geometry(&load(&v).unwrap()).unwrap_err().code,
        "perfunctory_materials"
    );
    v["materials"][0]["emissive"] = json!([0, 222, 198]);
    let s = load(&v).unwrap();
    // Corrupt a copy of the actual production atlas, keeping the other channels intact.
    let path = std::path::Path::new("models/char_03_draconic_warden/warden.json");
    let f = Scene::load(path, &Default::default()).unwrap();
    let m = crate::maps::Maps::load(&f, &f.maps_path(path)).unwrap();
    let id = f.parts.iter().position(|p| p.id == "throat").unwrap();
    let a = f.parts[id].atlas;
    let size = f.uv.sets[a].size;
    let mut bytes = (0..4)
        .map(|k| m.decode(a, k, size).unwrap())
        .collect::<Vec<_>>();
    let owners = crate::quality_gate::raster(&f, a);
    texture(&f, a, &bytes, &owners).unwrap();
    for (k, &owner) in owners.iter().enumerate() {
        if owner >> 1 == id as u32 + 1 {
            bytes[3][4 * k..4 * k + 3].copy_from_slice(&s.materials[0].emissive);
        }
    }
    let err = texture(&f, a, &bytes, &owners).unwrap_err();
    assert_eq!(err.code, "perfunctory_texture");
    assert_eq!(err.part_id.as_deref(), Some("throat"));
}

#[test]
fn slit_narrows_without_squashing_the_cornea() {
    let mut v = specimen();
    v["bake"] = json!({"resolution":2048,"seed":8,"ao_samples":2,"ao_radius":crate::exact::decimal(2,2),"edge_width":crate::exact::decimal(2,3)});
    v["materials"].as_array_mut().unwrap().push(json!({"id":"cornea","color":[238,140,26],
        "finish":{"id":"amber","pattern":"beast_eye","period_mm":3,"relief_mm":crate::exact::decimal(1,1),"roughness_variation":crate::exact::decimal(12,2)}}));
    v["parts"][1] = json!({"part_id":"globe","material":"cornea","mount":"base","translate":[0,crate::exact::decimal(17,2),0],
        "shape":{"type":"sphere","radius":crate::exact::decimal(22,3),"segments":48,"rings":24}});
    v["morphs"] = json!([{"name":"light","keys":[[0,0],[1,1],[2,0]],"aperture":{"globe":crate::exact::decimal(43,2)}}]);
    let mut s = load(&v).unwrap();
    let pts = s.parts[1].mesh.positions.clone();
    let center = V3::Y * (q(17) / q(100));
    crate::skinning::apply_at(&mut s, Some(MID)).unwrap();
    let mut samples = 0;
    for (a, b) in pts.iter().zip(&s.parts[1].mesh.positions) {
        assert!((a.distance(center) - b.distance(center)).abs() < (q(1) / q(10000000u128)));
        if a.z > (q(20) / q(1000)) && a.x.abs() > (q(1) / q(1000)) && a.x.abs() < (q(4) / q(1000)) {
            assert!(b.x.abs() < a.x.abs() * (q(7) / q(10)));
            samples += 1;
        }
    }
    assert!(samples > 0);
    v["morphs"][0]["aperture"]["globe"] = json!(ONE);
    assert_eq!(load(&v).err().unwrap().code, "invalid_morph");
}

#[test]
fn reject_planar_shutter_and_bad_aspect_even_if_rays_are_blocked() {
    let s = load(&specimen()).unwrap();
    let mut mesh = s.parts.into_iter().next().unwrap().mesh;
    for p in &mut mesh.positions {
        *p = p.normalize() * (q(24) / q(1000));
    }
    let mesh = &mesh;
    let center = V3::ZERO;
    let mut pts = mesh
        .positions
        .iter()
        .map(|v| v.normalize() * (q(24) / q(1000)))
        .collect::<Vec<_>>();
    fit::eyelid(mesh, &pts, center, q(22) / q(1000)).unwrap();
    let mut flat = pts.clone();
    for p in &mut flat {
        p.z = q(28) / q(1000);
    }
    let e = fit::eyelid(mesh, &flat, center, q(22) / q(1000)).unwrap_err();
    assert_eq!(e.code, "perfunctory_geometry");
    assert!(e.message.contains("corneal shell"));
    let [i, j, _] = mesh.triangles[0].indices;
    pts[i as usize] = pts[i as usize]
        .lerp(pts[j as usize], q(99) / q(100))
        .normalize()
        * (q(24) / q(1000));
    assert_eq!(
        fit::eyelid(mesh, &pts, center, q(22) / q(1000))
            .unwrap_err()
            .code,
        "perfunctory_geometry"
    );
}

#[test]
fn reject_hollow_bridge_with_seated_ends() {
    let mut v = specimen();
    v["parts"][1] = json!({"part_id":"armor","material":"plate","mount":"base","translate":[crate::exact::decimal(0,0),crate::exact::decimal(51,3),crate::exact::decimal(0,0)],
        "shape":{"type":"extrude","points":[[crate::exact::decimal(-4,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(4,2),crate::exact::decimal(-1,2)],[crate::exact::decimal(4,2),crate::exact::decimal(1,2)],[crate::exact::decimal(-4,2),crate::exact::decimal(1,2)]],"height":crate::exact::decimal(2,3)}});
    let s = load(&v).unwrap();
    let base = Solid::collider(&s.parts[0]);
    let mut m = crate::mesh::Mesh::default();
    for i in -10..=10 {
        let x = num(i) / num(10);
        for z in [-(num(1) / num(100)), (num(1) / num(100))] {
            m.positions.push(V3::new(
                x * (num(4) / num(100)),
                (num(51) / num(1000)) + (num(24) / num(1000)) * (ONE - x * x),
                z,
            ));
        }
    }
    for i in (0..40).step_by(2) {
        for t in [[i, i + 2, i + 1], [i + 1, i + 2, i + 3]] {
            m.triangle(t, [-V3::Y; 3]);
        }
    }
    let q = Solid::surface(&m.positions, m.triangles.iter().enumerate(), ONE);
    assert!(
        q.separation(&base, crate::fixed::ONE / crate::fixed::q(250))
            < crate::fixed::q(11) / crate::fixed::q(10000)
    );
    let mut contact = fit::Contact::new(1, 0, num(4), &m, &base).unwrap();
    let e = contact.measure(&m.positions, &q, &base, None).unwrap_err();
    assert_eq!(e.code, "floating_mount");
    assert!(e.message.contains("P85"));
}
