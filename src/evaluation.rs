//! Read-only paired development measurements. Every view has an explicit
//! common world camera; no auto-framing or train/holdout selection by score.
use crate::fixed::*;
use crate::{
    cli::{Adapter, Focus, Options, Pass, View},
    error::{Error, Result},
    frame,
    maps::Maps,
    scene::Scene,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    reference: PathBuf,
    candidate: PathBuf,
    adapter: Adapter,
    views: Vec<Frame>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    id: String,
    camera: [Q; 5],
    span_m: Q,
    size: u32,
    light_yaw_deg: Q,
    holdout: bool,
    passes: Vec<Pass>,
}
fn bad(s: impl std::fmt::Display) -> Error {
    Error::new("invalid_evaluation", s.to_string())
}
fn validate(j: &Job) -> Result<()> {
    let mut ids = BTreeSet::new();
    if j.views.is_empty() {
        return Err(bad("need at least one declared camera"));
    }
    for v in &j.views {
        if v.id.is_empty()
            || !ids.insert(&v.id)
            || !(64..=4096).contains(&v.size)
            || !v.span_m.is_finite()
            || v.span_m <= ZERO
            || !v.camera.iter().all(|c| c.is_finite())
            || v.camera[4].abs() >= q(90)
            || !v.light_yaw_deg.is_finite()
            || !v.passes.contains(&Pass::Shaded)
            || !v.passes.contains(&Pass::PartId)
            || v.passes
                .iter()
                .map(|p| *p as u32)
                .collect::<BTreeSet<_>>()
                .len()
                != v.passes.len()
        {
            return Err(bad(format!(
                "{} needs a unique name, finite orthographic camera, 64..4096 size, unique passes including shaded and part_id",
                v.id
            )));
        }
    }
    Ok(())
}
fn object(path: &std::path::Path) -> Result<(Scene, Option<Maps>)> {
    let mut scene = Scene::load(path, &Default::default())?;
    crate::skinning::apply(&mut scene, false)?;
    let maps = if scene.bake.is_some() {
        Some(Maps::load(&scene, &scene.maps_path(path))?)
    } else {
        None
    };
    Ok((scene, maps))
}
fn labels(meta: &Value) -> Result<BTreeMap<[u8; 3], String>> {
    meta["parts"]
        .as_object()
        .ok_or_else(|| bad("part ID metadata missing"))?
        .iter()
        .map(|(id, r)| {
            Ok((
                serde_json::from_value(r["color_rgb8"].clone()).map_err(bad)?,
                id.clone(),
            ))
        })
        .collect()
}
fn compare(a: &[u8], b: &[u8], size: usize, ids: Option<(&Value, &Value)>) -> Result<Value> {
    let labels = ids.map(|(x, y)| Ok((labels(x)?, labels(y)?))).transpose()?;
    let mut union = 0usize;
    let mut intersection = 0usize;
    let mut max = ZERO;
    let mut worst = None;
    let mut sum = ZERO;
    let mut weighted = ZERO;
    let mut wrong_id = 0;
    let mut worst_tile = None;
    let mut worst_mean = -ONE;
    let mut per_part = BTreeMap::<String, [usize; 3]>::new();
    for y in (0..size).step_by(8) {
        for x in (0..size).step_by(8) {
            let (mut count, mut sx, mut sy, mut sxx, mut syy, mut sxy, mut local) =
                (ZERO, ZERO, ZERO, ZERO, ZERO, ZERO, ZERO);
            for j in y..(y + 8).min(size) {
                for i in x..(x + 8).min(size) {
                    let k = 4 * (j * size + i);
                    let left = a[k + 3] != 0;
                    let right = b[k + 3] != 0;
                    if !left && !right {
                        continue;
                    }
                    union += 1;
                    intersection += usize::from(left && right);
                    let mut l: [u8; 3] = a[k..k + 3].try_into().unwrap();
                    let mut r: [u8; 3] = b[k..k + 3].try_into().unwrap();
                    if let Some((la, lb)) = &labels {
                        let id_a = left.then(|| &la[&l]);
                        let id_b = right.then(|| &lb[&r]);
                        if id_a != id_b {
                            wrong_id += 1;
                        }
                        if let Some(id) = id_a {
                            let row = per_part.entry(id.clone()).or_default();
                            row[0] += 1;
                            row[2] += usize::from(id_a == id_b);
                        }
                        if let Some(id) = id_b {
                            per_part.entry(id.clone()).or_default()[1] += 1;
                        }
                    }
                    if !left {
                        l = [0; 3];
                    }
                    if !right {
                        r = [0; 3];
                    }
                    let error = (0..3).map(|c| q(l[c].abs_diff(r[c]))).sum::<Q>() / q(3);
                    if error > max || worst.is_none() {
                        max = error;
                        worst = Some([i, j]);
                    }
                    local += error;
                    let lum = |[r, g, b]: [u8; 3]| {
                        q(2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b))
                            / q(2_550_000)
                    };
                    let u = lum(l);
                    let v = lum(r);
                    count += ONE;
                    sx += u;
                    sy += v;
                    sxx += u * u;
                    syy += v * v;
                    sxy += u * v;
                }
            }
            if count > ZERO {
                let u = sx / count;
                let v = sy / count;
                let ssim = (TWO * u * v + (q(1) / q(10000)))
                    * (TWO * (sxy / count - u * v) + (q(9) / q(10000)))
                    / ((u * u + v * v + (q(1) / q(10000)))
                        * ((sxx + syy) / count - u * u - v * v + (q(9) / q(10000))));
                weighted += count * ssim;
                sum += local;
                if local / count > worst_mean {
                    worst_mean = local / count;
                    worst_tile = Some([x, y]);
                }
            }
        }
    }
    if union == 0 {
        return Err(bad("no foreground samples to compare"));
    }
    let mut row = json!({"union":union,"intersection":intersection,"iou":q(intersection)/q(union)});
    if labels.is_some() {
        row["wrong_id_pixels"] = json!(wrong_id);
        row["part_pixel_counts"] = json!(per_part);
        row["columns"] = json!(["reference", "candidate", "same_part_intersection"]);
    } else {
        row["mean_abs_rgb8"] = json!(sum / q(union));
        row["peak_abs_rgb8"] = json!(max);
        row["worst_pixel"] = json!(worst);
        row["worst_block"] = json!({"origin":worst_tile,"mean_abs_rgb8":worst_mean});
        row["foreground_ssim_8x8"] = json!(weighted / q(union));
    }
    Ok(row)
}
pub(crate) fn evaluate(path: &std::path::Path) -> Result<Value> {
    let data = crate::script::read(path)?;
    let j: Job = serde_json::from_value(crate::studio::strict_json(&data)?).map_err(bad)?;
    validate(&j)?;
    let (mut a, ma) = object(&j.reference)?;
    let (mut b, mb) = object(&j.candidate)?;
    let names = |s: &Scene| {
        s.parts
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id.clone(), i))
            .collect::<BTreeMap<_, _>>()
    };
    let left = names(&a);
    let right = names(&b);
    let mut geometry = BTreeMap::new();
    let mut materials = BTreeMap::new();
    let mut missing = vec![];
    let extra = right
        .keys()
        .filter(|k| !left.contains_key(*k))
        .collect::<Vec<_>>();
    for (id, &i) in &left {
        let Some(&n) = right.get(id) else {
            missing.push(id);
            continue;
        };
        let p = &a.parts[i];
        let q = &b.parts[n];
        let x = &a.materials[p.material];
        let y = &b.materials[q.material];
        let bounds = |v: &crate::scene::Part| {
            v.positions()
                .fold((V3::splat(Q::MAX), V3::splat(-Q::MAX)), |(lo, hi), p| {
                    (lo.min(p), hi.max(p))
                })
        };
        let (a0, a1) = bounds(p);
        let (b0, b1) = bounds(q);
        let mm = crate::fixed::q(1000);
        geometry.insert(id,json!({"reference_mm":(a1-a0)*mm,"candidate_mm":(b1-b0)*mm,"min_delta_mm":(b0-a0)*mm,"max_delta_mm":(b1-a1)*mm,"volume_m3":[p.volume,q.volume],"vertices":[p.mesh.positions.len(),q.mesh.positions.len()],
            "triangles":[p.mesh.triangles.len(),q.mesh.triangles.len()]}));
        materials.insert(id,json!({"slot":[x.id,y.id],"roughness":[x.roughness,y.roughness],"metallic":[x.metallic,y.metallic],"opacity":[x.opacity,y.opacity],"srgb":[x.color,y.color]}));
    }
    let mut rows = vec![];
    for v in &j.views {
        a.studio_yaw_deg = Some(v.light_yaw_deg);
        b.studio_yaw_deg = Some(v.light_yaw_deg);
        let mut passes = json!({});
        for &pass in &v.passes {
            if pass.needs_bake() && (ma.is_none() || mb.is_none()) {
                return Err(bad("requested AOV requires maps on both projects"));
            }
            let options = Options {
                motion: None,
                clip: None,
                only: vec![],
                through_glass: false,
                adapter: j.adapter,
                pass,
                view: View::Macro,
                size: v.size,
                focus: Focus {
                    camera: Some(v.camera),
                    span: Some(v.span_m),
                    ..Default::default()
                },
            };
            let (l, x) = frame::capture(&a, &j.reference, &options, ma.as_ref())?;
            let (r, y) = frame::capture(&b, &j.candidate, &options, mb.as_ref())?;
            if l["views"][0]["camera"] != r["views"][0]["camera"] || l["adapter"] != r["adapter"] {
                return Err(bad("camera or device differs"));
            }
            let mut metrics = compare(
                &x,
                &y,
                v.size as usize,
                (pass == Pass::PartId).then_some((&l, &r)),
            )?;
            metrics["readback_hashes"] = json!([
                crate::material::fingerprint(&x).to_string(),
                crate::material::fingerprint(&y).to_string()
            ]);
            metrics["adapter"] = l["adapter"].clone();
            passes[serde_json::to_value(pass).unwrap().as_str().unwrap()] = metrics;
        }
        rows.push(json!({"id":v.id,"camera":v.camera,"span_m":v.span_m,"light_yaw_deg":v.light_yaw_deg,"size":v.size,
            "holdout":v.holdout,"passes":passes}));
    }
    Ok(
        json!({"reference":j.reference,"candidate":j.candidate,"reference_hash":a.fingerprint.to_string(),"candidate_hash":b.fingerprint.to_string(),
       "policy_hash":crate::material::fingerprint(&data).to_string(),"missing":missing,"extra":extra,"space":geometry,"materials":materials,"views":rows,
       "scope":"paired native bind geometry and real full-scene readbacks; holdout views never optimize","quality_status":"not_checked","alignment_status":"not_checked","verified":false}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_blocks_and_single_pixel_error() {
        for side in [1, 7, 8, 9, 17, 31] {
            let mut a = vec![0u8; 4 * side * side];
            assert!(compare(&a, &a, side, None).is_err());
            for pixel in a.as_chunks_mut::<4>().0 {
                pixel[3] = 255;
            }
            let mut b = a.clone();
            let equal = compare(&a, &b, side, None).unwrap();
            assert_eq!(equal["foreground_ssim_8x8"], 1);
            b[4 * (side * side - 1)] = 255;
            for (x, y) in [(&a, &b), (&b, &a)] {
                let result = compare(x, y, side, None).unwrap();
                assert_eq!(result["peak_abs_rgb8"], 85);
                assert_eq!(result["worst_pixel"], json!([side - 1, side - 1]));
                assert_eq!(result["mean_abs_rgb8"], json!(q(85) / q(side * side)));
                assert!(
                    serde_json::from_value::<Q>(result["foreground_ssim_8x8"].clone()).unwrap()
                        < ONE
                );
            }
        }
    }
}
