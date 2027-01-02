//! Integer MSAA resolve of stored sRGB bytes. Generate the transfer function
//! from exact rational constants. No device-dependent normalized texture reads.
use crate::{
    d3d::{self, Gpu},
    error::Result,
};
use num_bigint::BigUint;
use num_traits::ToPrimitive;
use std::sync::LazyLock;
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::s,
};

// The linear sRGB segment is exactly representable at every code midpoint.
// Sixteen contributions fit within 62 bits.
const UNIT: u64 = (510 * 323u64) << 40;
fn decode(code: u64, maximum: u64, unit: u64) -> u64 {
    if code * 100000 <= 4045 * maximum {
        let n = u128::from(code) * 25 * u128::from(unit);
        let d = u128::from(maximum) * 323;
        return ((n + d / 2) / d) as u64;
    }
    let n = BigUint::from(200 * code + 11 * maximum).pow(12) * BigUint::from(unit).pow(5);
    let d = BigUint::from(211 * maximum).pow(12);
    let root = crate::fixed::integer_root(&(&n / &d), 5);
    let up = (&n << 5usize) >= ((&root * 2u32) + 1u32).pow(5) * d;
    root.to_u64().expect("normalized transfer") + u64::from(up)
}
// First Q1.31 value whose encoded result rounds to the upper code.
// At a tie the even code wins. Compare fifth powers without taking a
// rounded root. Neither supported code grid has a midpoint in the tiny
// discontinuity between the linear and nonlinear branches.
pub fn srgb_starts(bits: u32) -> Vec<u32> {
    let max = (1u64 << bits) - 1;
    let d = 2 * max;
    let unit = 1u64 << 31;
    let unit5 = BigUint::from(unit).pow(5);
    let denom = BigUint::from(211 * d).pow(12);
    (0..=max)
        .map(|v| {
            if v == 0 {
                return 0;
            }
            let n = 2 * v - 1;
            let (floor, exact) = if n * 100000 <= 4045 * d {
                let a = n * 25 * unit;
                let b = 323 * d;
                (a / b, a.is_multiple_of(b))
            } else {
                let num = BigUint::from(200 * n + 11 * d).pow(12) * &unit5;
                let root = crate::fixed::integer_root(&(&num / &denom), 5);
                (
                    root.to_u64().expect("unit component"),
                    root.pow(5) * &denom == num,
                )
            };
            (floor + u64::from(!exact || v & 1 == 1)) as u32
        })
        .collect()
}
pub static LINEAR_16: LazyLock<Vec<[u8; 2]>> = LazyLock::new(|| {
    (0..=u16::MAX)
        .map(|v| (decode(v.into(), 65535, 65535) as u16).to_le_bytes())
        .collect()
});

fn codes(samples: u64) -> Vec<[u32; 4]> {
    (0..256)
        .map(|c| {
            let value = decode(c, 255, UNIT);
            // Boundary below code c. When c is odd, exactly tied samples go to c-1.
            let lower = if c == 0 {
                0
            } else {
                decode(2 * c - 1, 510, UNIT) * samples + (c & 1)
            };
            [
                value as u32,
                (value >> 32) as u32,
                lower as u32,
                (lower >> 32) as u32,
            ]
        })
        .collect()
}
static FOUR: LazyLock<Vec<[u32; 4]>> = LazyLock::new(|| codes(4));
static SIXTEEN: LazyLock<Vec<[u32; 4]>> = LazyLock::new(|| codes(16));

