//! Non-neural reference processing, in linear light. Each patch competes
//! against the already painted overlap on a torus, including opposite edges.
use crate::error::{Error, Result};
use crate::fixed::*;
use serde::{Deserialize, Serialize};
use std::{io::Cursor, path::Path};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Quilt {
    size: usize,
    patch: usize,
    seed: u32,
}
fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_sample", e.to_string())
}
pub type Encoded = (usize, usize, Vec<[u16; 4]>, u64);
pub fn encoded(path: &Path) -> Result<Encoded> {
    decode(crate::script::read(path)?).map(|v| v.0)
}
fn decode(bytes: Vec<u8>) -> Result<(Encoded, crate::texel::Sample, bool)> {
    let mut is_linear = false;
    let hash = crate::material::fingerprint(&bytes);
    let (w, h, data, stride, step) = if bytes.starts_with(&[255, 216]) {
        use zune_jpeg::{JpegDecoder, zune_core::bytestream::ZCursor};
        let mut decoder = JpegDecoder::new(ZCursor::new(&bytes));
        decoder.decode_headers().map_err(bad)?;
        let info = decoder.info().unwrap();
        let (w, h) = (info.width as usize, info.height as usize);
        if w * h > 16_777_216 {
            return Err(bad("JPEG exceeds 16 megapixels"));
        }
        let pixels = decoder.decode().map_err(bad)?;
        if pixels.len() != 3 * w * h {
            return Err(bad("expected RGB JPEG"));
        }
        (w, h, pixels, 3, 1)
    } else {
        let mut reader = png::Decoder::new(Cursor::new(bytes))
            .read_info()
            .map_err(bad)?;
        let header = reader.info();
        is_linear =
            header.srgb.is_none() && header.gama_chunk.is_some_and(|g| g.into_scaled() == 100000);
        if header.width as u64 * header.height as u64 > 16_777_216 {
            return Err(bad("PNG exceeds 16 megapixels"));
        }
        let mut data = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or_else(|| bad("PNG too large"))?
        ];
        let info = reader.next_frame(&mut data).map_err(bad)?;
        reader.finish().map_err(bad)?;
        let (w, h) = (info.width as usize, info.height as usize);
        if !matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
            || !matches!(
                info.bit_depth,
                png::BitDepth::Eight | png::BitDepth::Sixteen
            )
            || w * h > 16_777_216
        {
            return Err(bad("expected RGB or RGBA 8/16-bit PNG up to 16 megapixels"));
        }
        let step = info.bit_depth as usize / 8;
        data.truncate(info.buffer_size());
        (w, h, data, info.color_type.samples() * step, step)
    };
    let colors = data
        .chunks_exact(stride)
        .map(|px| {
            let channel = |i: usize| {
                if step == 1 {
                    u16::from(px[i]) * 257
                } else {
                    u16::from_be_bytes([px[2 * i], px[2 * i + 1]])
                }
            };
            let alpha = if stride == 4 * step {
                channel(3)
            } else {
                u16::MAX
            };
            if alpha == 0 {
                [0; 4]
            } else {
                [channel(0), channel(1), channel(2), alpha]
            }
        })
        .collect();
    Ok((
        (w, h, colors, hash),
        if step == 1 {
            crate::texel::Sample::Unorm8
        } else {
            crate::texel::Sample::Unorm16
        },
        is_linear,
    ))
}
pub fn unit(code: u16) -> Q {
    q(code) / q(u16::MAX)
}
pub fn linear(code: u16) -> Q {
    let x = unit(code);
    if x <= q(4045) / q(100000) {
        x * q(25) / q(323)
    } else {
        ((q(200) * x + q(11)) / q(211)).pow_ratio(12, 5)
    }
}
pub fn encode_srgb(v: Q) -> Q {
    if v <= q(31308) / q(10000000) {
        q(323) * v / q(25)
    } else {
        (q(211) * v.pow_ratio(5, 12) - q(11)) / q(200)
    }
}
pub fn srgb_byte(v: Q) -> u8 {
    if v >= ONE {
        return 255;
    }
    (encode_srgb(v) * q(255)).round().int() as u8
}
pub fn luminance(p: &[Q; 4]) -> Q {
    (p[0] * q(2126) + p[1] * q(7152) + p[2] * q(722)) / q(10000)
}
type Pixels = (usize, usize, Vec<[Q; 4]>, u64);
pub fn read(path: &Path, delight: bool, quilt: Option<&Quilt>) -> Result<Pixels> {
    image(path, delight, quilt, None).map(|(v, _, _)| v)
}
pub fn image(
    path: &Path,
    delight: bool,
    quilt: Option<&Quilt>,
    space: Option<crate::precision::Space>,
) -> Result<(Pixels, crate::texel::Sample, bool)> {
    let bytes = crate::script::read(path)?;
    let (mut w, mut h, mut colors, hash, kind, linear_input) =
        if bytes.starts_with(&crate::precision::MAGIC) {
            let img = crate::precision::Image::decode(&bytes)?;
            if img.n < 3 {
                return Err(bad("image node requires RGB or RGBA EXR"));
            }
            let mut colors = Vec::with_capacity(img.pixels.len());
            for (i, p) in img.values("graph image")?.into_iter().enumerate() {
                if !(0..=crate::precision::UNIT).contains(&p[3]) {
                    return Err(bad(format!("EXR alpha outside [0,1] at pixel {i}")));
                }
                if delight && p[3] != 0 && p[..3].iter().any(|&x| x < 0) {
                    return Err(bad("delight requires nonnegative RGB"));
                }
                colors.push(if p[3] == 0 {
                    V4::ZERO
                } else {
                    V4::from_array(p.map(|c| q(c) / q(crate::precision::UNIT)))
                });
            }
            (
                img.w as usize,
                img.h as usize,
                colors,
                crate::material::fingerprint(&bytes),
                img.kind,
                true,
            )
        } else {
            let ((w, h, data, hash), kind, tagged_linear) = decode(bytes)?;
            let linear_input = space.is_some() || tagged_linear;
            let mut decoded = vec![None; 65536];
            let colors: Vec<V4> = data
                .into_iter()
                .map(|[r, g, b, a]| {
                    V3::from_array([r, g, b].map(|c| {
                        *decoded[c as usize]
                            .get_or_insert_with(|| if linear_input { unit(c) } else { linear(c) })
                    }))
                    .extend(unit(a))
                })
                .collect();
            (w, h, colors, hash, kind, linear_input)
        };
    if let Some(space) = space {
        for c in &mut colors {
            *c = space.linear(c.truncate()).extend(c.w);
            if delight && c.truncate().min_element() < ZERO {
                return Err(bad("delight requires nonnegative linear RGB"));
            }
        }
    }
    if delight {
        let mut integral = vec![V2::ZERO; (w + 1) * (h + 1)];
        let stride = w + 1;
        for y in 0..h {
            let mut row = V2::ZERO;
            for x in 0..w {
                let c = colors[y * w + x];
                row += V2::new(
                    c.truncate().dot(V3::new(
                        q(2126) / q(10000),
                        q(7152) / q(10000),
                        q(722) / q(10000),
                    )),
                    ONE,
                ) * c.w;
                integral[(y + 1) * stride + x + 1] = row + integral[y * stride + x + 1]
            }
        }
        let total = integral[h * stride + w];
        if total.y == ZERO {
            return Err(bad("delight needs visible pixels"));
        }
        let mean = total.x / total.y;
        let r = w.min(h).div_ceil(10);
        for y in 0..h {
            for x in 0..w {
                let (l, t, b, a) = (
                    x.saturating_sub(r),
                    y.saturating_sub(r),
                    (y + r + 1).min(h),
                    (x + r + 1).min(w),
                );
                let c = &mut colors[y * w + x];
                if c.w == ZERO {
                    continue;
                }
                let sum = integral[b * stride + a] + integral[t * stride + l]
                    - integral[t * stride + a]
                    - integral[b * stride + l];
                let gain = (mean + (q(15) / q(1000))) / (sum.x / sum.y + (q(15) / q(1000)));
                *c = (c.truncate() * gain).extend(c.w);
            }
        }
    }
    if let Some(q) = quilt {
        for c in &mut colors {
            *c = (c.truncate() * c.w).extend(c.w);
        }
        colors = q.synthesize(&colors, w, h)?;
        for c in &mut colors {
            if c.w > ZERO {
                *c = (c.truncate() / c.w).extend(c.w);
            }
        }
        w = q.size;
        h = q.size;
    }
    Ok((
        (
            w,
            h,
            colors.into_iter().map(|c| c.to_array()).collect(),
            hash,
        ),
        kind,
        linear_input,
    ))
}
impl Quilt {
    fn synthesize(&self, src: &[V4], w: usize, h: usize) -> Result<Vec<V4>> {
        let (n, p) = (self.size, self.patch);
        if !(8..=256).contains(&p)
            || p > w.min(h)
            || !p.is_multiple_of(4)
            || !(p * 2..=2048).contains(&n)
            || !n.is_multiple_of(p / 2)
        {
            return Err(bad(
                "patch must fit source and be 8..256 divisible by 4; size must be 2*patch..2048 divisible by half-patch",
            ));
        }
        let mut state = self.seed;
        let mut next = |limit: usize| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            ((u64::from(state) * limit as u64) >> 32) as usize
        };
        let mut out = vec![V4::ZERO; n * n];
        let mut weight = vec![ZERO; n * n];
        let window: Vec<_> = (0..p)
            .map(|i| ((q(i) + MID) * PI / q(p)).sin().powi(2))
            .collect();
        for y in (0..n).step_by(p / 2) {
            for x in (0..n).step_by(p / 2) {
                let idx = |i, j| ((y + j) % n) * n + (x + i) % n;
                let mut best = (Q::MAX, 0);
                for _ in 0..12 {
                    let start = next(h - p + 1) * w + next(w - p + 1);
                    let mut score = ZERO;
                    for j in (0..p).step_by(3) {
                        for i in (0..p).step_by(3) {
                            let k = idx(i, j);
                            score += weight[k]
                                * window[i]
                                * window[j]
                                * out[k].distance_squared(src[start + j * w + i]);
                        }
                    }
                    if score < best.0 {
                        best = (score, start)
                    }
                }
                for j in 0..p {
                    for i in 0..p {
                        let k = idx(i, j);
                        let a = window[i] * window[j];
                        weight[k] += a;
                        out[k] = out[k].lerp(src[best.1 + j * w + i], a / weight[k]);
                    }
                }
            }
        }
        Ok(out)
    }
}

