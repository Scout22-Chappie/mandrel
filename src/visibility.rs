//! Opaque visibility for world contacts and the downlight atlas.
//! Clip in homogeneous Q127.128 before snapping to the subpixel grid.
//! Device-side coverage, strict depth testing and perspective interpolation
//! operate on integer structured buffers. The closest fragment wins.
use crate::{
    camera::Matrix4,
    d3d::{self, Gpu},
    error::{Error, Result},
    fixed::{MID, ONE, Q, V3, V4, ZERO, q},
};
use windows::{
    Win32::Graphics::{Direct3D11::*, Dxgi::Common::*},
    core::s,
};
const TILE: u32 = 8;
fn tile_batch(ranges: &[[u32; 4]]) -> usize {
    let first = ranges[0][0];
    ranges[..ranges.len().min(1024)]
        .partition_point(|r| r[1] - first <= 32768)
        .max(1)
}
#[test]
fn dense_tile_batches_preserve_whole_spans() {
    assert_eq!(tile_batch(&[[0, 1, 0, 0]; 1025]), 1024);
    let spans = [
        [15, 25, 0, 0],
        [25, 32783, 0, 8],
        [32783, 81000, 0, 16],
        [81000, 81001, 0, 24],
    ];
    assert_eq!(tile_batch(&spans), 2);
    assert_eq!(tile_batch(&spans[2..]), 1);
    assert_eq!(tile_batch(&spans[3..]), 1);
}
#[derive(Copy, Clone)]
pub struct Point {
    pub world: V3,
    pub side: Q,
}
#[derive(Copy, Clone)]
struct Clip {
    p: Point,
    h: V4,
}
impl Clip {
    fn distance(self, plane: usize) -> Q {
        let h = self.h;
        match plane {
            0 => self.p.side,
            1 => h.z,
            2 => h.w - h.z,
            3 => h.x + h.w,
            4 => h.w - h.x,
            5 => h.y + h.w,
            6 => h.w - h.y,
            _ => unreachable!(),
        }
    }
    fn cut(self, b: Self, da: Q, db: Q) -> Self {
        // Always start from the inside endpoint. Sharing an edge in
        // opposite order must give the same intersection, bit for bit.
        if da < ZERO {
            return b.cut(self, db, da);
        }
        let t = da / (da - db);
        Self {
            h: self.h.lerp(b.h, t),
            p: Point {
                world: self.p.world.lerp(b.p.world, t),
                side: self.p.side.lerp(b.p.side, t),
            },
        }
    }
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Corner {
    xy: [i32; 2],
    depth: [u32; 2],
    inverse: [u32; 2],
    xyz: [[u32; 2]; 3],
}
fn words(code: i64) -> [u32; 2] {
    [code as u32, (code >> 32) as u32]
}
fn corner(v: Clip, tile: [u32; 4], min_w: Q, shadow: bool) -> Result<Corner> {
    let [x, y, w, h] = tile;
    let projected = v.h / v.h.w;
    let screen = [
        q(x) * q(256) + (ONE + projected.x) * q(w * 128),
        q(y) * q(256) + (ONE - projected.y) * q(h * 128),
    ];
    let xy = screen.map(|v| {
        let a = v.int();
        (a + i128::from(v.fract() > MID || v.fract() == MID && a & 1 == 1)) as i32
    });
    let coords = if shadow {
        [v.h.w, ZERO, ZERO]
    } else {
        v.p.world.to_array()
    };
    let mut xyz = [[0; 2]; 3];
    for (dst, c) in xyz.iter_mut().zip(coords) {
        let code = (c * q(1u64 << 32)).round();
        if !code.is_finite() || code < q(i64::MIN) || code > q(i64::MAX) {
            return Err(Error::new(
                "gpu_range",
                format!("contact coordinate outside Q31.32: {c}"),
            ));
        }
        *dst = words(code.int() as i64);
    }
    let scale = q(1u64 << 60);
    let inverse = (min_w / v.h.w * scale).round();
    if inverse < q(1u64 << 31) {
        return Err(Error::new(
            "gpu_range",
            "perspective weight has insufficient precision",
        ));
    }
    Ok(Corner {
        xy,
        depth: words((projected.z * scale).round().int() as i64),
        inverse: words(inverse.int() as i64),
        xyz,
    })
}
pub struct Bins {
    size: [u32; 2],
    cols: u32,
    tiles: Vec<Vec<u32>>,
    tris: Vec<[Corner; 3]>,
    shadow: bool,
    stream: Option<(u32, bool, bool)>,
    sources: Vec<u32>,
    count: usize,
}
impl Bins {
    pub fn new(size: [u32; 2], shadow: bool) -> Self {
        let [cols, rows] = size.map(|v| v.div_ceil(TILE));
        Self {
            size,
            cols,
            tiles: vec![vec![]; (cols * rows) as usize],
            tris: vec![[Corner::default(); 3]],
            shadow,
            stream: None,
            sources: vec![0],
            count: 1,
        }
    }
    pub fn surface(size: [u32; 2], first: u32, both_sides: bool, multi: bool) -> Self {
        let mut bins = Self::new(size, false);
        bins.stream = Some((first, both_sides, multi));
        bins
    }
    pub fn project(
        &mut self,
        points: impl Iterator<Item = [Point; 3]>,
        matrix: Matrix4,
        tile: [u32; 4],
    ) -> Result<()> {
        let _perf = crate::perf::span("projection_ns");
        let m = matrix.to_cols_array();
        let rows: [V4; 4] =
            std::array::from_fn(|r| V4::from_array(std::array::from_fn(|i| m[4 * i + r])));
        let mut recent: [Option<(V3, V4)>; 3] = [None; 3];
        let mut a = Vec::with_capacity(12);
        let mut b = Vec::with_capacity(12);
        'face: for (face, tri) in points.enumerate() {
            a.clear();
            let last = recent;
            for (i, mut p) in tri.into_iter().enumerate() {
                let h = last
                    .iter()
                    .flatten()
                    .find_map(|&(v, h)| (v == p.world).then_some(h))
                    .unwrap_or_else(|| V4::from_array(rows.map(|r| r.dot(p.world.extend(ONE)))));
                recent[i] = Some((p.world, h));
                if !h.is_finite() {
                    return Err(Error::new("gpu_range", "clip transform overflow"));
                }
                if self.stream.is_some() {
                    p.world =
                        V3::from_array(std::array::from_fn(|k| if i == k { ONE } else { ZERO }));
                }
                a.push(Clip { p, h });
            }
            for plane in 0..7 {
                if a.iter().all(|v| v.distance(plane) >= ZERO) {
                    continue;
                }
                b.clear();
                let mut last = *a.last().unwrap();
                let mut da = last.distance(plane);
                for &v in &a {
                    let db = v.distance(plane);
                    if (da < ZERO) != (db < ZERO) {
                        b.push(last.cut(v, da, db))
                    }
                    if db >= ZERO {
                        b.push(v)
                    }
                    last = v;
                    da = db;
                }
                if b.len() < 3 {
                    continue 'face;
                }
                std::mem::swap(&mut a, &mut b);
            }
            for i in 2..a.len() {
                let [u, v, w] = [a[0], a[i], a[i - 1]];
                let min_w = u.h.w.min(v.h.w).min(w.h.w);
                if min_w <= ZERO {
                    return Err(Error::new("invalid_camera", "nonpositive clip denominator"));
                }
                let corner = |c| corner(c, tile, min_w, self.shadow);
                self.bin([corner(u)?, corner(v)?, corner(w)?], face as u32)?;
            }
        }
        Ok(())
    }
    fn bin(&mut self, mut tri: [Corner; 3], face: u32) -> Result<()> {
        let mut p = tri.map(|c| c.xy.map(i64::from));
        let [[x, y], [u, v], [r, s]] = p;
        // The fan was reversed for screen Y. Reject back faces and zero area.
        let area = (u - x) * (s - y) - (v - y) * (r - x);
        let (first, both, multi) = self.stream.unwrap_or((0, false, false));
        if area == 0 || area < 0 && !both {
            return Ok(());
        }
        if area < 0 {
            tri.swap(1, 2);
            p.swap(1, 2)
        }
        if self.stream.is_some() {
            self.sources
                .push((first + face * 3) | (u32::from(area < 0) << 31));
        }
        let limits = |k: usize| {
            let t = p.map(|p| (p[k] as u32 / (256 * TILE)).min(self.size[k].div_ceil(TILE) - 1));
            *t.iter().min().unwrap()..=*t.iter().max().unwrap()
        };
        let edges = [0, 1, 2].map(|i| {
            let [x, y] = p[i];
            let [u, v] = p[(i + 1) % 3];
            let (a, b) = (y - v, u - x);
            let bias = i64::from(y < v || y == v && x > u);
            let c = a * (128 - x) + b * (128 - y) - bias
                + if multi { 96 * (a.abs() + b.abs()) } else { 0 };
            [
                a,
                b,
                c + 256 * (i64::from(TILE) - 1) * (a.max(0) + b.max(0)),
            ]
        });
        let idx = self.tris.len() as u32;
        for row in limits(1) {
            for col in limits(0) {
                if edges.iter().any(|&[a, b, c]| {
                    c + 256 * i64::from(TILE) * (a * i64::from(col) + b * i64::from(row)) < 0
                }) {
                    continue;
                }
                self.tiles[(row * self.cols + col) as usize].push(idx);
                self.count += 1;
            }
        }
        self.tris.push(tri);
        if self.count > (128 << 20) / 4 || self.tris.len() > (128 << 20) / size_of::<[Corner; 3]>()
        {
            return Err(Error::new(
                "resource_limit",
                "visibility buffer exceeds 128 MiB",
            ));
        }
        Ok(())
    }
    pub fn dispatch<T>(
        self,
        gpu: &Gpu,
        engine: &crate::compute::Engine,
        shader: &crate::compute::Program,
        bindings: crate::compute::Bindings<'_>,
        constants: &T,
        lanes: u32,
    ) -> Result<()> {
        // Empty tiles need no dispatch. The ranges contain global pixel
        // offsets, so a sparse material group can cover disjoint regions.
        let mut ranges = Vec::new();
        let mut list = Vec::with_capacity(self.count);
        for (i, tile) in self.tiles.into_iter().enumerate() {
            if tile.is_empty() {
                continue;
            }
            let at = list.len() as u32;
            list.extend(tile);
            ranges.push([
                at,
                list.len() as u32,
                (i as u32 % self.cols) * TILE,
                (i as u32 / self.cols) * TILE,
            ]);
        }
        if ranges.is_empty() {
            return Ok(());
        }
        let candidates = engine.upload("screen candidates", &list)?;
        let faces = engine.upload("screen faces", &self.tris)?;
        let sources = engine.upload("screen attributes", &self.sources)?;
        // Each span owns an entire disjoint 8x8 tile. Bound work per
        // submission without splitting the depth or transparency order
        // of a pixel, even on dense silhouettes with many hidden faces.
        let mut ranges = ranges.as_slice();
        while !ranges.is_empty() {
            let n = tile_batch(ranges);
            let spans = engine.upload("screen spans", &ranges[..n])?;
            let mut bound = crate::compute::Bindings::new(bindings.outputs);
            bound.textures = bindings.textures;
            bound.buffers = bindings.buffers;
            bound.optional_stride = bindings.optional_stride;
            bound.buffers[14..].copy_from_slice(&[
                Some(&spans),
                Some(&candidates),
                Some(&faces),
                Some(&sources),
            ]);
            engine.run(gpu, shader, &bound, constants, [2 * n as u32, 2, lanes])?;
            ranges = &ranges[n..];
        }
        Ok(())
    }
    pub fn draw(self, gpu: &Gpu) -> Result<Vec<ID3D11Texture2D>> {
        let source = if self.shadow {
            concat!(
                "#define SHADOW 1\n",
                include_str!("screen_math.hlsl"),
                include_str!("optics.hlsl"),
                include_str!("visibility.hlsl")
            )
        } else {
            concat!(
                include_str!("screen_math.hlsl"),
                include_str!("optics.hlsl"),
                include_str!("visibility.hlsl")
            )
        };
        let code = d3d::compile(
            source.as_bytes(),
            s!("visibility.hlsl"),
            s!("visibility"),
            s!("cs_5_0"),
        )?;
        d3d::integer_instructions(gpu, &code)?;
        let cs = gpu.compute(&code)?;
        let mut list = Vec::with_capacity(self.count);
        list.push(0);
        let ranges: Vec<_> = self
            .tiles
            .into_iter()
            .map(|tile| {
                let start = list.len();
                list.extend(tile);
                [start as u32, list.len() as u32]
            })
            .collect();
        let inputs = [
            Some(gpu.structured("visibility tile spans", &ranges)?),
            Some(gpu.structured("visibility candidates", &list)?),
            Some(gpu.structured("visibility faces", &self.tris)?),
        ];
        let [w, h] = self.size;
        let (count, format) = if self.shadow {
            (1, DXGI_FORMAT_R32_UINT)
        } else {
            (2, DXGI_FORMAT_R32G32B32A32_UINT)
        };
        let mut maps = Vec::new();
        let mut outputs = Vec::new();
        for _ in 0..count {
            let t = d3d::texture(
                gpu,
                "integer visibility",
                d3d::image_desc(
                    w,
                    h,
                    format,
                    D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
                ),
            )?;
            outputs.push(Some(gpu.uav(&t)?));
            maps.push(t);
        }
        unsafe {
            let ctx = &gpu.ctx;
            ctx.CSSetShader(&cs, None);
            ctx.CSSetShaderResources(0, Some(&inputs));
            ctx.CSSetUnorderedAccessViews(0, count, Some(outputs.as_ptr()), None);
            ctx.Dispatch(self.cols, h.div_ceil(TILE), 1);
            ctx.CSSetUnorderedAccessViews(0, count, Some([None, None].as_ptr()), None);
            ctx.CSSetShaderResources(0, Some(&[None, None, None]));
            gpu.check("opaque visibility", gpu.device.GetDeviceRemovedReason())?;
        }
        Ok(maps)
    }
}

