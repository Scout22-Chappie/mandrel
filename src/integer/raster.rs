use super::*;
use crate::d3d::{self, Gpu};
use num_integer::Integer;
use windows::{
    Win32::Graphics::{
        Direct3D11::{D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_UNORDERED_ACCESS},
        Dxgi::Common::DXGI_FORMAT_R32_UINT,
    },
    core::s,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct View {
    size: [u32; 2],
    origin_nm: Option<[i64; 2]>,
    step_nm: Option<i64>,
    perspective: Option<camera::Perspective>,
    #[serde(default)]
    pass: Pass,
    samples: Option<u32>,
    depth_nm: Option<[i64; 2]>,
    adapter: Adapter,
    path: PathBuf,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Pass {
    #[default]
    BaseColor,
    PartId,
    WorldNormal,
    Depth,
}

fn clip(lo: &mut Z, hi: &mut Z, origin: Z, slope: &Z) {
    if slope.is_positive() {
        *lo = std::mem::take(lo).max((-origin).div_ceil(slope));
    } else if slope.is_negative() {
        *hi = std::mem::take(hi).min((-origin).div_floor(slope));
    } else if origin.is_negative() {
        *hi = Z::from(-1);
    }
}

struct Raster {
    width: u32,
    rows: Vec<Vec<u32>>,
    bits: usize,
    count: usize,
}
impl Raster {
    fn triangle(&mut self, plane: camera::Projection, color: u32) -> Result<()> {
        let mut start = Z::zero();
        let mut end = Z::from(self.rows.len() - 1);
        for [base, dx, dy] in &plane.edges {
            let top = if dx.is_positive() {
                base + dx * (self.width - 1)
            } else {
                base.clone()
            };
            clip(&mut start, &mut end, top, dy);
        }
        if start > end {
            return Ok(());
        }
        let [constant, dx, dy] = plane.numerator;
        let descending = dx.is_negative();
        let slope = dx.abs();
        let limbs = self.bits.div_ceil(16) + 4;
        for (iy, row) in self
            .rows
            .iter_mut()
            .enumerate()
            .take(end.to_usize().unwrap() + 1)
            .skip(start.to_usize().unwrap())
        {
            let mut lo = Z::zero();
            let mut hi = Z::from(self.width - 1);
            for [b, x, y] in &plane.edges {
                clip(&mut lo, &mut hi, b + y * iy, x);
            }
            if lo > hi {
                continue;
            }
            self.count += 1;
            if self.count > 1_000_000 || self.count * (limbs + 4) > 33_554_432 {
                return Err(limit(
                    "scanline span buffer exceeds one million spans or 128 MiB",
                ));
            }
            let base = &constant + &dy * iy + &dx * if descending { &hi } else { &lo };
            row.extend([
                lo.to_u32().unwrap(),
                hi.to_u32().unwrap(),
                descending.into(),
                color,
            ]);
            let index = row.len();
            row.resize(index + limbs, 0);
            for (i, n) in [&base, &slope].into_iter().enumerate() {
                if i == 1 && lo == hi {
                    break;
                }
                let fixed = (n << self.bits) / &plane.denominator;
                if fixed.is_negative() || fixed.bits() > 16 * limbs as u64 {
                    return Err(limit("depth coefficient outside proved range"));
                }
                for (j, bytes) in fixed.to_bytes_le().1.chunks(2).enumerate() {
                    let mut word = [0u8; 2];
                    word[..bytes.len()].copy_from_slice(bytes);
                    row[index + j] |= u32::from(u16::from_le_bytes(word)) << (16 * i);
                }
            }
        }
        Ok(())
    }
}
fn shader(
    gpu: &Gpu,
    limbs: usize,
) -> Result<(
    windows::Win32::Graphics::Direct3D11::ID3D11ComputeShader,
    BTreeSet<String>,
)> {
    let blob = d3d::compile(
        format!("#define LIMBS {limbs}\n{}", include_str!("raster.hlsl")).as_bytes(),
        s!("integer/raster.hlsl"),
        s!("main"),
        s!("cs_5_0"),
    )?;
    let ops = d3d::integer_instructions(gpu, &blob)?;
    Ok((gpu.compute(&blob)?, ops))
}

enum Lens {
    Perspective(Box<camera::Camera>),
    Ortho([i64; 2], i64),
}
pub(super) fn draw(asset: &Asset, view: View) -> Result<(Value, PathBuf, Vec<u8>)> {
    let [w, h] = view.size;
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || w * h > 67_108_864 {
        return Err(bad("size 1..16384, at most 67108864 pixels"));
    }
    let factor = match (view.samples, view.pass) {
        (None | Some(1), _) => 1,
        (Some(4), Pass::BaseColor) => 2,
        (Some(16), Pass::BaseColor) => 4,
        _ => return Err(bad("samples must be 1 or, for base_color, 4 or 16")),
    };
    let (sw, sh) = (w * factor, h * factor);
    if sw > 16384 || sh > 16384 || u64::from(sw) * u64::from(sh) > 67_108_864 {
        return Err(limit("supersampled target exceeds D3D11 or sample budget"));
    }
    match (view.pass, view.depth_nm) {
        (Pass::Depth, Some([near, far])) if near < far => {}
        (Pass::Depth, _) | (_, Some(_)) => {
            return Err(bad("only depth requires strictly increasing depth_nm"));
        }
        _ => {}
    }
    let lens = match (view.perspective, view.origin_nm, view.step_nm) {
        (Some(p), None, None) => Lens::Perspective(Box::new(camera::Camera::new(p)?)),
        (None, Some(origin), Some(step)) if step > 0 => Lens::Ortho(origin, step),
        _ => return Err(bad("choose perspective or origin_nm with positive step_nm")),
    };
    let mut sorted = asset.parts.iter().collect::<Vec<_>>();
    sorted.sort_by_key(|m| &m.id);
    if view.pass == Pass::PartId && sorted.len() > 0xffffff {
        return Err(limit("24-bit part ID capacity exceeded"));
    }
    let mut palette = vec![];
    let mut planes = Vec::new();
    // With denominators < 2^b, unequal depths differ by > 2^(-2b).
    // Floor errors at row position t are < 1+t <= 16384 units. Reserve
    // 16 bits of separation and retain the original 280-bit minimum.
    let mut bits = 280usize;
    for (i, m) in sorted.into_iter().enumerate() {
        let [r, g, b, _] = ((i + 1) as u32).to_le_bytes();
        if view.pass == Pass::PartId {
            palette.push(json!({"id":m.id,"rgb":[r,g,b]}));
        }
        let mut faces = m
            .faces
            .iter()
            .map(|f| f.map(|k| m.vertices_nm[k]))
            .collect::<Vec<_>>();
        if view.pass == Pass::WorldNormal {
            // Stable winner for equal depths along shared edges. Preserve winding.
            for f in &mut faces {
                let index = (0..3).min_by_key(|&i| f[i]).unwrap();
                f.rotate_left(index);
            }
            faces.sort_unstable();
        }
        for p in faces {
            let projected = match &lens {
                Lens::Perspective(camera) => camera.project(p),
                Lens::Ortho(origin, step) => camera::ortho(p, *origin, *step),
            };
            if let Some(mut plane) = projected {
                if factor > 1 {
                    plane.subdivide(factor);
                }
                let pack = |[r, g, b]: [u8; 3]| u32::from_le_bytes([r, g, b, 255]);
                let payload = match view.pass {
                    Pass::BaseColor => pack(m.rgb),
                    Pass::PartId => pack([r, g, b]),
                    Pass::WorldNormal => pack(camera::normal(p)),
                    Pass::Depth => u32::try_from(planes.len() + 1)
                        .map_err(|_| limit("too many depth planes"))?,
                };
                bits = bits.max(2 * plane.denominator.bits() as usize + 16);
                planes.push((plane, payload));
            }
        }
    }
    let limbs = bits.div_ceil(16) + 4;
    let mut raster = Raster {
        rows: vec![Vec::new(); sh as usize],
        width: sw,
        bits,
        count: 0,
    };
    let mut depth = vec![];
    for (plane, color) in planes {
        if view.pass == Pass::Depth {
            depth.push(camera::DepthPlane {
                form: plane.numerator.clone(),
                divisor: plane.denominator.clone(),
            });
        }
        raster.triangle(plane, color)?;
    }
    let count = raster.count;
    let mut spans = Vec::with_capacity(count * (limbs + 4));
    let ranges = raster
        .rows
        .into_iter()
        .map(|row| {
            let start = spans.len() as u32;
            spans.extend(row);
            [start, spans.len() as u32]
        })
        .collect::<Vec<_>>();
    if spans.is_empty() {
        spans.push(0);
    }

    let gpu = Gpu::new(view.adapter)?;
    let (cs, ops) = shader(&gpu, limbs)?;
    let inputs = [
        Some(gpu.structured("rows", &ranges)?),
        Some(gpu.structured("spans", &spans)?),
    ];
    let tex = d3d::texture(
        &gpu,
        "integer target",
        d3d::image_desc(
            sw,
            sh,
            DXGI_FORMAT_R32_UINT,
            D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE,
        ),
    )?;
    let out = [Some(gpu.uav(&tex)?)];
    unsafe {
        let ctx = &gpu.ctx;
        ctx.CSSetShader(&cs, None);
        ctx.CSSetShaderResources(0, Some(&inputs));
        ctx.CSSetUnorderedAccessViews(0, 1, Some(out.as_ptr()), None);
        ctx.Dispatch(sw.div_ceil(64), sh, 1);
        ctx.CSSetUnorderedAccessViews(0, 1, Some([None].as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&[None, None]));
        gpu.check("Dispatch(integer)", gpu.device.GetDeviceRemovedReason())?;
    }
    let mut pixels = if factor > 1 {
        crate::resolve::grid(&gpu, &tex, [w, h], factor)?
    } else {
        gpu.read_texture(&tex)?
    };
    let perspective = matches!(lens, Lens::Perspective(_));
    let (layout, precision, coverage) = if let Some(range) = view.depth_nm {
        let mut count = 0;
        for (i, bytes) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let id = u32::from_le_bytes(*bytes);
            if id == 0 {
                continue;
            }
            let z =
                depth[id as usize - 1].code(i % w as usize, i / w as usize, perspective, range)?;
            let [a, b] = z.to_be_bytes();
            *bytes = [a, b, 255, 255];
            count += 1;
        }
        (
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Sixteen,
            count,
        )
    } else {
        (
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|p| p[3] != 0)
                .count(),
        )
    };
    let mut data = vec![];
    let mut encoder = png::Encoder::new(&mut data, w, h);
    encoder.set_color(layout);
    encoder.set_depth(precision);
    let encode = |e: png::EncodingError| Error::new("png", e.to_string());
    let mut writer = encoder.write_header().map_err(encode)?;
    writer.write_image_data(&pixels).map_err(encode)?;
    writer.finish().map_err(encode)?;

    let mut report = json!({"adapter":gpu.info,"size":view.size,"path":view.path,"foreground":coverage,"spans":count,"shader_ops":ops,"pass":view.pass,"depth_nm":view.depth_nm,"samples":factor*factor,"depth_fraction_bits":bits,"projection":if matches!(lens,Lens::Perspective(_)){"perspective"}else{"orthographic"}});
    if !palette.is_empty() {
        report["palette"] = Value::Array(palette);
    }
    Ok((report, view.path, data))
}
