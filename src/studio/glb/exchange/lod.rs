//! Progressive, directed endpoint collapses. Mesh definitions, not nodes, own
//! the simplification state: instances, skins and animation channels stay shared.
use super::*;
use bnum::{cast::As, types::I512};
use stream::Stream;
mod compact;
mod features;
mod metrics;
mod motion;
mod topology;
use topology::Surface;

type Rejections = BTreeMap<&'static str, usize>;
type Candidate = (Q, usize, usize, usize);

struct Level {
    target: usize,
    limit: Option<Q>,
}

fn metric(v: &Value, name: &str) -> Result<Q> {
    if !v.is_number() {
        return Err(error(format!("LOD {name} must be a number")));
    }
    serde_json::from_value(v.clone()).map_err(error)
}

fn fields(v: &Value, names: &[&str]) -> Result<()> {
    for k in v
        .as_object()
        .ok_or_else(|| error("expected LOD options object"))?
        .keys()
    {
        if !names.contains(&k.as_str()) {
            return Err(error(format!("unknown LOD option {k}")));
        }
    }
    Ok(())
}

fn limit(v: &Value) -> Result<Option<Q>> {
    let value = v
        .get("max_error_m")
        .map(|x| metric(x, "max_error_m"))
        .transpose()?;
    if value.is_some_and(|x| x < ZERO) {
        return Err(error("LOD max_error_m must be nonnegative"));
    }
    Ok(value)
}

fn plan(options: &Value, original: usize) -> Result<Vec<Level>> {
    let levels = if let Some(items) = options.get("levels") {
        fields(options, &["levels", "max_error_m"])?;
        items
            .as_array()
            .filter(|a| !a.is_empty())
            .ok_or_else(|| error("expected nonempty LOD levels array"))?
            .as_slice()
    } else {
        std::slice::from_ref(options)
    };
    let global = limit(options)?;
    let mut result = Vec::with_capacity(levels.len());
    let mut previous = (original, ZERO);
    for level in levels {
        fields(level, &["target_triangles", "ratio", "max_error_m"])?;
        let target = match (level.get("target_triangles"), level.get("ratio")) {
            (Some(n), None) => number(n, "target_triangles")?,
            (None, ratio) => {
                if ratio.is_none() && options.get("levels").is_some() {
                    return Err(error("each LOD level needs ratio or target_triangles"));
                }
                let ratio = ratio.map_or(Ok(MID), |v| metric(v, "ratio"))?;
                if ratio <= ZERO || ratio > ONE {
                    return Err(error("LOD ratio must be in (0,1]"));
                }
                (num(original) * ratio).round().int().max(1) as usize
            }
            _ => return Err(error("choose either LOD ratio or target_triangles")),
        };
        let bound = limit(level)?.or(global);
        if target == 0 || target > previous.0 || bound.unwrap_or(Q::MAX) < previous.1 {
            return Err(error(format!(
                "LOD targets must be positive and nonincreasing from {original}; max_error_m must be nondecreasing"
            )));
        }
        previous = (target, bound.unwrap_or(Q::MAX));
        result.push(Level {
            target,
            limit: bound,
        });
    }
    Ok(result)
}

// Distances for threshold decisions are exact on the input Q grid. Square
// once with the full 256 fractional bits, then round *up* only for reporting.
fn square(x: Q) -> I512 {
    let v = x.0.as_::<I512>();
    v * v
}
fn distance_squared(a: V3, b: V3) -> Result<I512> {
    let d = a - b;
    square(d.x)
        .checked_add(square(d.y))
        .and_then(|s| s.checked_add(square(d.z)))
        .filter(|&x| d.is_finite() && x <= square(Q::MAX))
        .ok_or_else(|| error("LOD distance outside Q range"))
}
fn upper_distance(s: I512) -> Q {
    let r = s.isqrt();
    Q((r + I512::from(r * r != s)).as_())
}

