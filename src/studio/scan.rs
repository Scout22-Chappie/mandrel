//! Studio scan conversion uses global 1/256-pixel edge equations. Bound each
//! row analytically, with top and left samples included. The device compares
//! affine depth for all covering triangles and shades the nearest surface.
use super::*;
use crate::d3d::{self, Gpu};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};
pub const UNIT: i128 = 1 << 60;
#[derive(Clone, Copy, Default)]
pub struct Vertex {
    pub xy: [i64; 2],
    pub depth: i64,
    pub normal: V3,
    pub divisor: Q,
    pub id: u32,
}
impl Vertex {
    pub fn new(p: V2, d: Q, divisor: Q, normal: V3, id: usize, snap: &mut Q) -> Result<Self> {
        if !p.is_finite()
            || p.abs().max_element() >= num(1 << 23)
            || !(ZERO..ONE).contains(&d)
            || divisor <= ZERO
            || !normal.is_finite()
        {
            return Err(bad("unrepresentable projected vertex, depth or normal"));
        }
        let xy = p.to_array().map(|x| {
            let v = x * num(256);
            let lo = v.floor();
            (lo.int() + i128::from(v - lo > MID || v - lo == MID && lo.int() & 1 == 1)) as i64
        });
        *snap = (*snap).max(p.distance(V2::from_array(xy.map(num)) / num(256)));
        Ok(Self {
            xy,
            depth: (d * num(UNIT)).floor().int() as i64,
            normal,
            divisor,
            id: id as u32,
        })
    }
}
pub fn hash(vertices: &[Vertex]) -> String {
    let mut state = crate::material::fingerprint(&[]);
    for v in vertices {
        for a in [v.xy[0], v.xy[1], v.depth, i64::from(v.id)] {
            state = crate::material::extend_fingerprint(state, &a.to_le_bytes());
        }
        for a in v.normal.extend(v.divisor).to_array() {
            state = crate::material::extend_fingerprint(state, &a.0.to_le_bytes());
        }
    }
    format!("{state:016x}")
}
pub fn edge([a, b]: [i64; 2], [c, d]: [i64; 2], [x, y]: [i64; 2]) -> i128 {
    i128::from(c - a) * i128::from(y - b) - i128::from(d - b) * i128::from(x - a)
}
fn pair(v: i128, slope: i128) -> [u32; 4] {
    [
        v as u32,
        (v >> 32) as u32,
        slope as u32,
        (slope >> 32) as u32,
    ]
}
fn round_ratio(n: i128, d: i128) -> i128 {
    (n + n.signum() * (d / 2)) / d
}
type Span = [[u32; 4]; 5];
type Buffers = (Vec<Span>, Vec<u32>, Vec<[u32; 2]>);
fn rows(vertices: &[Vertex], [w, h]: [usize; 2], [vw, _, sx, sy]: [usize; 4]) -> Result<Buffers> {
    let cols = w.div_ceil(64);
    let mut spans = vec![[[0; 4]; 5]];
    let mut buckets = vec![Vec::new(); h * cols];
    let mut references = 0usize;
    for mut tri in vertices.as_chunks::<3>().0.iter().copied() {
        let mut area = edge(tri[0].xy, tri[1].xy, tri[2].xy);
        if area == 0 {
            continue;
        }
        if area < 0 {
            tri.swap(1, 2);
            area = -area
        }
        let y = tri.map(|v| v.xy[1]);
        let start = (*y.iter().min().unwrap()).div_euclid(256).max(sy as i64);
        let end = (*y.iter().max().unwrap())
            .div_euclid(256)
            .min((sy + h - 1) as i64);
        if start > end {
            continue;
        }
        let nearest = tri.iter().map(|v| v.divisor).min().unwrap();
        let attributes = tri.map(|v| {
            let [x, y, z] = (v.normal * (nearest / v.divisor))
                .to_array()
                .map(|n| (n * num(UNIT)).round().int());
            [i128::from(v.depth), x, y, z]
        });
        for row in start..=end {
            let (mut left, mut right) = (0i128, vw as i128 - 1);
            let mut values = [(0, 0); 3];
            for j in 0..3 {
                let a = tri[(j + 1) % 3].xy;
                let b = tri[(j + 2) % 3].xy;
                let e = edge(a, b, [128, row * 256 + 128]);
                let slope = i128::from(a[1] - b[1]) * 256;
                let bound = i128::from(b[1] > a[1] || b[1] == a[1] && b[0] < a[0]);
                values[j] = (e, slope);
                if slope > 0 {
                    left = left.max(-(e - bound).div_euclid(slope))
                } else if slope < 0 {
                    right = right.min((e - bound).div_euclid(-slope))
                } else if e < bound {
                    right = -1;
                }
            }
            let lo = left.max(sx as i128);
            let hi = right.min((sx + w - 1) as i128);
            if lo > hi {
                continue;
            }
            let (x0, x1) = (lo as usize - sx, hi as usize - sx);
            // Evaluate relative to the global left edge, also when a tile
            // starts inside this span. Products fit within 126 signed bits.
            let mut span = [[0; 4]; 5];
            span[0] = [
                x0 as u32,
                x1 as u32,
                (sx as u32).wrapping_sub(left as u32),
                tri[0].id,
            ];
            for i in 0..4 {
                let (mut value, mut step) = (0, 0);
                for ((a, b), attr) in values.into_iter().zip(attributes) {
                    value += (a + b * left) * attr[i];
                    if left < right {
                        step += b * attr[i]
                    }
                }
                span[i + 1] = pair(round_ratio(value, area), round_ratio(step, area));
            }
            references += x1 / 64 - x0 / 64 + 1;
            if spans.len() >= 1_677_721 || references > 33_554_432 {
                return Err(Error::new(
                    "resource_limit",
                    "studio scan buffers exceed 128 MiB per resource",
                ));
            }
            for col in x0 / 64..=x1 / 64 {
                buckets[(row as usize - sy) * cols + col].push(spans.len() as u32)
            }
            spans.push(span);
        }
    }
    let mut indices = vec![0];
    let ranges = buckets
        .into_iter()
        .map(|list| {
            let lo = indices.len() as u32;
            indices.extend(list);
            [lo, indices.len() as u32]
        })
        .collect();
    Ok((spans, indices, ranges))
}
pub(super) fn lights() -> [[i32; 4]; 2] {
    let key = V3::new(-num(55), num(74), num(60)).normalize();
    [key, (key + V3::Z).normalize()].map(|v| {
        v.extend(ZERO)
            .to_array()
            .map(|x| (x * num(16384)).round().int() as i32)
    })
}
pub fn dispatch(
    gpu: &Gpu,
    cs: &ID3D11ComputeShader,
    vertices: &[Vertex],
    size: [usize; 2],
    vp: [usize; 4],
) -> Result<Vec<ID3D11Texture2D>> {
    draw(gpu, cs, vertices, size, vp, None)
}

