mod adapter;
mod assembly;
mod bake;
mod bevel;
mod bmesh;
mod camera;
mod cli;
mod cloth;
mod compute;
mod condition;
mod contact;
mod csg;
mod cut;
mod d3d;
mod diffusion;
mod digest;
mod edit;
mod error;
mod evaluation;
#[cfg(test)]
#[path = "../tests/exact/mod.rs"]
mod exact;
mod export;
mod feedback;
mod field_mesh;
mod fit;
mod fixed;
mod frame;
#[cfg(test)]
mod geometry_tests;
mod gpu_fixed;
mod graph;
mod graph_audit;
mod guide;
mod hair;
mod human;
mod ibl;
mod ibl_kernel;
mod import;
mod incremental;
mod integer;
mod lathe;
mod legacy_numeric;
mod loft;
mod lscm;
#[cfg(test)]
mod machining_tests;
mod maps;
mod material;
mod mcp;
mod mesh;
mod morph;
mod motion;
#[cfg(test)]
mod optics_test;
mod panel;
mod parametric;
#[cfg(test)]
mod parametric_tests;
mod params;
mod perf;
mod planar;
mod precision;
mod preview;
mod publish;
mod quality_gate;
mod quality_profile;
mod query;
#[cfg(test)]
mod rebuild_tests;
mod relief;
mod render;
mod resolve;
mod sample;
mod sampler;
mod scene;
mod script;
mod script_numeric;
mod sdf;
mod section;
mod shader_cache;
mod skinning;
mod solid;
mod species;
mod stencil;
mod stock;
mod storage;
mod studio;
mod subdiv;
mod sweep;
mod texel;
mod texture_stats;
mod trace;
#[cfg(test)]
mod travel_tests;
mod uv;
mod uv_address;
mod visibility;
mod wrap;

use cli::Command;
use error::Result;
const PRODUCT: &str = "Mandrel";
const MACHINE: &str = env!("CARGO_PKG_NAME");

// Batch stills share the exact evaluated scene, texture set and validation.
// Motion would mutate the scene and is intentionally a separate command.
fn render_set(spec: String, file: String) -> Result<serde_json::Value> {
    let invalid = |m| error::Error::new("invalid_views", m);
    let data =
        std::fs::read(&file).map_err(|e| error::Error::file(std::path::Path::new(&file), e))?;
    let rows: Vec<Vec<String>> =
        serde_json::from_slice(&data).map_err(|e| invalid(format!("{file}: {e}")))?;
    if rows.is_empty() {
        return Err(invalid("empty render list".to_owned()));
    }
    let mut jobs = vec![];
    let mut pose = None;
    for row in rows {
        let (_, command, overrides, idle) =
            cli::parse_args(&mut ["render".into(), spec.clone()].into_iter().chain(row))?;
        let Command::Render(out, opts) = command else {
            unreachable!()
        };
        if opts.focus.maps_from.is_some()
            || pose.get_or_insert_with(|| overrides.clone()) != &overrides
            || opts.motion.is_some()
            || opts.focus.morph.is_some()
            || jobs.iter().any(|(_, p, _, _)| p == &out)
        {
            return Err(invalid(
                "expected distinct outputs and one parameter set without motion, morph or external maps".to_owned(),
            ));
        }
        jobs.push((jobs.len(), out, opts, idle));
    }
    let path = std::path::Path::new(&spec);
    let mut scene = scene::Scene::load(path, &pose.unwrap())?;
    let maps = scene
        .bake
        .as_ref()
        .map(|_| maps::Maps::load(&scene, &scene.maps_path(path)))
        .transpose()?;
    // Posing deforms the evaluated mesh in place. Render bind jobs
    // first, then apply the action once, keeping reports in input order.
    if scene.rig.is_none() && jobs.iter().any(|j| j.3) {
        return Err(error::Error::new(
            "invalid_pose",
            "idle requires a skeleton",
        ));
    }
    let mut result = vec![serde_json::Value::Null; jobs.len()];
    jobs.sort_by_key(|j| j.3);
    let mut posed = false;
    for (i, dest, opts, idle) in jobs {
        if idle && !posed {
            skinning::apply(&mut scene, true)?;
            posed = true;
        }
        let mut report = frame::render(&mut scene, &dest, &opts, maps.as_ref())?;
        if scene.rig.is_some() {
            report["pose"] = serde_json::json!(if idle { "idle" } else { "bind" });
        }
        result[i] = report;
    }
    Ok(serde_json::Value::Array(result))
}