fn reduce(
    surfaces: &mut [Surface<'_>],
    triangles: &mut usize,
    level: &Level,
) -> Result<Rejections> {
    let limit = level.limit.map(square);
    let mut candidates = vec![];
    let mut rejected = Rejections::new();
    while *triangles > level.target {
        let before = *triangles;
        candidates.clear();
        rejected.clear();
        for (id, surface) in surfaces.iter_mut().enumerate() {
            surface.candidates(id, limit, &mut candidates, &mut rejected)?;
        }
        // Rank both directions independently. A pass uses each cluster at
        // most once so no cost or error budget survives a change of members.
        candidates.sort_unstable();
        for &(_, id, a, b) in &candidates {
            if surfaces[id].collapse(a, b, &mut rejected) {
                *triangles -= 2;
                if *triangles <= level.target {
                    break;
                }
            }
        }
        if *triangles == before {
            break;
        }
    }
    Ok(rejected)
}

pub(super) fn generate(src: &Source, options: &Value, output: &Path) -> Result<Package> {
    if ext(output)? != "glb" {
        return Err(unsupported("generate-lod output must be .glb"));
    }
    let mut surfaces = vec![];
    for (mi, mesh) in list(&src.doc, "meshes")?.iter().enumerate() {
        let start = surfaces.len();
        for (pi, p) in list(mesh, "primitives")?.iter().enumerate() {
            surfaces.push(Surface::new(src, mi, pi, p).map_err(|mut e| {
                e.message = format!("mesh {mi} primitive {pi}: {}", e.message);
                e
            })?);
        }
        features::protect_materials(&mut surfaces[start..]);
    }
    let original = surfaces.iter().map(|s| s.faces.len()).sum::<usize>();
    if original == 0 {
        return Err(error("generate-lod needs triangle geometry"));
    }
    let levels = plan(options, original)?;
    let poses = Pose::samples(src)?;
    for (surface, frames) in surfaces.iter_mut().zip(motion::sample(src, &poses)?) {
        surface.set_frames(frames)?;
    }
    let mut pkg = Package::new(output);
    pkg.report["source_triangles"] = json!(original);
    pkg.report["error_metric"] = json!(
        "source vertex to delivered representative, local metres; pose_error_m is the world maximum over sampled node instances and poses"
    );
    pkg.report["lods"] = json!([]);
    let mut triangles = original;
    let mut changed = false;
    for (i, level) in levels.iter().enumerate() {
        let index = i + 1;
        let path = if i == 0 {
            output.to_path_buf()
        } else {
            output.with_extension(format!("lod{index}.glb"))
        };
        let rejections = reduce(&mut surfaces, &mut triangles, level)?;
        let (mut item, measured) = compact::encode(src, &surfaces, &path)?;
        let report = &mut item.report;
        if level.limit.is_some_and(|x| measured > x) {
            return Err(error(format!(
                "LOD {index}: delivered local or sampled world displacement exceeds max_error_m after binary32 encoding (measured {measured} m)"
            )));
        }
        report["pose_samples"] = json!(poses);
        report["rejections"] = json!(rejections);
        report["path"] = json!(path);
        report["level"] = json!(index);
        report["triangles"] = json!(triangles);
        report["target_triangles"] = json!(level.target);
        report["max_error_m"] = json!(level.limit);
        report["target_reached"] = json!(triangles <= level.target);
        if triangles > level.target {
            let reasons = rejections.keys().copied().collect::<Vec<_>>().join(", ");
            report["stop_reason"] = json!(format!("no admissible collapse: {reasons}"));
        }
        for (id, msg) in list(report, "loss_ids")?
            .iter()
            .zip(list(report, "losses")?)
        {
            if !list(&pkg.report, "loss_ids")?.contains(id) {
                pkg.loss(id.as_str().unwrap(), msg.as_str().unwrap());
            }
        }
        changed |= report["attributes"]["removed_vertex_rows"] != 0;
        push(&mut pkg.report["lods"], item.report);
        pkg.files.append(&mut item.files);
    }
    if changed {
        pkg.loss("topology", "LOD removes vertex rows and remaps triangles; surviving rows are copied before GLB encoding");
    }
    pkg.report["format"] = json!("glb");
    pkg.report["bytes"] = json!(
        pkg.files
            .iter()
            .map(|(_, bytes)| bytes.len())
            .sum::<usize>()
    );
    Ok(pkg)
}
