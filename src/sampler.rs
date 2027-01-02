//! Linear-light integer mip generation for material textures. The largest
//! footprint is exactly the authored gutter. No cross-chart filtering.
use crate::{
    d3d::{self, Gpu},
    error::Result,
};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R16G16B16A16_UINT};

fn reduce(src: &[[u16; 4]], size: usize) -> Vec<[u16; 4]> {
    let mut dst = Vec::with_capacity(src.len() / 4);
    for pair in src.chunks_exact(2 * size) {
        for x in (0..size).step_by(2) {
            dst.push(std::array::from_fn(|i| {
                let sum = [x, x + 1, x + size, x + size + 1]
                    .map(|j| u32::from(pair[j][i]))
                    .into_iter()
                    .sum::<u32>();
                ((sum + 1 + ((sum >> 2) & 1)) >> 2) as u16
            }));
        }
    }
    dst
}

pub fn upload(
    gpu: &Gpu,
    maps: &crate::maps::Maps,
    atlas: usize,
    size: u32,
    k: usize,
    padding: u32,
) -> Result<ID3D11ShaderResourceView> {
    if maps.linear {
        return linear_upload(gpu, maps, atlas, size, k, padding);
    }
    let name = crate::maps::NAMES[k];
    let rgba = maps.decode(atlas, k, size)?;
    let mut pixels: Vec<[u16; 4]> = if maps.bit_depth == 16 {
        rgba.as_chunks::<8>()
            .0
            .iter()
            .map(|p| std::array::from_fn(|i| u16::from_le_bytes([p[i * 2], p[i * 2 + 1]])))
            .collect()
    } else {
        rgba.as_chunks::<4>()
            .0
            .iter()
            .map(|p| std::array::from_fn(|i| u16::from(p[i]) * 257))
            .collect()
    };
    drop(rgba);
    if k == 0 || k == 3 {
        let table = &*crate::resolve::LINEAR_16;
        for p in &mut pixels {
            for c in &mut p[..3] {
                *c = u16::from_le_bytes(table[usize::from(*c)]);
            }
        }
    }
    debug_assert!(padding.is_power_of_two() && size.is_power_of_two() && padding <= size);
    let levels = padding.ilog2() + 1;
    let tex = d3d::texture(
        gpu,
        name,
        D3D11_TEXTURE2D_DESC {
            MipLevels: levels,
            ..d3d::image_desc(
                size,
                size,
                DXGI_FORMAT_R16G16B16A16_UINT,
                D3D11_BIND_SHADER_RESOURCE,
            )
        },
    )?;
    for level in 0..levels {
        let width = size >> level;
        debug_assert_eq!(pixels.len(), (width * width) as usize);
        unsafe {
            gpu.ctx
                .UpdateSubresource(&tex, level, None, pixels.as_ptr().cast(), width * 8, 0);
        }
        gpu.check(name, Ok(()))?;
        if level + 1 < levels {
            pixels = reduce(&pixels, width as usize);
        }
    }
    gpu.srv(&tex)
}

#[test]
fn mip_quadrants_ties_and_extremes() {
    for size in [2, 4, 16, 128] {
        let data: Vec<_> = (0..size * size)
            .map(|i| [i as u16, u16::MAX, (i % 2) as u16, 1 + (i % 2) as u16])
            .collect();
        let mip = reduce(&data, size);
        assert_eq!(mip.len(), size * size / 4);
        for (i, px) in mip.iter().enumerate() {
            let offset = (i / (size / 2)) * 2 * size + i % (size / 2) * 2;
            let center = offset + size / 2;
            assert_eq!(*px, [(center + center % 2) as u16, u16::MAX, 0, 2]);
        }
    }
}