// The raw observation mask is computed before illumination compensation.
// A flat painted region keeps its vote. Edge strength adds a bounded
// preference for the better focused view; clipped channels carry no detail.
pub fn confidence(pixels: &mut [[Q; 4]], w: usize, h: usize) {
    let mut weights = Vec::with_capacity(pixels.len());
    for (i, p) in pixels.iter().enumerate() {
        let value = luminance(p);
        let mut high = ZERO;
        let mut low = ZERO;
        for (distance, contrast) in [(1, &mut high), (3, &mut low)] {
            for j in [
                (i % w >= distance).then(|| i - distance),
                (i % w + distance < w).then(|| i + distance),
                (i / w >= distance).then(|| i - distance * w),
                (i / w + distance < h).then(|| i + distance * w),
            ]
            .into_iter()
            .flatten()
            {
                let other = &pixels[j];
                *contrast = (*contrast).max((value - luminance(other)).abs() * other[3].min(p[3]));
            }
        }
        let sharp = (high + (q(1) / q(100))) / (high + low + (q(2) / q(100)));
        let exposure =
            (value / (q(4) / q(100))).min(ONE) * ((ONE - value) / (q(1) / q(10))).clamp(ZERO, ONE);
        weights.push(p[3] * exposure * ((q(75) / q(100)) + sharp * (q(25) / q(100))));
    }
    for (p, w) in pixels.iter_mut().zip(weights) {
        p[3] = w;
    }
}