fn run() -> Result<serde_json::Value> {
    let args: Vec<_> = std::env::args().collect();
    if args
        .get(1)
        .is_some_and(|op| studio::exchange::game::is_cli(op))
    {
        return studio::exchange::game::cli(&args[1..]);
    }
    if args.get(1).is_some_and(|op| studio::discovery::direct(op)) {
        return studio::discovery::cli(&args[1..]);
    }
    if args
        .get(1)
        .is_some_and(|s| s == "exchange" || s == "convert")
    {
        return studio::exchange::cli(&args[2..]);
    }
    if args.len() == 3 && args[1] == "texture" {
        return precision::job(args[2].as_ref());
    }
    if args.get(1).is_some_and(|x| x == "integer") {
        return integer::run(&args[2..]);
    }
    if args.get(1).is_some_and(|x| x == "evaluate-pair") {
        if args.len() != 3 {
            return Err(error::Error::new(
                "invalid_arguments",
                "evaluate-pair job.json",
            ));
        }
        return evaluation::evaluate(args[2].as_ref());
    }
    if args.get(1).is_some_and(|x| x == "check-alignment") {
        return studio::check_alignment(&args[2..]);
    }
    if args.get(1).is_some_and(|x| x == "studio") {
        return studio::cli(&args[2..]);
    }
    if args.get(1).is_some_and(|x| x == "fit" || x == "landmarks") {
        return match args[1].as_str() {
            "landmarks" if args.len() == 4 => fit::landmarks(args[2].as_ref(), &args[3]),
            "fit" if args.len() == 6 && args[4] == "-o" => {
                fit::fit(args[2].as_ref(), args[3].as_ref(), args[5].as_ref())
            }
            _ => Err(error::Error::new("invalid_fit", cli::HELP)),
        };
    }
    if args.get(1).is_some_and(|x| x == "swatch") {
        if args.len() != 5 || args[3] != "-o" || !args[4].ends_with(".png") {
            return Err(error::Error::new("invalid_swatch", cli::HELP));
        }
        return script::swatch(args[2].as_ref(), args[4].as_ref());
    }
    if args.get(1).is_some_and(|x| x == "publish") {
        if args.len() != 4 {
            return Err(error::Error::new("invalid_schedule", cli::HELP));
        }
        return publish::publish(&args[2], &args[3]);
    }
    if args.get(1).is_some_and(|x| x == "render-set") {
        if args.len() != 4 {
            return Err(error::Error::new("invalid_views", cli::HELP));
        }
        return render_set(args[2].clone(), args[3].clone());
    }
    let (path, cmd, overrides, idle) = cli::parse()?;
    let scene = if legacy_check(&cmd) {
        let source = script::source(&path)?;
        quality_gate::raw_cages(
            source
                .root
                .as_object()
                .ok_or_else(|| error::Error::new("invalid_spec", "expected scene object"))?,
        )?;
        scene::Scene::from_source(source, &path, &overrides)?
    } else {
        scene::Scene::load(&path, &overrides)?
    };
    execute(scene, path, cmd, idle)
}
fn legacy_check(cmd: &Command) -> bool {
    matches!(cmd, Command::Check { profile, .. } if profile.as_ref().is_none_or(|p| p.legacy()))
}