fn rounded(n: i128, d: i128) -> i64 {
    ((n + n.signum() * (d / 2)) / d) as i64
}
fn mip(src: &[[i64; 4]], side: usize, normal: bool) -> Result<Vec<[i64; 4]>> {
    use crate::precision::{UNIT, bad};
    let mut out = Vec::with_capacity(src.len() / 4);
    for pair in src.chunks_exact(2 * side) {
        for x in (0..side).step_by(2) {
            let mut p: [i64; 4] = std::array::from_fn(|c| {
                rounded(
                    [x, x + 1, x + side, x + side + 1]
                        .iter()
                        .map(|&i| pair[i][c] as i128)
                        .sum(),
                    4,
                )
            });
            if normal {
                let dir = [0, 1, 2].map(|i| i128::from(2 * p[i] - UNIT));
                let len = dir.iter().map(|v| v * v).sum::<i128>().isqrt();
                if len == 0 {
                    return Err(bad(format!("normal mip zero vector at {}", out.len())));
                }
                for i in 0..3 {
                    p[i] = rounded((dir[i] + len) * i128::from(UNIT), 2 * len);
                }
            }
            out.push(p);
        }
    }
    Ok(out)
}
fn linear_upload(
    gpu: &Gpu,
    maps: &crate::maps::Maps,
    atlas: usize,
    size: u32,
    k: usize,
    padding: u32,
) -> Result<ID3D11ShaderResourceView> {
    use crate::precision::{Sample, UNIT, bad};
    use windows::Win32::Graphics::Dxgi::Common::*;
    let mut values = maps.linear_values(atlas, k, size)?;
    for (i, p) in values.iter_mut().enumerate() {
        if k != 3 && p.iter().any(|&x| !(0..=UNIT).contains(&x)) {
            return Err(bad(format!(
                "{} texel {i}: BRDF parameters require [0,1]",
                crate::maps::NAMES[k]
            )));
        }
        if k == 0 {
            for c in 0..3 {
                p[c] = rounded(i128::from(p[c]) * i128::from(p[3]), i128::from(UNIT));
            }
        }
    }
    let levels = padding.ilog2() + 1;
    let desc = D3D11_TEXTURE2D_DESC {
        MipLevels: levels,
        ..d3d::image_desc(
            size,
            size,
            DXGI_FORMAT_R32G32B32A32_FLOAT,
            D3D11_BIND_SHADER_RESOURCE,
        )
    };
    let master = d3d::texture(gpu, "linear mip chain", desc)?;
    for level in 0..levels {
        let width = size >> level;
        let words: Vec<_> = values
            .iter()
            .map(|p| p.map(|v| Sample::Float32.encode(v).unwrap()))
            .collect();
        unsafe {
            gpu.ctx
                .UpdateSubresource(&master, level, None, words.as_ptr().cast(), 16 * width, 0)
        }
        gpu.check("FLOAT mip upload", Ok(()))?;
        if level + 1 < levels {
            values = mip(&values, width as usize, k == 1)?;
        }
    }
    let bits = d3d::texture(
        gpu,
        "integer sampler",
        D3D11_TEXTURE2D_DESC {
            Format: DXGI_FORMAT_R32G32B32A32_UINT,
            ..desc
        },
    )?;
    unsafe { gpu.ctx.CopyResource(&bits, &master) }
    gpu.check("FLOAT to integer sampler", Ok(()))?;
    gpu.srv(&bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::precision::UNIT;
    #[test]
    fn normals_and_premultiplied_coverage() {
        let m = UNIT / 2;
        let x = [UNIT, m, m, 0];
        let z = [m, m, UNIT, UNIT];
        let v = mip(&[x, x, z, z], 2, true).unwrap()[0];
        assert_eq!(v[0], v[2]);
        assert_eq!(v[1], m);
        assert_eq!(v[3], m);
        let sq = 2 * i128::from(v[0] * 2 - UNIT).pow(2);
        assert!((sq - i128::from(UNIT).pow(2)).abs() < 8 * i128::from(UNIT));
        let p = mip(&[[UNIT, 0, 0, UNIT], [0; 4], [0; 4], [0; 4]], 2, false).unwrap();
        assert_eq!(p, vec![[UNIT / 4, 0, 0, UNIT / 4]]);
    }
}
