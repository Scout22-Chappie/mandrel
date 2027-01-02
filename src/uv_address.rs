//! UV address rasterization without a graphics viewport. Bin on a 16x16
//! grid. Compute the signed edge constants on the CPU at 8 subpixel bits,
//! and evaluate every candidate at every sample in the compute shader.
use crate::{
    d3d::{self, Gpu},
    error::{Error, Result},
    fixed::{MID, V2, q},
    scene::Scene,
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R32_UINT},
    core::s,
};
const TILE: usize = 16;
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Candidate {
    equations: [[i32; 3]; 3],
    face: u32,
}
struct Bins {
    size: usize,
    cols: usize,
    count: usize,
    tiles: Vec<Vec<Candidate>>,
}
impl Bins {
    fn new(size: usize) -> Self {
        let cols = size.div_ceil(TILE);
        Self {
            size,
            cols,
            count: 1,
            tiles: vec![Vec::new(); cols * cols],
        }
    }
    fn insert(&mut self, uv: [V2; 3], face: u32) -> Result<()> {
        let scale = q(self.size * 256);
        let mut p = uv.map(|p| {
            p.to_array().map(|t| {
                let x = t * scale;
                let a = x.floor();
                (a.int() + i128::from(x - a > MID || x - a == MID && a.int() & 1 == 1)) as i64
            })
        });
        let [[x, y], [u, v], [r, s]] = p;
        let area = (u - x) * (s - y) - (v - y) * (r - x);
        if area == 0 {
            return Ok(());
        }
        if area < 0 {
            p.swap(1, 2);
        }
        let limits = |k: usize| {
            let b = p.map(|p| (p[k] as usize / (256 * TILE)).min(self.cols - 1));
            *b.iter().min().unwrap()..=*b.iter().max().unwrap()
        };
        let edges = [0, 1, 2].map(|i| {
            let [ax, ay] = p[i];
            let [bx, by] = p[(i + 1) % 3];
            let (a, b) = (ay - by, bx - ax);
            let exclude = i64::from(by > ay || by == ay && bx < ax);
            // All samples are at (128 + 256*i,128 + 256*j). The discarded
            // remainder is constant over the grid and cannot affect sign.
            let origin = (a * (128 - ax) + b * (128 - ay) - exclude).div_euclid(256);
            [a, b, origin]
        });
        for row in limits(1) {
            'tile: for col in limits(0) {
                let mut equations = [[0; 3]; 3];
                for (eq, [a, b, c]) in equations.iter_mut().zip(edges) {
                    let origin = c + (a * col as i64 + b * row as i64) * TILE as i64;
                    let span = TILE as i64 - 1;
                    if origin + span * (a.max(0) + b.max(0)) < 0 {
                        continue 'tile;
                    }
                    if origin + span * (a.min(0) + b.min(0)) < 0 {
                        // Only crossing edges need an equation. For a D3D11
                        // texture |origin| <= 2*15*16384*256, well below 2^31.
                        *eq = [
                            a as i32,
                            b as i32,
                            i32::try_from(origin).expect("tile edge bound"),
                        ];
                    }
                }
                if self.count == (128 << 20) / size_of::<Candidate>() {
                    return Err(Error::new(
                        "resource_limit",
                        "UV bin buffer exceeds 128 MiB",
                    ));
                }
                self.count += 1;
                self.tiles[row * self.cols + col].push(Candidate { equations, face })
            }
        }
        Ok(())
    }
}
pub fn raster(gpu: &Gpu, size: u32, scene: &Scene, atlas: usize) -> Result<ID3D11Texture2D> {
    let mut bins = Bins::new(size as usize);
    let mut first = 1u32;
    for (i, part) in scene.parts.iter().enumerate() {
        if part.atlas == atlas && part.owner == i {
            for (k, f) in scene.uv.parts[i].iter().enumerate() {
                bins.insert(f.uv, first + k as u32)?;
            }
        }
        first += part.mesh.triangles.len() as u32;
    }
    dispatch(gpu, bins)
}
fn dispatch(gpu: &Gpu, bins: Bins) -> Result<ID3D11Texture2D> {
    let size = bins.size as u32;
    let mut list = Vec::with_capacity(bins.count);
    list.push(Candidate::default());
    let mut tiles = Vec::with_capacity(bins.tiles.len());
    for group in bins.tiles {
        let start = list.len();
        list.extend(group);
        tiles.push([start as u32, list.len() as u32]);
    }
    let code = d3d::compile(
        include_bytes!("uv_address.hlsl"),
        s!("uv_address.hlsl"),
        s!("address"),
        s!("cs_5_0"),
    )?;
    d3d::integer_instructions(gpu, &code)?;
    let cs = gpu.compute(&code)?;
    let inputs = [
        Some(gpu.structured("UV tiles", &tiles)?),
        Some(gpu.structured("UV edge equations", &list)?),
    ];
    let ids = d3d::texture(
        gpu,
        "UV address target",
        d3d::image_desc(
            size,
            size,
            DXGI_FORMAT_R32_UINT,
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
        ),
    )?;
    let out = Some(gpu.uav(&ids)?);
    unsafe {
        let ctx = &gpu.ctx;
        ctx.CSSetShader(&cs, None);
        ctx.CSSetShaderResources(0, Some(&inputs));
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&out), None);
        ctx.Dispatch(bins.cols as u32, bins.cols as u32, 1);
        ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        ctx.CSSetShaderResources(0, Some(&[None, None]));
        gpu.check(
            "Dispatch(UV sample addresses)",
            gpu.device.GetDeviceRemovedReason(),
        )?;
    }
    Ok(ids)
}