pub fn thresholds(bits: u32) -> &'static [u32] {
    static LOW: LazyLock<Vec<u32>> = LazyLock::new(|| srgb_starts(8));
    static HIGH: LazyLock<Vec<u32>> = LazyLock::new(|| srgb_starts(16));
    match bits {
        8 => &LOW,
        16 => &HIGH,
        _ => unreachable!("validated bit depth"),
    }
}
pub fn linear_bytes() -> &'static [u32] {
    static TABLE: LazyLock<Vec<u32>> = LazyLock::new(|| {
        let mut codes: Vec<_> = (0..256).map(|c| decode(c, 255, 1 << 31) as u32).collect();
        codes.extend((0..256u64).map(|v| ((v * (1 << 31) + 127) / 255) as u32));
        codes
    });
    &TABLE
}
pub fn background(v: [u32; 3], shaded: bool) -> u32 {
    // Decimal hundred-millionths of linear intensity.
    let starts = thresholds(8);
    let [r, g, b] = v.map(|x| {
        if shaded {
            let input = ((u64::from(x) * (1 << 31) + 50_000_000) / 100_000_000) as u32;
            starts.partition_point(|&k| k <= input) as u32 - 1
        } else {
            ((u64::from(x) * 255 + 50_000_000) / 100_000_000) as u32
        }
    });
    r | (g << 8) | (b << 16)
}
pub const RESOLVE: d3d::Kernel<'static> = (
    include_bytes!("resolve.hlsl"),
    c"resolve.hlsl",
    c"resolve_msaa",
);
pub fn shader(gpu: &Gpu) -> Result<ID3D11ComputeShader> {
    let code = d3d::compile(
        RESOLVE.0,
        s!("resolve.hlsl"),
        s!("resolve_msaa"),
        s!("cs_5_0"),
    )?;
    d3d::integer_instructions(gpu, &code)?;
    gpu.compute(&code)
}
pub fn run(
    gpu: &Gpu,
    cs: &ID3D11ComputeShader,
    src: &ID3D11Texture2D,
    dst: &ID3D11Texture2D,
    scale: u32,
) -> Result<()> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { dst.GetDesc(&mut desc) };
    let out = dispatch(gpu, cs, gpu.srv(src)?, [desc.Width, desc.Height], scale)?;
    unsafe {
        gpu.ctx.CopyResource(dst, &out);
        gpu.check("integer sample copy", gpu.device.GetDeviceRemovedReason())
    }
}
pub fn grid(gpu: &Gpu, src: &ID3D11Texture2D, size: [u32; 2], factor: u32) -> Result<Vec<u8>> {
    let out = dispatch(gpu, &shader(gpu)?, gpu.srv(src)?, size, factor / 2)?;
    gpu.read_texture(&out)
}
fn dispatch(
    gpu: &Gpu,
    cs: &ID3D11ComputeShader,
    srv: ID3D11ShaderResourceView,
    [w, h]: [u32; 2],
    scale: u32,
) -> Result<ID3D11Texture2D> {
    let transfer = match scale {
        1 => &*FOUR,
        2 => &*SIXTEEN,
        _ => unreachable!("resolve scale"),
    };
    let out = d3d::texture(
        gpu,
        "integer resolve",
        d3d::image_desc(w, h, DXGI_FORMAT_R8G8B8A8_UINT, D3D11_BIND_UNORDERED_ACCESS),
    )?;
    let inputs = [Some(srv), Some(gpu.structured("sRGB transfer", transfer)?)];
    let uav = gpu.uav(&out)?;
    unsafe {
        let ctx = &gpu.ctx;
        ctx.CSSetShader(cs, None);
        ctx.CSSetShaderResources(0, Some(&inputs));
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&Some(uav)), None);
        ctx.Dispatch(w.div_ceil(8), h.div_ceil(8), 1);
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        ctx.CSSetShaderResources(0, Some(&[None, None]));
        gpu.check("integer MSAA resolve", gpu.device.GetDeviceRemovedReason())?;
        Ok(out)
    }
}

// Integrate premultiplied scene-linear samples. Divide only after summing
// the complete footprint. Zero coverage has no hidden display background.
pub fn linear(bytes: &[u8], w: u32, h: u32, scale: u32) -> Result<Vec<[i64; 4]>> {
    use crate::texel::{Sample, UNIT, bad};
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0i128; 4];
            for j in 0..scale {
                for i in 0..scale {
                    let at = 16 * (((y * scale + j) * w + x) * scale + i) as usize;
                    for (c, word) in bytes[at..at + 16].as_chunks::<4>().0.iter().enumerate() {
                        sum[c] += i128::from(
                            Sample::Float32
                                .fixed(u32::from_le_bytes(*word))
                                .ok_or_else(|| {
                                    bad(format!("resolve ({x},{y}) channel {c} out of Q31.32"))
                                })?,
                        );
                    }
                }
            }
            let mut p = [0i64; 4];
            if sum[3] > 0 {
                for c in 0..3 {
                    let v = sum[c] * i128::from(UNIT);
                    p[c] =
                        i64::try_from((v + v.signum() * (sum[3] / 2)) / sum[3]).map_err(|_| {
                            bad(format!(
                                "resolve unpremultiply ({x},{y}) channel {c} overflow"
                            ))
                        })?;
                }
                let count = i128::from(scale * scale);
                p[3] = ((sum[3] + count / 2) / count) as i64;
            }
            out.push(p);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transfer_round_trip_and_code_midpoints() {
        for samples in [4, 16] {
            let table = codes(samples);
            let unpack = |a: u32, b: u32| u64::from(a) + (u64::from(b) << 32);
            for (i, &[lo, hi, x, y]) in table.iter().enumerate() {
                let total = unpack(lo, hi) * samples;
                assert!(total >= unpack(x, y));
                if let Some(next) = table.get(i + 1) {
                    assert!(total < unpack(next[2], next[3]));
                }
                if (1..=10).contains(&i) {
                    let midpoint = (2 * i - 1) as u64 * 25 * (1 << 40) * samples;
                    assert_eq!(unpack(x, y), midpoint + (i as u64 & 1));
                }
            }
        }
    }
    #[test]
    fn linear_codes_are_nearest_by_fifth_power() {
        // Cross multiply against both adjacent quantization boundaries.
        let max = 65535u64;
        let divisor = BigUint::from(211 * max).pow(12);
        let gain = BigUint::from(2 * max).pow(5);
        for i in (0..=max)
            .step_by(83)
            .chain([2650, 2651, 2652, 65534, 65535])
        {
            let output = u64::from(u16::from_le_bytes(LINEAR_16[i as usize]));
            if i * 100000 <= 4045 * max {
                assert!((output * 323).abs_diff(i * 25) <= 161);
            } else {
                let target = BigUint::from(200 * i + 11 * max).pow(12) * &gain;
                assert!(BigUint::from(2 * output - 1).pow(5) * &divisor <= target);
                assert!(BigUint::from(2 * output + 1).pow(5) * &divisor > target);
            }
        }
    }
}