#[cfg(test)]
mod coverage_tests {
    use super::*;
    #[test]
    fn hidden_rgb_preserves_visible_linear_color_and_coverage() {
        let dir = Path::new("target").join(format!("coverage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for bits in [8, 16] {
            let encode = |hidden: u8, empty: bool| {
                let path = dir.join(format!("rgba-{bits}-{hidden}-{empty}.png"));
                let mut bytes = vec![];
                for y in 0..33 {
                    for x in 0..37 {
                        let a = if empty || x < 4 || y > 28 {
                            0
                        } else if x == 4 {
                            128
                        } else {
                            255
                        };
                        for v in if a == 0 {
                            [0, hidden, hidden, 0]
                        } else {
                            [255, 128, 0, a]
                        } {
                            bytes.push(v);
                            if bits == 16 {
                                bytes.push(v);
                            }
                        }
                    }
                }
                let mut encoder = png::Encoder::new(std::fs::File::create(&path).unwrap(), 37, 33);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(if bits == 8 {
                    png::BitDepth::Eight
                } else {
                    png::BitDepth::Sixteen
                });
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(&bytes)
                    .unwrap();
                path
            };
            let a = encode(0, false);
            let b = encode(249, false);
            for delight in [false, true] {
                let first = read(&a, delight, None).unwrap();
                let second = read(&b, delight, None).unwrap();
                assert_ne!(first.3, second.3);
                assert_eq!(first.2, second.2);
                assert_eq!(first.2[0], [ZERO; 4]);
                assert_eq!(first.2[4][3], q(128) / q(255));
                assert_eq!(first.2[5][3], ONE);
                for c in &first.2[4..=5] {
                    assert!((c[0] - ONE).abs() < (q(1) / q(1000000u128)));
                    assert!((c[1] - (q(2158605) / q(10000000))).abs() < (q(1) / q(1000000u128)));
                }
            }
            let empty = encode(12, true);
            assert_eq!(read(&empty, true, None).unwrap_err().code, "invalid_sample");
            for path in [a, b, empty] {
                std::fs::remove_file(path).unwrap();
            }
        }
        std::fs::remove_dir(dir).unwrap();
    }
}