// Additional vertically stacked AOVs share the exact same visibility sample.
pub(super) struct Diagnostics<'a> {
    pub data: &'a [[i32; 4]],
    pub sky: ID3D11ShaderResourceView,
    pub planes: [u32; 4],
}

pub(super) fn draw(
    gpu: &Gpu,
    cs: &ID3D11ComputeShader,
    vertices: &[Vertex],
    size: [usize; 2],
    vp: [usize; 4],
    diagnostics: Option<Diagnostics<'_>>,
) -> Result<Vec<ID3D11Texture2D>> {
    let (spans, indices, ranges) = rows(vertices, size, vp)?;
    let light = lights();
    let (data, sky, planes) = match diagnostics {
        Some(d) => (d.data, Some(d.sky), d.planes),
        None => (&light[..], None, [1; 4]),
    };
    let inputs = [
        Some(gpu.structured("studio blocks", &ranges)?),
        Some(gpu.structured("studio references", &indices)?),
        Some(gpu.structured("studio spans", &spans)?),
        Some(gpu.structured("studio light", data)?),
        sky,
    ];
    let [w, h] = size.map(|v| v as u32);
    let mut targets = vec![];
    let mut views = vec![];
    for count in planes {
        let tex = d3d::texture(
            gpu,
            "studio integer target",
            d3d::image_desc(
                w,
                h * count,
                DXGI_FORMAT_R32_UINT,
                D3D11_BIND_UNORDERED_ACCESS,
            ),
        )?;
        views.push(Some(gpu.uav(&tex)?));
        targets.push(tex)
    }
    unsafe {
        let ctx = &gpu.ctx;
        ctx.CSSetShader(cs, None);
        ctx.CSSetShaderResources(0, Some(&inputs));
        ctx.CSSetUnorderedAccessViews(0, 4, Some(views.as_ptr()), None);
        ctx.Dispatch(w.div_ceil(64), h, 1);
        ctx.CSSetUnorderedAccessViews(0, 4, Some([None, None, None, None].as_ptr()), None);
        ctx.CSSetShaderResources(0, Some(&[None, None, None, None, None]));
        gpu.check(
            "Dispatch(studio integer)",
            gpu.device.GetDeviceRemovedReason(),
        )?;
    }
    Ok(targets)
}