fn inspection(
    scene: &scene::Scene,
    path: &std::path::Path,
    pose: serde_json::Value,
) -> Result<serde_json::Value> {
    let mut report = scene.report();
    if let Some(rig) = &scene.motion {
        report["motion"] = rig.scan(&scene.parts)?;
    }
    if !pose.is_null() {
        report["skinning"] = pose;
    }
    if !scene.pose.values.is_empty() && scene.bake.is_some() {
        report["maps_dir"] = serde_json::json!(scene.maps_path(path));
    }
    Ok(report)
}
fn execute(
    mut scene: scene::Scene,
    path: std::path::PathBuf,
    cmd: Command,
    idle: bool,
) -> Result<serde_json::Value> {
    execute_scene(&mut scene, path, cmd, idle)
}
// The MCP connection owns its evaluated scene. Only non-mutating bind-pose
// requests borrow that revision. Posed and animated requests use a new scene.
fn execute_scene(
    scene: &mut scene::Scene,
    path: std::path::PathBuf,
    cmd: Command,
    idle: bool,
) -> Result<serde_json::Value> {
    if matches!(
        cmd,
        Command::Bake(_)
            | Command::Check {
                adapter: Some(_),
                ..
            }
    ) && let Some(rig) = &scene.motion
        && scene.pose.values[&rig.param] != rig.range[0]
    {
        return Err(error::Error::new(
            "invalid_motion",
            "bake a rigid animation at its reference pose",
        ));
    }
    let maps_dir = scene.maps_path(&path);
    let quality = if let Command::Check {
        geometry_only,
        adapter,
        profile,
    } = &cmd
    {
        if let Some(p) = profile.as_ref().filter(|p| !p.legacy()) {
            Some(serde_json::json!({"profile":p.audit(scene, &maps_dir, *geometry_only)?}))
        } else {
            let mut audit = quality_gate::geometry(scene)?;
            audit["formal"] = serde_json::json!(quality_gate::formal(scene));
            if !geometry_only && scene.bake.is_none() {
                let biggest = scene
                    .parts
                    .iter()
                    .max_by_key(|p| p.mesh.positions.len())
                    .unwrap();
                return Err(
                    error::Error::new("perfunctory_texture", "missing PBR atlas").part(&biggest.id),
                );
            }
            if let Some(adapter) = adapter {
                audit["gpu"] = bake::evaluate(scene, None, *adapter)?;
            } else if !geometry_only {
                let stored = maps::Maps::load(scene, &maps_dir)?;
                audit["textures"] = quality_gate::saved(scene, &stored)?;
            }
            Some(audit)
        }
    } else {
        None
    };
    let need_maps = match &cmd {
        Command::Render(_, opts) => {
            scene.groomed()
                || !matches!(
                    opts.pass,
                    cli::Pass::Wireframe
                        | cli::Pass::Depth
                        | cli::Pass::Normal
                        | cli::Pass::ViewNormal
                        | cli::Pass::PartId
                        | cli::Pass::UvChecker
                )
        }
        Command::Preview(..) => true,
        Command::Export(_, without_maps, _, _) => {
            !without_maps
                && scene.bake.is_some()
                && maps_dir
                    .try_exists()
                    .map_err(|e| error::Error::file(&maps_dir, e))?
        }
        Command::Inspect | Command::Check { .. } | Command::Bake(_) => false,
    };
    let maps = if let Command::Render(_, opts) = &cmd
        && let Some(file) = &opts.focus.maps_from
    {
        if !need_maps || scene.bake.as_ref().is_none_or(|b| b.precision.is_none()) {
            return Err(precision::bad(
                "--maps-from requires a texture pass and bake.precision",
            ));
        }
        Some(maps::Maps::embedded(scene, file)?)
    } else if need_maps && scene.bake.is_some() {
        Some(maps::Maps::load(scene, &maps_dir)?)
    } else {
        None
    };
    if let Command::Render(_, opts) = &cmd
        && let Some((name, w)) = &opts.focus.morph
    {
        morph::apply(scene, name, *w)?;
    }
    let mut pose = skinning::apply(scene, idle)?;
    let mut result = match cmd {
        Command::Bake(adapter) => bake::evaluate(scene, Some(&maps_dir), adapter),
        Command::Inspect | Command::Check { .. } => inspection(scene, &path, pose.take()),
        Command::Export(dest, without_maps, error_pm, options) => {
            if maps.is_some()
                && dest
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case("stl") || s.eq_ignore_ascii_case("ply"))
            {
                return Err(error::Error::new(
                    "invalid_output",
                    "STL and PLY cannot carry baked maps; use --without-maps",
                ));
            }
            let mut result = match error_pm {
                Some(limit) => export::nanometres(scene, &dest, limit)?,
                None if options.preset.is_some()
                    || options.dry_run
                    || options.strict
                    || options.allow_loss =>
                {
                    let bytes = export::binary(scene, maps.as_ref(), true, storage::Encoding::Mgb)?;
                    studio::exchange::native(bytes, &path, &dest, options)?
                }
                None => export::export(scene, &dest, maps.as_ref())?,
            };
            result["verified"] = serde_json::json!(false);
            result["textures"] = serde_json::json!(if without_maps {
                "excluded"
            } else if maps.is_some() {
                "baked"
            } else if scene.bake.is_some() {
                "not_baked"
            } else {
                "untextured"
            });
            Ok(result)
        }
        Command::Render(dest, opts) => frame::render(scene, &dest, &opts, maps.as_ref()),
        Command::Preview(opts, once, fps) => {
            preview::preview(scene, &opts, once, fps, maps.as_ref())
        }
    }?;
    if let Some(q) = quality {
        result["quality_gate"] = q;
        result["quality_status"] = serde_json::json!("pass");
    } else {
        result["quality_status"] = serde_json::json!("not_checked");
    }
    if !pose.is_null() {
        result["skinning"] = pose;
    }
    if !scene.pose.values.is_empty() {
        result["params"] = serde_json::json!(scene.pose.values);
        if scene.bake.is_some() {
            result["maps_dir"] = serde_json::json!(maps_dir);
        }
    }
    Ok(result)
}

fn main() -> std::process::ExitCode {
    let _devices = studio::DeviceScope;
    let _renderer = compute::DeviceScope::enter();
    if std::env::args().len() == 2 {
        match std::env::args().nth(1).as_deref() {
            Some("skills") => {
                print!("{}", guide::SKILL);
                return std::process::ExitCode::SUCCESS;
            }
            Some("--help" | "-h") => {
                println!("{}", cli::HELP);
                return std::process::ExitCode::SUCCESS;
            }
            Some("--version" | "-V") => {
                println!("{MACHINE} {}", env!("CARGO_PKG_VERSION"));
                return std::process::ExitCode::SUCCESS;
            }
            Some("mcp") => return mcp::serve(),
            _ => {}
        }
    }
    match run() {
        Ok(result) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&result).expect("JSON report")
            );
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{}", serde_json::json!({"error": error}));
            std::process::ExitCode::FAILURE
        }
    }
}