#[cfg(feature = "hardware-tests")]
#[test]
fn hardware_matches_unbinned_subpixel_determinants() {
    let gpu = Gpu::new(crate::adapter::Adapter::Hardware).unwrap();
    let mut seed = 37u64;
    for size in [1, 16, 37, 67] {
        let n = (size * 256) as i64;
        let mut rand = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 16) % (n as u64 + 1)) as i64
        };
        let mut cases = vec![
            [[0, 0], [n, 0], [n, n]],
            [[0, 0], [0, n], [n, n]],
            [[n, n]; 3],
        ];
        cases.extend((0..64).map(|_| std::array::from_fn(|_| [rand(), rand()])));
        for faces in [&cases[..2], &cases[2..], &cases[..]] {
            let mut bins = Bins::new(size);
            for (i, p) in faces.iter().enumerate() {
                bins.insert(
                    p.map(|[x, y]| V2::new(q(x) / q(n), q(y) / q(n))),
                    i as u32 + 1,
                )
                .unwrap();
            }
            let data = gpu.read_texture(&dispatch(&gpu, bins).unwrap()).unwrap();
            assert_eq!(data.len(), size * size * 4);
            for (k, &pixel) in data.as_chunks::<4>().0.iter().enumerate() {
                let pt = [(k % size) as i64 * 256 + 128, (k / size) as i64 * 256 + 128];
                let det = |[a, b]: [i64; 2], [c, d]: [i64; 2], [x, y]: [i64; 2]| {
                    (c - a) * (y - b) - (d - b) * (x - a)
                };
                let expected = faces
                    .iter()
                    .rposition(|&[a, b, c]| {
                        let area = det(a, b, c);
                        let ring = if area > 0 { [a, b, c, a] } else { [a, c, b, a] };
                        area != 0
                            && ring.windows(2).all(|e| {
                                let cross = det(e[0], e[1], pt);
                                cross > 0
                                    || cross == 0
                                        && (e[1][1] < e[0][1]
                                            || e[1][1] == e[0][1] && e[1][0] > e[0][0])
                            })
                    })
                    .map_or(0, |i| i as u32 + 1);
                assert_eq!(u32::from_le_bytes(pixel), expected, "{size} {pt:?}");
            }
        }
    }
}
