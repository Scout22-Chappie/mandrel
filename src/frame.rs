use crate::fixed::q;
use crate::{
    cli::{Options, Pass},
    error::{Error, Result},
    render::Renderer,
    scene::Scene,
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs::File, io::BufWriter, path::Path};

pub fn render(
    scene: &mut Scene,
    path: &Path,
    opts: &Options,
    maps: Option<&crate::maps::Maps>,
) -> Result<Value> {
    let _perf = crate::perf::span("render_ns");
    if let Some(sample) = opts.focus.sample {
        let mut renderer = Renderer::new(scene, opts, maps)?;
        renderer.draw(opts.pass)?;
        let pixels = renderer.linear.take().unwrap();
        let channels = if opts.focus.rgb { 3 } else { 4 };
        let image = crate::precision::Image::quantize(
            renderer.width,
            renderer.height,
            channels,
            sample,
            &pixels,
        )?;
        let semantic = serde_json::to_value(opts.pass).unwrap();
        let data = image.encode(semantic.as_str().unwrap())?;
        let mut max = 0;
        let mut at = [0; 3];
        for (i, (p, v)) in pixels.iter().zip(&image.pixels).enumerate() {
            for c in 0..channels {
                let decoded = sample.fixed(v[c]).ok_or_else(|| {
                    crate::precision::bad(format!(
                        "master encoding at pixel {i} channel {c} exceeds Q31.32"
                    ))
                })?;
                let delta = p[c].abs_diff(decoded);
                if delta > max {
                    max = delta;
                    at = [i % renderer.width as usize, i / renderer.width as usize, c];
                }
            }
        }
        let foreground = pixels.iter().filter(|p| p[3] != 0).count();
        if foreground == 0 {
            return Err(Error::new("empty_frame", "no visible master samples"));
        }
        crate::precision::atomic(path, &data)?;
        return Ok(
            json!({"output":path,"width":renderer.width,"height":renderer.height,"adapter":renderer.gpu.info,
        "sample":sample,"pass":opts.pass,"channels":channels,"space":"linear","alpha":if channels==4{"straight"}else{"absent"},"max_error_q32":max,"xyc":at,"lossy":max!=0||channels==3,
        "foreground_pixels":foreground,"bake_key":maps.map(|m|&m.key),"dxil":format!("{:016x}",renderer.dxil),"fingerprint":format!("{:016x}",crate::material::fingerprint(&data))}),
        );
    }
    let Some((name, a, b, n)) = &opts.motion else {
        let (report, rgb) = tile(scene, path, opts, maps)?;
        let w = report["width"].as_u64().unwrap() as u32;
        let h = report["height"].as_u64().unwrap() as u32;
        save_png(path, w, h, &rgb).map_err(|e| Error::file(path, e))?;
        return Ok(report);
    };
    let n = *n;
    let rig = scene
        .motion
        .as_ref()
        .ok_or_else(|| Error::new("invalid_motion", "no motion defined"))?;
    if &rig.param != name
        || ![a, b]
            .iter()
            .all(|v| (rig.range[0]..=rig.range[1]).contains(*v))
        || a == b
    {
        return Err(Error::new(
            "invalid_motion",
            format!("expected {} in {:?}", rig.param, rig.range),
        ));
    }
    rig.scan(&scene.parts)?;
    let mut frames = Vec::new();
    let mut sheet = Vec::new();
    let mut w = 0;
    let mut h = 0;
    for i in 0..n {
        let t = if i + 1 == n {
            *b
        } else {
            a.lerp(*b, q(i) / q(n - 1))
        };
        scene.set_motion(t)?;
        let (mut frame, rgb) = tile(scene, path, opts, maps)?;
        w = frame["width"].as_u64().unwrap() as usize;
        h = frame["height"].as_u64().unwrap() as usize;
        if i == 0 {
            sheet.resize(w * h * n * 3, 0);
        }
        for (row, pixels) in rgb.chunks_exact(3 * w).enumerate() {
            let start = (row * n + i) * 3 * w;
            sheet[start..start + 3 * w].copy_from_slice(pixels);
        }
        frame["t"] = json!(t);
        frames.push(frame);
    }
    save_png(path, (w * n) as u32, h as u32, &sheet).map_err(|e| Error::file(path, e))?;
    Ok(json!({"output":path,"width":w*n,"height":h,"parameter":name,"frames":frames}))
}
fn tile(
    scene: &Scene,
    path: &Path,
    opts: &Options,
    maps: Option<&crate::maps::Maps>,
) -> Result<(Value, Vec<u8>)> {
    let (report, rgba) = capture(scene, path, opts, maps)?;
    let rgb = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|px| [px[0], px[1], px[2]])
        .collect();
    Ok((report, rgb))
}
pub(crate) fn capture(
    scene: &Scene,
    path: &Path,
    opts: &Options,
    maps: Option<&crate::maps::Maps>,
) -> Result<(Value, Vec<u8>)> {
    let mut renderer = Renderer::new(scene, opts, maps)?;
    renderer.draw(opts.pass)?;
    let rgba = renderer.readback()?;
    let width = renderer.width;
    let total = width * renderer.height;
    let mut foreground = 0u32;
    let mut views = Vec::new();
    let mut counts = vec![BTreeMap::new(); scene.parts.len()];
    let labels: BTreeMap<_, _> = renderer
        .colors
        .iter()
        .copied()
        .enumerate()
        .map(|(i, c)| (c, i))
        .collect();

    // Coverage is emitted by the pixel shader in alpha. Test it separately
    // from RGB: the background of a shaded frame is itself non-black.
    for cam in &renderer.cameras {
        let [x, y, w, h] = cam.tile;
        let mut covered = 0u32;
        let mut lit = 0u32;
        let mut per_part = vec![0u32; scene.parts.len()];
        for row in y..y + h {
            let start = ((row * width + x) * 4) as usize;
            for px in rgba[start..start + (w * 4) as usize].as_chunks::<4>().0 {
                if px[3] == 0 {
                    continue;
                }
                covered += 1;
                let rgb = [px[0], px[1], px[2]];
                lit += u32::from(rgb != [0; 3]);
                if opts.pass == Pass::PartId {
                    let i = labels.get(&rgb).ok_or_else(|| {
                        Error::new(
                            "invalid_part_color",
                            format!("{}: unexpected RGB {rgb:?} at row {row}", cam.name),
                        )
                    })?;
                    per_part[*i] += 1;
                }
            }
        }
        if covered == 0
            || (lit == 0
                && matches!(
                    opts.pass,
                    Pass::Shaded | Pass::Wireframe | Pass::Normal | Pass::Depth | Pass::PartId
                ))
        {
            return Err(Error::new(
                "empty_frame",
                format!(
                    "{}: {covered} covered pixels, no non-black fragments on {}",
                    cam.name, renderer.gpu.info.name
                ),
            ));
        }
        foreground += covered;
        for (view_counts, n) in counts.iter_mut().zip(per_part) {
            view_counts.insert(cam.name, n);
        }
        views.push(
            json!({"camera":cam, "foreground_pixels":covered, "nonblack_foreground_pixels":lit}),
        );
    }
    let mut report = json!({
        "output":path,"adapter":renderer.gpu.info, "pass":opts.pass, "view":opts.view,
        "width":width,"height":renderer.height,"views":views, "foreground_pixels":foreground, "samples_per_pixel":opts.pass.samples(),
        "foreground_fraction":q(foreground)/q(total)
    });
    if scene.groomed() {
        report["hair"] = json!({"alpha_to_coverage":opts.pass==Pass::Shaded,"msaa_samples":opts.pass.samples(),"raster_scale":if opts.pass==Pass::Shaded{2}else{1},"cutoff":q(38)/q(100),"sorted":false});
    }
    if let Some(maps) = maps {
        report["bake_key"] = json!(maps.key);
    }
    if let Some(plane) = opts.clip {
        report["clip"] = json!(plane);
        report["sections"] = renderer.sections;
    }
    if !opts.only.is_empty() {
        report["only"] = json!(opts.only);
    }
    if opts.pass == Pass::Shaded {
        report["lighting"] = match scene.studio_yaw_deg {
            Some(yaw) => {
                json!({"brdf":"Cook-Torrance GGX","hdr":"procedural_studio","yaw_deg":yaw,"specular_levels":7,"mirror_size":[1024,512],"multiple_scattering":true})
            }
            None => {
                json!({"brdf":"Cook-Torrance GGX","hdr":"studio_small_08_1k","specular_levels":7,"mirror_size":[1024,512],"multiple_scattering":true})
            }
        };
    }
    if let Some((id, _)) = &opts.focus.spot {
        report["lighting"]["spot"] =
            json!({"part_id":id,"parameters":renderer.spot,"shadows":false});
    }
    if let Some(material) = &opts.focus.downlights {
        report["lighting"]["downlights"] = json!({"material":material,"xyz_length":renderer.fixtures,"depth_map_size":crate::render::SHADOW_TILE});
    } else if !renderer.fixtures.is_empty() && opts.pass == Pass::Shaded {
        report["lighting"]["fixture_material"] = json!(opts.focus.fixtures);
        report["lighting"]["point_sources_xyz_length"] = json!(renderer.fixtures);
    }
    if opts.pass == Pass::PartId {
        report["through_glass"] = json!(opts.through_glass);
        let mut parts = BTreeMap::new();
        for ((p, color), per_view) in scene.parts.iter().zip(&renderer.colors).zip(counts) {
            let pixels: u32 = per_view.values().sum();
            parts.insert(
                &p.id,
                json!({
                    "color_rgb8":color, "visible_pixels":pixels, "pixels_by_view":per_view,
                    "frame_fraction":q(pixels)/q(total),
                    "foreground_fraction":q(pixels)/q(foreground),
                }),
            );
        }
        report["parts"] = json!(parts);
    }
    Ok((report, rgba))
}

fn save_png(
    path: &Path,
    width: u32,
    height: u32,
    rgb: &[u8],
) -> std::result::Result<(), png::EncodingError> {
    let _perf = crate::perf::span("png_ns");
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgb)?;
    writer.finish()
}
