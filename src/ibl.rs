use crate::{
    d3d::{self, Gpu, compile, image_desc, texture},
    error::{Error, Result},
};
#[cfg(test)]
use std::io::Read;
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::s,
};

fn radiance() -> Result<Vec<[u32; 4]>> {
    let bytes = include_bytes!("../assets/studio_small_08_1k.mqi");
    let bad = || {
        Error::new(
            "invalid_hdr",
            "expected MQI1 panorama, 1024 by 512, RGB Q8.24",
        )
    };
    let raw = bytes.strip_prefix(b"MQI1").ok_or_else(bad)?;
    let (words, tail) = raw.as_chunks::<4>();
    if !tail.is_empty()
        || words.len() != 3 + 1024 * 512 * 3
        || words[..3]
            .iter()
            .copied()
            .map(u32::from_le_bytes)
            .ne([1024, 512, 24])
    {
        return Err(bad());
    }
    Ok(words[3..]
        .as_chunks::<3>()
        .0
        .iter()
        .map(|pixel| {
            let [r, g, b] = pixel.map(u32::from_le_bytes);
            [r, g, b, UNIT]
        })
        .collect())
}

#[cfg(test)]
const SKY: &[u8] = include_bytes!("../assets/studio_small_08_1k.hdr");

// This is the decoder for the bundled 1024x512 Radiance scanlines, not a
// general image importer. Preserve luminance above 1 until display mapping.
#[cfg(test)]
fn legacy_pixels() -> Result<Vec<[u32; 4]>> {
    let bad = || Error::new("invalid_hdr", "invalid Studio Small 08 RGBE data");
    let mut data = SKY
        .strip_prefix(b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 512 +X 1024\n")
        .ok_or_else(bad)?;
    let mut pixels = Vec::with_capacity(1024 * 512);
    for _ in 0..512 {
        data = data.strip_prefix(&[2, 2, 4, 0]).ok_or_else(bad)?;
        let mut channels = [[0u8; 1024]; 4];
        for channel in &mut channels {
            let mut i = 0;
            while i < 1024 {
                let mut tag = [0u8];
                data.read_exact(&mut tag).map_err(|_| bad())?;
                let run = tag[0] > 128;
                let n = usize::from(if run { tag[0] - 128 } else { tag[0] });
                if n == 0 || i + n > 1024 {
                    return Err(bad());
                }
                if run {
                    let mut value = [0u8];
                    data.read_exact(&mut value).map_err(|_| bad())?;
                    channel[i..i + n].fill(value[0]);
                } else {
                    data.read_exact(&mut channel[i..i + n]).map_err(|_| bad())?;
                }
                i += n;
            }
        }
        for x in 0..1024 {
            use crate::fixed::{Q, ZERO, q};
            let e = i32::from(channels[3][x]);
            let scale = if e == 0 {
                ZERO
            } else if e >= 136 {
                q(1i128 << (e - 136))
            } else if e >= 8 {
                Q(crate::fixed::ONE.0 >> ((136 - e) as u32))
            } else {
                return Err(bad());
            };
            pixels.push([
                radiance_code(q(channels[0][x]) * scale),
                radiance_code(q(channels[1][x]) * scale),
                radiance_code(q(channels[2][x]) * scale),
                UNIT,
            ]);
        }
    }
    if !data.is_empty() {
        return Err(bad());
    }
    Ok(pixels)
}

// Linear Q8.24 radiance. The authored sums and legacy RGBE asset fit
// within this range; a larger source must not wrap or clip silently.
const UNIT: u32 = 1 << 24;
fn radiance_code(x: crate::fixed::Q) -> u32 {
    let code = (x * crate::fixed::q(UNIT)).round();
    assert!(code.is_finite(), "invalid environment radiance");
    code.int().try_into().expect("environment exceeds Q8.24")
}
fn studio(yaw: crate::fixed::Q, workers: usize, rows: usize) -> Vec<[u32; 4]> {
    let _time = crate::perf::span("studio_light_ns");
    use crate::fixed::*;

    // Finite diffusers and black flags, specified in the local gnomonic plane.
    let panels = [
        (
            V3::new(-(q(86) / q(100)), q(67) / q(100), q(42) / q(100)),
            (q(63) / q(100)),
            (q(25) / q(100)),
            V3::new(q(87) / q(10), q(78) / q(10), q(672) / q(100)),
        ),
        (
            V3::new(q(36) / q(100), q(85) / q(100), -(q(63) / q(100))),
            (q(85) / q(100)),
            (q(16) / q(100)),
            V3::new(q(47) / q(10), q(52) / q(10), q(63) / q(10)),
        ),
        (
            V3::new(q(92) / q(100), q(5) / q(100), q(36) / q(100)),
            (q(16) / q(100)),
            (q(54) / q(100)),
            V3::new(q(325) / q(100), q(395) / q(100), q(51) / q(10)),
        ),
        (
            V3::new(-(q(41) / q(100)), q(27) / q(100), -(q(94) / q(100))),
            (q(9) / q(100)),
            (q(77) / q(100)),
            V3::new(q(62) / q(10), q(42) / q(10), q(26) / q(10)),
        ),
        (
            V3::new(q(53) / q(100), q(46) / q(100), q(91) / q(100)),
            (q(65) / q(100)),
            (q(55) / q(1000)),
            V3::new(q(65) / q(10), q(725) / q(100), q(84) / q(10)),
        ),
        (
            V3::new(q(18) / q(100), -(q(68) / q(100)), q(88) / q(100)),
            (q(98) / q(100)),
            (q(12) / q(100)),
            V3::new(q(265) / q(100), q(242) / q(100), q(217) / q(100)),
        ),
        (
            V3::new(-(q(65) / q(100)), q(21) / q(100), q(72) / q(100)),
            (q(105) / q(1000)),
            (q(72) / q(100)),
            V3::ZERO,
        ),
        (
            V3::new(q(91) / q(100), q(5) / q(100), -(q(12) / q(100))),
            (q(23) / q(100)),
            (q(152) / q(100)),
            V3::ZERO,
        ),
        (
            V3::new(q(5) / q(100), q(26) / q(100), ONE),
            (q(75) / q(1000)),
            (q(85) / q(100)),
            V3::ZERO,
        ),
    ]
    .map(|(n, w, h, c)| {
        let n = n.normalize();
        let u = V3::Y.cross(n).normalize();
        (n, u / w, n.cross(u) / h, c)
    });
    let outer = q(103) / q(100);
    let feather = q(16) / q(100);
    let attenuation = q(956) / q(1000);
    let rolloff = q(29) / q(100);
    let three = q(3);
    let yaw = yaw.to_radians();
    let columns: [(Q, Q); 1024] = std::array::from_fn(|x| {
        let phi = TAU * ((q(x) + MID) / q(1024) - MID) - yaw;
        phi.sin_cos()
    });
    let draw = |row: usize, line: &mut [[u32; 4]]| {
        let (r, y) = (PI * (q(row) + MID) / q(512)).sin_cos();
        let horizon = ((-y - (q(4) / q(100))) * q(9)).exp();
        let base = V3::new(q(27) / q(1000), q(24) / q(1000), q(22) / q(1000))
            + V3::new(q(31) / q(100), q(355) / q(1000), q(423) / q(1000)) / (ONE + horizon)
            + V3::new(q(7) / q(10), q(67) / q(100), q(60) / q(100)) * (-y.abs() * q(24)).exp();
        for (pixel, &(sin, cos)) in line.iter_mut().zip(&columns) {
            let d = V3::new(r * cos, y, r * sin);
            let mut sky = base;
            for &(n, u, v, c) in &panels {
                let z = n.dot(d);
                if z > ZERO {
                    let distance = d.dot(u).abs().max(d.dot(v).abs());
                    // Outside the smooth transition support the clamped
                    // edge coefficient is exactly zero.
                    if distance > outer * z {
                        continue;
                    }
                    let rim = distance / z;
                    let t = ((outer - rim) / feather).clamp(ZERO, ONE);
                    let edge = t * t * (three - TWO * t);
                    if c == V3::ZERO {
                        sky *= ONE - attenuation * edge;
                    } else {
                        sky += c * edge * (ONE - rolloff * rim.min(ONE).powi(2));
                    }
                }
            }
            *pixel = sky.extend(ONE).to_array().map(radiance_code);
        }
    };
    // One writer per full scanline, original panel and channel order. No
    // intermediate radiance buffers, COM objects or parallel reductions.
    let mut pixels = vec![[0; 4]; 1024 * rows];
    let block = rows.div_ceil(workers);
    let render = |start: usize, band: &mut [[u32; 4]]| {
        for (i, line) in band.as_chunks_mut::<1024>().0.iter_mut().enumerate() {
            draw(start + i, line)
        }
    };
    if workers == 1 {
        render(0, &mut pixels)
    } else {
        std::thread::scope(|scope| {
            let mut jobs = Vec::with_capacity(workers);
            for (i, band) in pixels.chunks_mut(block * 1024).enumerate() {
                let render = &render;
                jobs.push(scope.spawn(move || render(i * block, band)));
            }
            for job in jobs {
                job.join().expect("studio light rows");
            }
        });
    }
    pixels
}
fn mip_chain(mut data: Vec<[u32; 4]>) -> Vec<[u32; 4]> {
    let (mut width, mut height) = (1024usize, 512usize);
    let mut start = 0;
    while width > 1 {
        let end = data.len();
        for y in 0..(height / 2).max(1) {
            for x in 0..width / 2 {
                let a = start + 2 * (y * width + x);
                let b = a + if height > 1 { width } else { 0 };
                data.push(std::array::from_fn(|ch| {
                    let sum = [a, a + 1, b, b + 1]
                        .into_iter()
                        .map(|k| u64::from(data[k][ch]))
                        .sum::<u64>();
                    ((sum + 2) / 4) as u32
                }));
            }
        }
        start = end;
        width /= 2;
        height = (height / 2).max(1);
    }
    data
}
pub fn environment(gpu: &Gpu, yaw: Option<crate::fixed::Q>) -> Result<ID3D11ShaderResourceView> {
    let env = match yaw {
        Some(y) => studio(
            y,
            std::thread::available_parallelism()
                .map_err(|e| Error::new("light_workers", e.to_string()))?
                .get()
                .min(6),
            512,
        ),
        None => radiance()?,
    };
    let lighting = integrate(gpu, env)?;
    gpu.srv(&lighting)
}

fn integrate(gpu: &Gpu, env: Vec<[u32; 4]>) -> Result<ID3D11Texture2D> {
    let sky = mip_chain(env);
    let inputs = [
        Some(gpu.structured("linear sky", &sky)?),
        Some(gpu.structured("GGX rays", &crate::ibl_kernel::DIRECTIONS)?),
        Some(gpu.structured("Smith weights", &crate::ibl_kernel::VISIBILITY)?),
    ];
    let lighting = texture(
        gpu,
        "IBL integration",
        image_desc(
            1026,
            512 + 256 + 128 * 7,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
        ),
    )?;
    let uav = Some(gpu.uav(&lighting)?);
    let code = compile(
        include_bytes!("ibl.hlsl"),
        s!("ibl.hlsl"),
        s!("integrate"),
        s!("cs_5_0"),
    )?;
    d3d::integer_instructions(gpu, &code)?;
    let shader = gpu.compute(&code)?;
    unsafe {
        let ctx = &gpu.ctx;
        ctx.CSSetShader(&shader, None);
        ctx.CSSetShaderResources(0, Some(&inputs));
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), None);
        gpu.check("IBL bindings", Ok(()))?;
        ctx.Dispatch(129, 64, 9);
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        ctx.CSSetShaderResources(0, Some(&[None, None, None]));
        gpu.check(
            "HDR prefilter and BRDF integral",
            gpu.device.GetDeviceRemovedReason(),
        )?;
    }
    Ok(lighting)
}

