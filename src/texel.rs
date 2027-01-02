//! Raw image interchange shared by the material and integer heightfield paths.
use crate::error::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Cursor};
#[path = "exr.rs"]
pub(crate) mod exr;
pub const UNIT: i64 = 1i64 << 32;
pub const MAGIC: [u8; 4] = [118, 47, 49, 1];
pub fn bad(msg: impl ToString) -> Error {
    Error::new("invalid_precision", msg.to_string())
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Sample {
    Unorm8,
    Unorm16,
    Float16,
    Float32,
}
use Sample::*;
impl Sample {
    pub fn bytes(self) -> usize {
        match self {
            Unorm8 => 1,
            Float32 => 4,
            _ => 2,
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            Unorm8 | Unorm16 => "png",
            _ => "exr",
        }
    }
    pub(crate) fn one(self) -> u32 {
        match self {
            Unorm8 => 255,
            Unorm16 => 65535,
            Float16 => 0x3c00,
            Float32 => 0x3f800000,
        }
    }
    pub fn fixed(self, word: u32) -> Option<i64> {
        if matches!(self, Unorm8 | Unorm16) {
            let m = self.one() as i64;
            return Some(((word as i64) * UNIT + m / 2) / m);
        }
        let (mant, bias): (u32, u32) = if self == Float16 { (10, 15) } else { (23, 127) };
        let mask = (1 << mant) - 1;
        let exp = (word >> mant) & (2 * bias + 1);
        let sig = (word & mask) | (u32::from(exp != 0) << mant);
        if sig == 0 {
            return Some(0);
        }
        let shift = exp.max(1) as i32 - bias as i32 - mant as i32 + 32;
        if !(-23..=62).contains(&shift) {
            return None;
        }
        let abs = if shift >= 0 {
            i64::try_from((sig as i128) << shift).ok()?
        } else {
            ((sig as i64) + (1 << (-shift - 1))) >> -shift
        };
        if abs == 0 {
            return None;
        }
        Some(if word >> (self.bytes() * 8 - 1) == 0 {
            abs
        } else {
            -abs
        })
    }
    pub fn encode(self, x: i64) -> Option<u32> {
        if matches!(self, Unorm8 | Unorm16) {
            if !(0..=UNIT).contains(&x) {
                return None;
            }
            let v = x as u64 * self.one() as u64;
            return Some(round_even(v, 32) as u32);
        }
        if x == 0 {
            return Some(0);
        }
        let a = x.unsigned_abs();
        if self == Float16 && a > 65504 * UNIT as u64 {
            return None;
        }
        let (mant, bias) = if self == Float16 { (10, 15) } else { (23, 127) };
        let sign = u32::from(x < 0) << (self.bytes() * 8 - 1);
        // At the minimum exponent a subnormal has the same grid as
        // the smallest normal. Adding the significand carries into the exponent.
        let e = (a.ilog2() as i32 - 32).max(1 - bias);
        let shift = e + 32 - mant;
        let sig = if shift > 0 {
            round_even(a, shift as u32)
        } else {
            a << -shift
        };
        Some(sign | ((((e + bias - 1) as u32) << mant) + sig as u32))
    }
}
fn round_even(n: u64, k: u32) -> u64 {
    let top = n >> k;
    let tail = n & ((1 << k) - 1);
    let mid = 1 << (k - 1);
    top + u64::from(tail > mid || tail == mid && top & 1 != 0)
}
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub n: usize,
    pub kind: Sample,
    pub origin: [i32; 2],
    pub pixels: Vec<[u32; 4]>,
}
impl Image {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.starts_with(&MAGIC) {
            return exr::read(bytes);
        }
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut r = decoder.read_info().map_err(bad)?;
        let header = r.info();
        if u64::from(header.width) * u64::from(header.height) > 16777216
            || header.animation_control.is_some()
        {
            return Err(bad("expected a single PNG up to 16 megapixels"));
        }
        let kind = match r.output_color_type().1 {
            png::BitDepth::Eight => Unorm8,
            png::BitDepth::Sixteen => Unorm16,
            _ => return Err(bad("expected expanded 8/16 bit PNG samples")),
        };
        let mut data = vec![0; r.output_buffer_size().ok_or_else(|| bad("PNG too large"))?];
        let info = r.next_frame(&mut data).map_err(bad)?;
        r.finish().map_err(bad)?;
        let n = info.color_type.samples();
        let pixels = data
            .chunks_exact(n * kind.bytes())
            .map(|raw| {
                let mut p = [0, 0, 0, kind.one()];
                for c in 0..n {
                    p[c] = if kind == Unorm8 {
                        raw[c] as u32
                    } else {
                        u16::from_be_bytes([raw[2 * c], raw[2 * c + 1]]) as u32
                    }
                }
                if n == 2 { [p[0], p[0], p[0], p[1]] } else { p }
            })
            .collect();
        Ok(Self {
            w: info.width,
            h: info.height,
            n: if n == 2 { 4 } else { n },
            kind,
            origin: [0, 0],
            pixels,
        })
    }
    pub fn values(&self, stage: &str) -> Result<Vec<[i64; 4]>> {
        self.pixels
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let mut out = [0; 4];
                for c in 0..4 {
                    out[c] = self.kind.fixed(p[c]).ok_or_else(|| {
                        bad(format!(
                            "{stage}: Q31.32 overflow or underflow at ({},{}) channel {} code {:x}",
                            i % self.w as usize,
                            i / self.w as usize,
                            c,
                            p[c]
                        ))
                    })?
                }
                Ok(out)
            })
            .collect()
    }
    pub fn quantize(w: u32, h: u32, n: usize, kind: Sample, src: &[[i64; 4]]) -> Result<Self> {
        let mut pixels = Vec::with_capacity(src.len());
        for (i, p) in src.iter().enumerate() {
            let mut out = [0, 0, 0, kind.one()];
            for c in 0..n {
                out[c] = kind.encode(p[c]).ok_or_else(|| {
                    bad(format!(
                        "encode {kind:?} range at ({},{}) channel {c}",
                        i % w as usize,
                        i / w as usize
                    ))
                })?;
                if kind == Float16 && p[c] != 0 && out[c] & 0x7fff == 0 {
                    return Err(bad(format!(
                        "HALF underflow at ({},{}) channel {c}",
                        i % w as usize,
                        i / w as usize
                    )));
                }
            }
            pixels.push(out);
        }
        Ok(Self {
            w,
            h,
            n,
            kind,
            origin: [0, 0],
            pixels,
        })
    }
    pub fn encode(&self, semantic: &str) -> Result<Vec<u8>> {
        if matches!(self.kind, Float16 | Float32) {
            return exr::write(self, semantic, 0);
        }
        let mut bytes = Vec::new();
        let mut e = png::Encoder::new(&mut bytes, self.w, self.h);
        e.set_color(match self.n {
            1 => png::ColorType::Grayscale,
            3 => png::ColorType::Rgb,
            _ => png::ColorType::Rgba,
        });
        e.set_depth(if self.kind == Unorm8 {
            png::BitDepth::Eight
        } else {
            png::BitDepth::Sixteen
        });
        if semantic == "srgb" {
            e.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
        } else {
            e.set_source_gamma(png::ScaledFloat::from_scaled(100000));
        }
        let mut data = Vec::with_capacity(self.pixels.len() * self.n * self.kind.bytes());
        for p in &self.pixels {
            for word in &p[..self.n] {
                data.extend_from_slice(&word.to_be_bytes()[4 - self.kind.bytes()..]);
            }
        }
        let mut writer = e.write_header().map_err(bad)?;
        writer.write_image_data(&data).map_err(bad)?;
        writer.finish().map_err(bad)?;
        Ok(bytes)
    }
}
