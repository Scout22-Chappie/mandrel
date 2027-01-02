//! One evaluated scene, one physical bake, two independent texture audits.
use super::*;
use crate::{
    cli, export,
    fixed::{MID, Q},
    frame, quality_gate, skinning,
};
use serde_json::json;
use std::fs;

fn write(dir: &Path, name: &str, report: &Value) {
    fs::write(
        dir.join(format!("{name}.json")),
        serde_json::to_vec_pretty(report).unwrap(),
    )
    .unwrap();
    println!("wrote {name}");
}

#[test]
fn meridian_delivery() -> Result<()> {
    let dir = Path::new("models/meridian");
    fs::create_dir_all(dir).unwrap();
    let path = dir.join("meridian.json");
    let data = include_bytes!("../examples/meridian/meridian.json");
    fs::write(&path, data).unwrap();
    let src = crate::script::source(&path)?;
    quality_gate::raw_cages(src.root.as_object().unwrap())?;
    let mut scene = Scene::from_source(src, &path, &crate::params::Values::new())?;
    let checkpoint = |scene: &Scene, pose: Value, name: &str| {
        let mut r = scene.report();
        r["skinning"] = pose;
        let mut sum = crate::fixed::ZERO;
        for (i, p) in scene.parts.iter().enumerate() {
            let area: Q = p
                .mesh
                .triangles
                .iter()
                .map(|t| {
                    let [a, b, c] = t.indices.map(|k| p.mesh.positions[k as usize]);
                    (b - a).cross(c - a).length() * MID
                })
                .sum();
            r["parts"][i]["area_m2"] = json!(area);
            sum += area;
        }
        r["total"]["area_m2"] = json!(sum);
        assert_eq!(r["total"]["manifold"], true);
        assert_eq!(r["total"]["watertight"], true);
        write(dir, name, &r);
    };
    let bind = skinning::apply(&mut scene, false)?;
    checkpoint(&scene, bind, "bind");
    let mut gate = quality_gate::geometry(&scene)?;
    assert_eq!(gate["grade"], "character");
    write(dir, "geometry", &gate);
    let maps_dir = scene.maps_path(&path);
    let mut sets = Vec::new();
    let manifest = evaluate_sets(
        &scene,
        Some(&maps_dir),
        Adapter::Hardware,
        |atlas, coverage, baked| {
            assert_eq!(scene.uv.sets[atlas].size, 4096);
            let audit = maps::check_readback(&scene, atlas, coverage, baked)?;
            write(dir, &format!("readback-{atlas}"), &audit);
            sets.push(audit);
            Ok(())
        },
    )?;
    assert_eq!(sets.len(), scene.uv.sets.len());
    assert_eq!(manifest["adapter"]["actual"], "hardware");
    gate["gpu"] = json!({"adapter":manifest["adapter"],"sets":sets});
    let maps = maps::Maps::load(&scene, &maps_dir)?;
    gate["textures"] = quality_gate::saved(&scene, &maps)?;
    write(
        dir,
        "check",
        &json!({"quality_status":"pass","quality_gate":gate}),
    );
    write(
        dir,
        "export",
        &export::export(&scene, &dir.join("meridian.mgb"), Some(&maps))?,
    );
    let views: Vec<Vec<String>> =
        serde_json::from_str(include_str!("../examples/meridian/views.json")).unwrap();
    for idle in [false, true] {
        if idle {
            let action = skinning::apply(&mut scene, true)?;
            checkpoint(&scene, action, "idle");
        }
        for row in &views {
            let (_, cmd, _, posed) = cli::parse_args(
                &mut ["render".into(), "meridian.json".into()]
                    .into_iter()
                    .chain(row.clone()),
            )?;
            if idle != posed {
                continue;
            }
            let cli::Command::Render(out, options) = cmd else {
                unreachable!()
            };
            let r = frame::render(&mut scene, &dir.join(&out), &options, Some(&maps))?;
            assert_eq!(r["adapter"]["actual"], "hardware");
            write(dir, out.file_stem().unwrap().to_str().unwrap(), &r);
        }
    }
    Ok(())
}