#[cfg(all(test, feature = "hardware-tests"))]
mod tests {
    use super::*;
    use crate::adapter::Adapter;

    fn perspective(near: Q) -> Matrix4 {
        Matrix4::from_rows(
            V4::new(ONE, ZERO, ZERO, ZERO),
            V4::new(ZERO, ONE, ZERO, ZERO),
            V4::new(ZERO, ZERO, ONE, -near),
            V4::new(ZERO, ZERO, ONE, ZERO),
        )
    }
    fn quad(left: Q, right: Q, cut: bool) -> [[Point; 3]; 2] {
        let p = |x: Q, y: Q, z: Q| Point {
            world: V3::new(x * z, y * z, z),
            side: if cut { x * z } else { ONE },
        };
        let a = p(-ONE, -ONE, left);
        let b = p(ONE, -ONE, right);
        let c = p(ONE, ONE, right);
        let d = p(-ONE, ONE, left);
        [[a, b, c], [a, c, d]]
    }
    fn data(gpu: &Gpu, t: &ID3D11Texture2D) -> Vec<u32> {
        gpu.read_texture(t)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|x| u32::from_le_bytes(*x))
            .collect()
    }
    #[test]
    fn hardware_perspective_occlusion_and_clipping() {
        let gpu = Gpu::new(Adapter::Hardware).unwrap();
        let size = [32, 32];
        let near = quad(ONE, q(2), false);
        let far = quad(q(3), q(3), false);
        let mut back = quad(MID, MID, false);
        for face in &mut back {
            face.swap(1, 2)
        }
        for reversed in [false, true] {
            let mut bins = Bins::new(size, false);
            let mut faces = [near, far, back].concat();
            if reversed {
                faces.reverse()
            }
            bins.project(faces.into_iter(), perspective(MID), [0, 0, 32, 32])
                .unwrap();
            let images = bins.draw(&gpu).unwrap();
            let lo = data(&gpu, &images[0]);
            let hi = data(&gpu, &images[1]);
            for j in 0..32 {
                for i in 0..32 {
                    let k = 4 * (32 * j + i);
                    assert_eq!(lo[k + 3], 1, "hole at {i},{j}");
                    assert_eq!(hi[k + 3], 1);
                    let x = q(2 * i + 1) / q(32) - ONE;
                    let y = ONE - q(2 * j + 1) / q(32);
                    // Independent intersection of the pixel ray with 3z-x=4.
                    let z = q(4) / (q(3) - x);
                    for (lane, v) in [x * z, y * z, z].into_iter().enumerate() {
                        let raw = (i64::from(hi[k + lane]) << 32) | i64::from(lo[k + lane]);
                        assert!(
                            (q(raw) / q(1u64 << 32) - v).abs() <= q(4) / q(1u64 << 31),
                            "{i},{j} lane {lane}: {raw} vs {v}"
                        );
                    }
                }
            }
        }
        for cut in [false, true] {
            let mut bins = Bins::new([36, 39], true);
            let near_plane = if cut { MID } else { q(8) / q(7) };
            bins.project(
                quad(ONE, q(2), cut).into_iter(),
                perspective(near_plane),
                [2, 3, 32, 32],
            )
            .unwrap();
            let values = data(&gpu, &bins.draw(&gpu).unwrap()[0]);
            for j in 0..39 {
                for i in 0..36 {
                    let measured = values[j * 36 + i];
                    let start = if cut { 18 } else { 10 };
                    if !(start..34).contains(&i) || !(3..35).contains(&j) {
                        assert_eq!(measured, 12 << 28, "outside at {i},{j}");
                    } else {
                        let x = q(2 * (i - 2) + 1) / q(32) - ONE;
                        let z = q(4) / (q(3) - x);
                        assert!(
                            (q(measured) - z * q(1u32 << 28)).abs() <= ONE,
                            "shadow {i},{j}: {measured} vs {z}"
                        );
                    }
                }
            }
        }
    }
}
