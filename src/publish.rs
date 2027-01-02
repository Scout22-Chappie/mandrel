//! One solve for an atlas bake, embedded export and camera schedule.
use crate::{
    bake,
    cli::{self, Command},
    error::{Error, Result},
    export, frame,
    maps::Maps,
    morph,
    scene::Scene,
    skinning,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Schedule {
    args: Vec<String>,
    export: PathBuf,
    bind_export: Option<PathBuf>,
    phases: Option<Vec<Option<crate::fixed::Q>>>,
    views: Vec<Vec<String>>,
    #[serde(default)]
    idle_views: bool,
}
pub fn publish(path: &str, file: &str) -> Result<Value> {
    let invalid = |m: &str| Error::new("invalid_schedule", m);
    let input = Path::new(file);
    let plan: Schedule =
        serde_json::from_slice(&fs::read(input).map_err(|e| Error::file(input, e))?)
            .map_err(|e| invalid(&e.to_string()))?;
    let parse = |command: &str, args: Vec<String>| {
        cli::parse_args(
            &mut [command.to_owned(), path.to_owned()]
                .into_iter()
                .chain(args),
        )
    };
    let (spec, cmd, values, _) = parse("bake", plan.args.clone())?;
    let Command::Bake(adapter) = cmd else {
        unreachable!()
    };
    if plan.phases.as_ref().is_some_and(|v| {
        plan.idle_views
            || v.len() != plan.views.len()
            || v.iter()
                .flatten()
                .any(|t| !(crate::fixed::ZERO..=crate::fixed::ONE).contains(t))
    }) || plan.bind_export.as_ref() == Some(&plan.export)
    {
        return Err(invalid(
            "distinct exports, one normalized phase per view, no idle override",
        ));
    }
    let mut jobs = vec![];
    for row in plan.views {
        let (_, cmd, pose, idle) = parse("render", plan.args.iter().cloned().chain(row).collect())?;
        let Command::Render(dest, opts) = cmd else {
            unreachable!()
        };
        if pose != values
            || idle
            || opts.motion.is_some()
            || jobs.iter().any(|(v, _, _)| v == &dest)
        {
            return Err(invalid("expected distinct stills in the baked pose"));
        }
        let phase = plan.phases.as_ref().and_then(|v| v[jobs.len()]);
        if phase.is_some() && opts.focus.morph.is_some() {
            return Err(invalid("a sampled phase includes all expressions"));
        }
        jobs.push((dest, opts, phase));
    }
    let mut scene = Scene::load(&spec, &values)?;
    if scene.motion.is_some() || scene.bake.is_none() {
        return Err(invalid(
            "expected a textured asset without rigid assembly motion",
        ));
    }
    let skin = skinning::apply(&mut scene, false)?;
    let dir = scene.maps_path(&spec);
    let baked = bake::evaluate(&scene, Some(&dir), adapter)?;
    let maps = Maps::load(&scene, &dir)?;
    let exported = export::export(&scene, &plan.export, Some(&maps))?;
    if let Some(path) = plan.bind_export {
        fs::write(
            &path,
            export::binary(
                &scene,
                Some(&maps),
                false,
                crate::storage::Encoding::for_path(&path)?,
            )?,
        )
        .map_err(|e| Error::file(&path, e))?;
    }
    let mut report = scene.report();
    report["quality_status"] = json!("not_checked");
    report["skinning"] = skin;
    report["params"] = json!(scene.pose.values);
    report["maps_dir"] = json!(dir);
    if plan.idle_views {
        skinning::apply(&mut scene, true)?;
    }
    let mut frames = vec![];
    for (dest, opts, phase) in jobs {
        let bounds = scene.bounds;
        // Retain only the attributes changed by the requested expression.
        let mut saved = vec![];
        if phase.is_some() || opts.focus.morph.is_some() {
            for (i, p) in scene.parts.iter().enumerate() {
                if phase.is_some()
                    || scene.morphs.get(&p.id).is_some_and(|v| {
                        v.iter()
                            .any(|t| t.name == opts.focus.morph.as_ref().unwrap().0)
                    })
                {
                    saved.push((
                        i,
                        (p.bounds, p.volume, p.aspect, p.worst_face),
                        p.mesh.positions.clone(),
                        p.mesh
                            .triangles
                            .iter()
                            .map(|t| t.normals)
                            .collect::<Vec<_>>(),
                        scene.uv.parts[i]
                            .iter()
                            .map(|f| f.tangent)
                            .collect::<Vec<_>>(),
                    ));
                }
            }
            if let Some((name, w)) = &opts.focus.morph {
                morph::apply(&mut scene, name, *w)?;
            } else {
                skinning::apply_at(&mut scene, phase)?;
            }
        }
        frames.push(frame::render(&mut scene, &dest, &opts, Some(&maps))?);
        scene.bounds = bounds;
        for (i, metrics, pts, n, t) in saved {
            if let Some(targets) = scene.morphs.get_mut(&scene.parts[i].id) {
                for m in targets {
                    m.sampled = crate::fixed::ZERO;
                }
            }
            let p = &mut scene.parts[i];
            (p.bounds, p.volume, p.aspect, p.worst_face) = metrics;
            let mesh = &mut scene.parts[i].mesh;
            mesh.positions = pts;
            for (f, n) in mesh.triangles.iter_mut().zip(n) {
                f.normals = n
            }
            for (f, t) in scene.uv.parts[i].iter_mut().zip(t) {
                f.tangent = t
            }
        }
    }
    Ok(json!({"bake":baked,"inspect":report,"export":exported,"frames":frames}))
}