#[test]
fn embedded_studio_is_linear_hdr() {
    let pixels = radiance().unwrap();
    assert_eq!(pixels.len(), 1024 * 512);
    let original = legacy_pixels().unwrap();
    assert_eq!(pixels.len(), original.len());
    for (i, (a, b)) in pixels.iter().zip(original).enumerate() {
        assert_eq!(*a, b, "radiance sample {i}");
    }
    assert_eq!(pixels.iter().map(|v| v[0]).max(), Some(195 * (UNIT / 2)));
}

#[cfg(feature = "hardware-tests")]
#[test]
fn hardware_constant_radiance_survives_integration() {
    let gpu = Gpu::new(crate::adapter::Adapter::Hardware).unwrap();
    let color = [UNIT, 3 * UNIT / 2, 97 * UNIT, UNIT];
    let texture = integrate(&gpu, vec![color; 1024 * 512]).unwrap();
    let bytes = gpu.read_texture(&texture).unwrap();
    assert_eq!(bytes.len(), 1664 * 1026 * 16);
    let texel = |x: usize, y: usize| -> [u32; 4] {
        std::array::from_fn(|k| {
            let at = (y * 1026 + x) * 16 + 4 * k;
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
        })
    };
    for y in 0..1664 {
        let w = if y < 512 {
            1024
        } else if y < 768 {
            512
        } else {
            256
        };
        assert_eq!(texel(0, y), texel(w, y));
        assert_eq!(texel(1, y), texel(w + 1, y));
        for x in 1..=w {
            let pixel = texel(x, y);
            if y < 1536 {
                assert_eq!(pixel, color, "{x},{y}");
            } else {
                let [a, b, energy, weighted] = pixel;
                assert!(
                    (a + b).abs_diff(energy) <= 1 && weighted <= b && energy > 0,
                    "{x},{y}: {pixel:?}"
                );
            }
        }
    }
}

#[test]
fn perf_parallel_lighting() {
    let yaw = crate::fixed::q(32);
    let rows = if *crate::perf::ENABLED { 512 } else { 9 };
    let reference = studio(yaw, 1, rows);
    assert_eq!(reference, studio(yaw, 6, rows));
}
