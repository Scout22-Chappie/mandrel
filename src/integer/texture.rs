use super::*;
use crate::texture_stats::{Decision, Samples, Stats};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Grade {
    Production,
    Character,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    base_color: PathBuf,
    normal: PathBuf,
    orm: PathBuf,
    coverage: PathBuf,
    grade: Grade,
    coverage_encoding: Option<Encoding>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Encoding {
    Gray,
    Rgba8Le,
}
struct Image {
    size: [u32; 2],
    wide: bool,
    bytes: Vec<u8>,
}
impl Image {
    fn open(path: &Path, kind: png::ColorType) -> Result<Self> {
        let file = std::fs::File::open(path).map_err(|e| Error::file(path, e))?;
        let error =
            |e: png::DecodingError| Error::new("invalid_map", format!("{}: {e}", path.display()));
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        if kind == png::ColorType::Rgb {
            decoder.set_transformations(png::Transformations::ALPHA);
        }
        let mut reader = decoder.read_info().map_err(error)?;
        let info = reader.info();
        let size = [info.width, info.height];
        if size.iter().any(|&n| n > 16384) || size[0] * size[1] > 16_777_216 {
            return Err(limit("at most 16777216 texture pixels and 16384 per axis"));
        }
        if info.color_type != kind
            || !matches!(
                info.bit_depth,
                png::BitDepth::Eight | png::BitDepth::Sixteen
            )
            || info.animation_control.is_some()
            || info.trns.is_some()
        {
            return Err(Error::new(
                "invalid_map",
                format!(
                    "{}: need static opaque {kind:?} 8 or 16 bits",
                    path.display()
                ),
            ));
        }
        let wide = info.bit_depth == png::BitDepth::Sixteen;
        let mut bytes = vec![0; reader.output_buffer_size().expect("bounded PNG")];
        let frame = reader.next_frame(&mut bytes).map_err(error)?;
        if frame.buffer_size() != bytes.len() {
            return Err(Error::new("invalid_map", "unexpected decoded size"));
        }
        reader.finish().map_err(error)?;
        if wide {
            for v in bytes.as_chunks_mut::<2>().0 {
                v.swap(0, 1);
            }
        }
        Ok(Self { size, wide, bytes })
    }
    fn samples(&self) -> Samples<'_> {
        Samples {
            data: &self.bytes,
            wide: self.wide,
        }
    }
}
pub(super) fn measure(job: Request) -> Result<Value> {
    let rgb = [
        Image::open(&job.base_color, png::ColorType::Rgb)?,
        Image::open(&job.normal, png::ColorType::Rgb)?,
        Image::open(&job.orm, png::ColorType::Rgb)?,
    ];
    let packed = matches!(job.coverage_encoding, Some(Encoding::Rgba8Le));
    let mask = Image::open(
        &job.coverage,
        if packed {
            png::ColorType::Rgba
        } else {
            png::ColorType::Grayscale
        },
    )?;
    if packed && mask.wide {
        return Err(Error::new("invalid_map", "expected RGBA8 owner codes"));
    }
    if rgb
        .iter()
        .any(|m| m.size != mask.size || m.wide != rgb[0].wide)
    {
        return Err(Error::new(
            "invalid_map",
            "matching dimensions and equal RGB map precision required",
        ));
    }
    let channels = rgb.each_ref().map(Image::samples);
    let owners = mask.samples();
    let [w, h] = mask.size;
    let mut previous = 0;
    let mut stats = Stats::default();
    for i in 0..(w * h) as usize {
        let tag = if packed {
            u32::from_le_bytes(mask.bytes.as_chunks::<4>().0[i])
        } else {
            u32::from(owners.code(i))
        };
        if tag != 0 {
            stats.sample(
                &channels,
                i,
                tag == previous && !i.is_multiple_of(w as usize),
            );
        }
        previous = tag;
    }
    if stats.n == 0 {
        return Err(Error::new("perfunctory_texture", "no covered texels"));
    }
    let mut report = json!({"scope":"supplied_mask_texture_signals","size":mask.size,"bits":if rgb[0].wide{16}else{8},"texels":stats.n,
        "metal_texels":stats.metal_texels,"quality_status":"not_checked"});
    let mut failed = false;
    let mut unresolved = false;
    for (ch, name, m, p, q) in stats.measures(matches!(job.grade, Grade::Character)) {
        let state = match m.compare(p, q) {
            Decision::Above => "above",
            Decision::AtOrBelow => {
                failed = true;
                "at_or_below"
            }
            Decision::Unresolved => {
                unresolved = true;
                "inconclusive"
            }
        };
        report["signals"][ch][name] = json!({"low":m.lo.to_string(),"high":m.hi.to_string(),"denominator":m.denominator.to_string(),
            "squared":m.squared,"lower_trillionths":m.decimal_units(1_000_000_000_000).to_string(),
            "minimum_exclusive":[p,q],"decision":state});
    }
    if failed || unresolved {
        let code = if failed {
            "perfunctory_texture"
        } else {
            "precision_unverified"
        };
        return Err(
            Error::new(code, "covered texture metrics did not prove all minima").details(report),
        );
    }
    Ok(report)
}
