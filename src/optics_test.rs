//! Test the production optical functions directly with a compute dispatch.
//! Compare against the unexpanded analytical formula in Q127.128.
#![cfg(feature = "hardware-tests")]
use crate::{
    adapter::Adapter,
    d3d::{self, Gpu},
    error::{Error, Result},
    fixed::{ONE, ZERO, q},
};
use windows::{
    Win32::Graphics::{
        Direct3D::ID3DBlob, Direct3D11::*, Dxgi::Common::DXGI_FORMAT_R32G32B32A32_UINT,
    },
    core::{PCSTR, s},
};

#[test]
fn hardware_conductor_sweep() {
    const UNIT: u32 = 1 << 30;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let mut cases = Vec::new();
    for v in [0, 1, UNIT / 7, UNIT / 2, UNIT - 1, UNIT] {
        for f in [0, UNIT / 3, UNIT] {
            for m in [0, UNIT] {
                for t in [0, UNIT] {
                    cases.push([f, m, t, v]);
                }
            }
        }
    }
    let mut random = 0x9837abcd_u32;
    while cases.len() < 4096 {
        cases.push(std::array::from_fn(|_| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random >> 2
        }));
    }
    let shader = concat!(
        include_str!("screen_math.hlsl"),
        include_str!("optics.hlsl"),
        r#"
StructuredBuffer<uint4> inputs:register(t0);
RWTexture2D<uint4> target:register(u0);
[numthreads(64,1,1)]
void verify(uint3 id:SV_DispatchThreadID){
    uint4 x=inputs[id.x];
    uint2 w=widthCode(x.x,x.w);
    target[uint2(id.x,0)]=uint4(fresnelCode(x.x,x.y,x.z,x.w).x,
        correctionCode(x.x,x.y,x.z).x,w);
    uint3 h=uint3(x.y,x.z,x.w);
    if(!any(h))h.z=UNIT30;
    uint3 l=uint3(x.z,x.y,x.x);
    target[uint2(id.x,1)]=uint4(distributionCode(h,w),visibilityCode(h,l,w));
    target[uint2(id.x,2)]=uint4(effectiveCode(w),diffuseCode(x.xxx,x.yyy,x.z));
}
"#
    );
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("optics.hlsl"),
        s!("verify"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let cs = gpu.compute(&blob).unwrap();
    let data = gpu.structured("optical inputs", &cases).unwrap();
    let result = d3d::texture(
        &gpu,
        "optical outputs",
        d3d::image_desc(
            4096,
            3,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let out = Some(gpu.uav(&result).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(0, Some(&[Some(data)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&out), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("optics", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let bytes = gpu.read_texture(&result).unwrap();
    assert_eq!(bytes.len(), cases.len() * 16 * 3);
    for (i, input) in cases.into_iter().enumerate() {
        let row = &bytes[16 * i..16 * (i + 1)];
        let [f, m, t, v] = input.map(|x| q(x) / q(UNIT));
        let ref_cos = ONE / q(7);
        let peak = ref_cos * (ONE - ref_cos).powi(6);
        let c = m * (ONE - t) * (f + (ONE - f) * (ONE - ref_cos).powi(5)) / peak;
        let direct =
            (f + (ONE - f) * (ONE - v).powi(5) - c * v * (ONE - v).powi(6)).clamp(ZERO, ONE);
        let a = (f * f).max(ONE / q(2500));
        let wide = a + (ONE - a) * v * v;
        let words = |y: usize| -> [u32; 4] {
            std::array::from_fn(|j| {
                let p = (4096 * y + i) * 16 + j * 4;
                u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap())
            })
        };
        let [ax, ay] = [words(0)[2], words(0)[3]].map(|x| q(x) / q(UNIT));
        let [d0, d1, s0, s1] = words(1);
        let unit = q(1u64 << 32);
        let density = q(d1) + q(d0) / unit;
        let smith = q(s1) + q(s0) / unit;
        let z = if m + t + v == ZERO { ONE } else { v };
        // The half vector in the BRDF is a normalized direction.
        let h2 = ((m / ax).powi(2) + (t / ay).powi(2) + z * z) / (m * m + t * t + z * z);
        let reference = ONE / (crate::fixed::PI * ax * ay * h2 * h2);
        // The scaled vector has two rounded Q30 components. The
        // fourth-power denominator amplifies their error near the pole.
        let length = h2.sqrt() * ay;
        let bound = reference * (q(12) / q(UNIT) / length + q(2) / unit * ax / ay) + q(2) / unit;
        assert!(
            (reference - density).abs() <= bound,
            "{input:?} D {density} != {reference}"
        );
        let view = ((ax * m).powi(2) + (ay * t).powi(2) + z * z).sqrt();
        let light = ((ax * t).powi(2) + (ay * m).powi(2) + f * f).sqrt();
        let denom = (f * view + z * light).max(ONE / q(10000000));
        let masking = ONE / (q(2) * denom);
        let error = masking * (q(3) * (f + z) / q(UNIT) + ONE / q(1u64 << 59)) / denom + ONE / unit;
        assert!(
            (masking - smith).abs() <= error,
            "{input:?} masking {smith} != {masking}"
        );
        let [rough, r, g, b] = words(2);
        assert_eq!([g, b], [r, r]);
        assert!((q(r) - q(UNIT) * f * (ONE - m) * (ONE - t) / crate::fixed::PI).abs() <= q(2));
        assert!((q(rough) - q(UNIT) * (ax * ay).sqrt().sqrt()).abs() <= q(14));
        // Multiplication and the final code round at most half a unit each.
        // The angular polynomial amplifies its input error by at most 18.
        for ((expected, limit), word) in [(direct, 32), (c / q(16), 5), (wide, 3), (a, 1)]
            .into_iter()
            .zip(row.as_chunks::<4>().0)
        {
            let actual = u32::from_le_bytes(*word);
            assert!(
                (expected * q(UNIT) - q(actual)).abs() <= q(limit),
                "{input:?} {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn hardware_textile_periods_and_stitches() {
    use crate::fixed::{MID, TAU};
    const SCALE: i32 = 1 << 27;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let shader = concat!(
        include_str!("textile.hlsl"),
        include_str!("cloth.hlsl"),
        include_str!("cloth_sample.hlsl"),
        include_str!("laminate.hlsl"),
        include_str!("laminate_sample.hlsl"),
        r#"
StructuredBuffer<YarnPoint> points:register(t0);
RWTexture2D<uint4> result:register(u0);
[numthreads(64,1,1)]
void testWeave(uint3 id:SV_DispatchThreadID){
    YarnPoint taps[5];
    [unroll]for(uint k=0;k<5;k++)taps[k]=points[(id.x+k)%512u];
    int4 a=sampleKnit(taps,15u,false);
    int2 seam;
    int3 b=sampleWoven(taps,21u,seam);
    result[id.xy]=asuint(int4(a.z,a.w,b.z,seam.x));
    result[uint2(id.x,1)]=asuint(int4(a.xy,b.xy));
    result[uint2(id.x,2)]=asuint(int4(fxSin(taps[0].phase.x),scaledCycles(taps[0].cell.y,taps[0].phase.y,118u),
        knit(taps[0],16u,true),wovenHeight(taps[0],19u)));
}
"#
    );
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("textile.hlsl"),
        s!("testWeave"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let cs = gpu.compute(&blob).unwrap();
    let mut state = 139u32;
    let mut rand = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        (state >> 5) as i32
    };
    let cases: Vec<_> = (0..512)
        .map(|i| {
            [
                i - 256,
                1000 * i - 333333,
                match i % 7 {
                    0 => 0,
                    1 => SCALE - 1,
                    2 => SCALE / 4,
                    _ => rand(),
                },
                rand(),
                i * (SCALE / 64),
                rand(),
            ]
        })
        .collect();
    let input = gpu.structured("fabric coordinates", &cases).unwrap();
    let tex = d3d::texture(
        &gpu,
        "fabric samples",
        d3d::image_desc(
            512,
            3,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let target = Some(gpu.uav(&tex).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(0, Some(&[Some(input)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&target), None);
        gpu.ctx.Dispatch(8, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("fabric sampling", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let data = gpu.read_texture(&tex).unwrap();
    assert_eq!(data.len(), 512 * 3 * 16);
    let k = |n| q(n) / q(1000);
    let value = |n| q(n) / q(SCALE);
    let expected: Vec<_> = cases
        .iter()
        .map(|&[i, j, u, v, d, l]| {
            let (x, y) = (q(i) + value(u), q(j) + value(v));
            let (a, b) = (x * TAU, y * TAU);
            let groove = |lo, hi, t: crate::fixed::Q| {
                let r = ((t - k(lo)) / (k(hi) - k(lo))).clamp(ZERO, ONE);
                ONE - r * r * (q(3) - q(2) * r)
            };
            let seam = |s, t| (value(d) - k(s)).abs().min((value(d) - k(t)).abs());
            let lock = (value(l) - MID).abs();
            let c = seam(3300, 6700);
            let g = groove(190, 920, c);
            let trim = k(980) * groove(120, 480, c) * groove(250, 460, lock) - k(630) * g;
            let jersey = k(160) * (q(2) * a + k(1700) * (b + k(730) * a.sin()).sin()).cos()
                + k(220) * (b + k(870) * a.sin()).cos();
            let t = seam(1420, 3420);
            let field = groove(160, 690, t);
            let hems = k(910) * groove(150, 360, t) * groove(260, 450, lock) - k(720) * field;
            let weave = k(290) * (a + q(2) * b).cos()
                + k(190) * (a - q(2) * b).cos()
                + k(90) * (q(3) * a).cos();
            let py = y * q(118) / q(100);
            let px = x * k(840) + MID * py.floor();
            let radius = ((px.fract() - MID) * k(930)).hypot((py.fract() - MID) * k(1080));
            let oval = k(90) * (a * k(3350) + k(1300) * (b * k(2360)).sin()).cos()
                + k(60) * (b * k(4720)).cos()
                - k(830) * groove(190, 390, radius);
            [
                jersey + trim,
                g,
                weave + hems,
                field,
                a.sin(),
                py - q(2) * (py * MID).floor(),
                k(410) * (a * k(690)).cos() + jersey * MID + trim,
                oval + hems,
            ]
        })
        .collect();
    for (i, e) in expected.iter().enumerate() {
        let at = |j: usize| expected[(i + j) % 512];
        let delta = |k: usize| [at(1)[k] - at(2)[k], at(3)[k] - at(4)[k]];
        let [t, b] = delta(0);
        let [u, v] = delta(2);
        for (row, want) in [
            [e[0], e[1], e[2], e[3]],
            [t, b, u, v],
            [e[4], e[5], e[6], e[7]],
        ]
        .into_iter()
        .enumerate()
        {
            let start = (row * 512 + i) * 16;
            for (lane, n) in want.into_iter().enumerate() {
                let code = i32::from_le_bytes(
                    data[start + lane * 4..start + lane * 4 + 4]
                        .try_into()
                        .unwrap(),
                );
                if row == 2 && lane == 1 {
                    let absolute =
                        i64::from(cases[i][1]) * i64::from(SCALE) + i64::from(cases[i][3]);
                    let rounded = (absolute * 118 + 50)
                        .div_euclid(100)
                        .rem_euclid(2 * i64::from(SCALE));
                    assert_eq!(i64::from(code), rounded);
                }
                let diff = (n - value(code)).abs();
                // A period modulo two identifies endpoints. The phase
                // rounds once. Bound amplified mask/derivative errors by
                // one sixteenth of a 16-bit texture quantum.
                let bound = if row == 2 && lane == 1 {
                    MID / q(SCALE)
                } else {
                    ONE / q(1 << 20)
                };
                let error = if row == 2 && lane == 1 {
                    diff.min((q(2) - diff).abs())
                } else {
                    diff
                };
                assert!(
                    error <= bound,
                    "sample {i} row {row} lane {lane} error {error}"
                );
            }
        }
    }
}

#[test]
fn hardware_fibers_and_plates() {
    const UNIT: i32 = 1 << 27;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();

    let body = r#"
RWTexture2D<uint4> image:register(u0);
[numthreads(64,1,1)]
void check(uint3 id:SV_DispatchThreadID){
    int t=int(id.x%256u)*(FX/256);
    int y=int(id.x/256u)*(FX/16);
    uint count=(id.x&1u)==0u?40u:120u;
    FiberData fiber=strand(int2(y,t),count,FX/128,FX,hash(id.x/256u),FX/2,FX/2,FX/5,FX);
    image[uint2(id.x,0)]=asuint(fiber.base);
    image[uint2(id.x,1)]=asuint(fiber.normal);
    image[uint2(id.x,2)]=asuint(int4(ridgeBell(t),shingle(int2(t,y),1),shingle(int2((t+FX/2)&(FX-1),y),0),
            azimuthTurns(int2(fxCos(t),fxSin(t)))));
}
"#;
    let shader = [
        include_str!("textile.hlsl"),
        include_str!("noise.hlsl"),
        include_str!("hair/fiber.hlsl"),
        include_str!("scales.hlsl"),
        body,
    ]
    .concat();
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("strand.hlsl"),
        s!("check"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let cs = gpu.compute(&blob).unwrap();
    let result = d3d::texture(
        &gpu,
        "strand and plate samples",
        d3d::image_desc(
            4096,
            3,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let out = Some(gpu.uav(&result).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&out), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check(
            "strand and plate samples",
            gpu.device.GetDeviceRemovedReason(),
        )
        .unwrap();
    }
    let data = gpu.read_texture(&result).unwrap();
    assert_eq!(data.len(), 4096 * 3 * 16);
    let read = |x: usize, y: usize| -> [i32; 4] {
        std::array::from_fn(|i| {
            let k = (y * 4096 + x) * 16 + i * 4;
            i32::from_le_bytes(data[k..k + 4].try_into().unwrap())
        })
    };
    let mut sums = [0i64; 2];
    for i in 0..4096 {
        let alpha = read(i, 0)[3];
        assert!((0..=UNIT).contains(&alpha));
        if i % 256 == 0 {
            assert_eq!(alpha, 0);
        }
        sums[i % 2] += i64::from(alpha);
        let [x, y, z, w] = read(i, 1);
        assert_eq!(w, UNIT);
        let norm = [x, y, z]
            .map(|v| i64::from(v).pow(2))
            .into_iter()
            .sum::<i64>();
        assert!((norm - i64::from(UNIT).pow(2)).abs() <= 8 * i64::from(UNIT));
        let [bell, even, odd, angle] = read(i, 2);
        assert_eq!(even, odd);
        let turn = (i % 256) as i32 * (UNIT / 256);
        let t = q(turn) / q(UNIT);
        assert!((q(bell) / q(UNIT) - (-q(19) * t * t).exp()).abs() < ONE / q(1000000));
        assert!(((angle - turn + UNIT / 2).rem_euclid(UNIT) - UNIT / 2).abs() <= 32);
    }
    assert!(sums.into_iter().all(|v| v > 0));
}

#[test]
fn hardware_profiles() {
    const UNIT: i32 = 1 << 27;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let source = concat!(
        include_str!("textile.hlsl"),
        include_str!("noise.hlsl"),
        include_str!("graph_noise.hlsl"),
        include_str!("skin.hlsl"),
        include_str!("organic.hlsl"),
        include_str!("human/portrait/tissue.hlsl"),
        r#"
RWTexture2D<uint4> result:register(u0);
[numthreads(64,1,1)]
void samples(uint3 tid:SV_DispatchThreadID){
    int i=int(tid.x)-2048;
    int x=i*512;
    int3 loc=int3(x,0,90*MM);
    int phase=i*(FX/4096);
    int pore=noiseCode(int3(i,-i,i),int3(0,0,0),tid.x);
    int h=tissueHeight(loc,25u,pore,0,phase);
    result[tid.xy]=asuint(int4(gaussian(x,2*MM),h,pore,eyeRadius(loc.xy)));
    int3 a=FX/2;
    int r=FX/2;
    tissueFinish(25u,loc,loc.xy,pore,pore,pore,tid.x,a,r);
    result[uint2(tid.x,1)]=asuint(int4(a,r));
    int3 b=FX/2;
    int rough=FX/2;
    organicFinish(11u,loc,loc.xy,0,FX/2,FX/2,0,0,tid.x,0,0,b,rough);
    result[uint2(tid.x,2)]=asuint(int4(b,rough));
    result[uint2(tid.x,3)]=asuint(int4(twillCode(int2(i,i),int2(phase+FX/2,0)),twillCode(int2(i+4,i),int2(phase+FX/2,0)),
        noiseCode(int3(i,-i,i)-1,FX,tid.x),locksAngle(int3(x,1650*MM,20*MM))));
    int3 fraction=int3(randomCode(tid.x),randomCode(tid.x+1),randomCode(tid.x+2));
    int jitter=(tid.x&2u)?FX:0;
    int3 distances=cellRadii(int3(i,-i,3*i),fraction,(tid.x&1u)!=0u,jitter,tid.x);
    result[uint2(tid.x,4)]=asuint(int4(distances,jitter));
}
"#
    );
    let code = d3d::compile(
        source.as_bytes(),
        s!("skin.hlsl"),
        s!("samples"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &code).unwrap();
    let cs = gpu.compute(&code).unwrap();
    let tex = d3d::texture(
        &gpu,
        "tissue samples",
        d3d::image_desc(
            4096,
            5,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let view = Some(gpu.uav(&tex).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("tissue samples", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let data = gpu.read_texture(&tex).unwrap();
    assert_eq!(data.len(), 4096 * 5 * 16);
    for i in 0..4096 {
        let read = |y: usize| -> [i32; 4] {
            std::array::from_fn(|j| {
                let p = (4096 * y + i) * 16 + j * 4;
                i32::from_le_bytes(data[p..p + 4].try_into().unwrap())
            })
        };
        check_cells(i as u32, read(4));
        let [bell, h, pore, radius] = read(0);
        let x = (i as i32 - 2048) * 512;
        let t = q(x) / q(200000);
        assert!((q(bell) / q(UNIT) - (-t * t).exp()).abs() <= ONE / q(1000000));
        assert!(
            (radius - x.abs().min(800000)).abs() <= 1,
            "radius {x} {radius}"
        );
        assert!((q(h) - q(410) * q(pore - UNIT / 2) / q(1000)).abs() <= ONE);
        let [warp, repeated, edge, part] = read(3);
        assert_eq!(warp, repeated);
        assert_eq!(pore, edge);
        assert!(part.abs() < UNIT);
        for row in [1, 2] {
            let [r, g, b, rough] = read(row);
            assert_eq!(rough, UNIT / 2);
            assert!([r, g, b].into_iter().all(|v| (0..=UNIT).contains(&v)));
            if x.abs() <= 2 * 100000 {
                // The second eye model casts an upper-lid shadow even
                // across the pupil, beginning at |x| = 5/3 mm on y=0.
                let u =
                    ((q(18) * q(x.abs()) / q(10000000) - q(3) / q(10)) * q(10) / q(51)).max(ZERO);
                let occlusion = if row == 2 {
                    q(78) / q(100) * u * u * (q(3) - q(2) * u)
                } else {
                    ZERO
                };
                let pupil = q(row + 1) * q(UNIT) / q(1000) * (ONE - occlusion);
                assert!(
                    [r, g, b].into_iter().all(|v| (q(v) - pupil).abs() <= ONE),
                    "{row} {i}: {r},{g},{b} expected {pupil}"
                );
            }
        }
    }
}

// Enumerate a larger cube, with no spatial rejection or running minima.
fn check_cells(seed: u32, [first, gap, id, jitter]: [i32; 4]) {
    fn scramble(v: u32) -> u32 {
        let a = (v ^ (v >> 16)).wrapping_mul(0x7feb352d);
        let b = (a ^ (a >> 15)).wrapping_mul(0x846ca68b);
        b ^ (b >> 16)
    }
    let random = |k: u32| i64::from(scramble(k) >> 8) << 3;
    const UNIT: i64 = 1 << 27;
    let volume = seed & 1 != 0;
    assert_eq!(i64::from(jitter), if seed & 2 != 0 { UNIT } else { 0 });
    let i = i64::from(seed) - 2048;
    let mut all = Vec::new();
    for z in if volume { -3..=3 } else { 0..=0 } {
        for y in -3..=3 {
            for x in -3..=3 {
                let cell = [i + x, -i + y, if volume { 3 * i + z } else { 0 }];
                let key = cell
                    .into_iter()
                    .zip([0x8da6b343, 0xd8163841, 0xcb1ab31f])
                    .fold(seed, |h, (a, b)| h.wrapping_add((a as u32).wrapping_mul(b)));
                let k = scramble(key);
                let dist = [x, y, z]
                    .into_iter()
                    .take(if volume { 3 } else { 2 })
                    .enumerate()
                    .map(|(axis, offset)| {
                        let center = if jitter == 0 {
                            UNIT / 2
                        } else {
                            random(k.wrapping_add(axis as u32))
                        };
                        (offset * UNIT + center - random(seed + axis as u32)).pow(2)
                    })
                    .sum::<i64>();
                all.push((dist, random(k.wrapping_add(3))));
            }
        }
    }
    all.sort_by_key(|p| p.0);
    let distance = |r: i64| {
        let s = r.isqrt();
        s + i64::from(r - s * s > s)
    };
    assert_eq!(i64::from(first), distance(all[0].0));
    assert_eq!(i64::from(gap), distance(all[1].0) - distance(all[0].0));
    assert_eq!(i64::from(id), all[0].1);
}

// Q32 address, 96-bit intermediate against the four analytical weights.
// Include translucent footprints, exact wrap boundaries and HDR gain.
#[test]
fn hardware_graph_filter() {
    use crate::gpu_fixed::pack;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let src = concat!(
        include_str!("wide.hlsl"),
        include_str!("graph_filter.hlsl"),
        r#"
RWTexture2D<uint4> result:register(u0);
StructuredBuffer<uint2> coordinates:register(t0);
[numthreads(64,1,1)]
void testImage(uint3 tid:SV_DispatchThreadID){
    ImageCode v=graphBilinearCode(uint3(0,5,7),coordinates[tid.x]);
    result[tid.xy]=v.lo;
    result[uint2(tid.x,1)]=v.hi;
}
"#
    );
    let code = d3d::compile(
        src.as_bytes(),
        s!("graph_filter.hlsl"),
        s!("testImage"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &code).unwrap();
    let cs = gpu.compute(&code).unwrap();
    let mut rng = 0xd12635abu32;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 17;
        rng ^= rng << 5;
        rng
    };
    let colors: Vec<_> = (0..35)
        .map(|i| {
            let a = match i % 4 {
                0 => ZERO,
                1 => ONE,
                2 => ONE / q(65535),
                _ => q(next()) / q(u32::MAX),
            };
            [q(next()) * a / q(u32::MAX), q(i) * a, q(203) * a / q(3), a]
        })
        .collect();
    let pixels = colors.iter().map(|&c| pack(c).unwrap()).collect::<Vec<_>>();
    let mut coords = Vec::new();
    for x in [0, 1, 1 << 31, u32::MAX] {
        for y in [0, 1, 1 << 31, u32::MAX] {
            coords.push([x, y]);
        }
    }
    while coords.len() < 4096 {
        coords.push([next(), next()]);
    }
    let input = gpu.structured("address", &coords).unwrap();
    let samples = gpu.structured("texels", &pixels).unwrap();
    let output = d3d::texture(
        &gpu,
        "filtered texels",
        d3d::image_desc(
            4096,
            2,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let view = Some(gpu.uav(&output).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(0, Some(&[Some(input)]));
        gpu.ctx.CSSetShaderResources(13, Some(&[Some(samples)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("filter", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let data = gpu.read_texture(&output).unwrap();
    assert_eq!(data.len(), 4096 * 32);
    for (i, [u, v]) in coords.into_iter().enumerate() {
        let axis = |c: u32, width: usize| {
            let p = q(c) * q(width) / q(1u64 << 32) - ONE / q(2);
            let a = p.floor();
            let index = a.int().rem_euclid(width as i128) as usize;
            [(index, ONE - (p - a)), ((index + 1) % width, p - a)]
        };
        let mut channels = [ZERO; 4];
        for (y, wy) in axis(v, 7) {
            for (x, wx) in axis(u, 5) {
                for (sum, color) in channels.iter_mut().zip(colors[y * 5 + x]) {
                    *sum += color * wx * wy;
                }
            }
        }
        for (channel, expected) in channels.into_iter().enumerate() {
            let read = |row: usize| {
                let j = (row * 4096 + i) * 16 + channel * 4;
                u32::from_le_bytes(data[j..j + 4].try_into().unwrap())
            };
            let actual = q(read(0)) + q(read(1)) * q(1u64 << 32);
            // One rounding for each of source, horizontal and vertical.
            assert!(
                (expected * q(1u64 << 56) - actual).abs() <= q(3) / q(2),
                "{i}/{channel}: {actual} {expected}"
            );
        }
    }
}

#[test]
fn hardware_quantization_boundaries() {
    use num_bigint::BigUint;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let source = concat!(
        include_str!("channel.hlsl"),
        r#"
RWTexture2D<uint4> target:register(u0);
[numthreads(8,8,1)]
void checkChannel(uint3 p:SV_DispatchThreadID){
    uint i=p.y*256u+p.x;
    uint w,h;target.GetDimensions(w,h);uint n=w*h;
    if(i>=n)return;
    uint v=srgbStart[i];
    uint before=v-uint(v!=0u);
    uint sampleCode=(i*2654435761u)&0x7fffffffu;
    uint4 d=quantizeDisplay(uint4(before,v,sampleCode,sampleCode),n-1);
    target[p.xy]=d;
}
"#
    );
    let code = d3d::compile(
        source.as_bytes(),
        s!("channel.hlsl"),
        s!("checkChannel"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &code).unwrap();
    let cs = gpu.compute(&code).unwrap();
    for bits in [8, 16] {
        let bounds = crate::resolve::srgb_starts(bits);
        let n = bounds.len();
        let table = gpu.structured("thresholds", &bounds).unwrap();
        let output = d3d::texture(
            &gpu,
            "transfer",
            d3d::image_desc(
                256,
                (n / 256) as u32,
                DXGI_FORMAT_R32G32B32A32_UINT,
                D3D11_BIND_UNORDERED_ACCESS,
            ),
        )
        .unwrap();
        let view = Some(gpu.uav(&output).unwrap());
        unsafe {
            gpu.ctx.CSSetShader(&cs, None);
            gpu.ctx.CSSetShaderResources(12, Some(&[Some(table)]));
            gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
            gpu.ctx.Dispatch(32, (n as u32).div_ceil(2048), 1);
            gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            gpu.ctx.CSSetShaderResources(12, Some(&[None]));
            gpu.check("quantization", gpu.device.GetDeviceRemovedReason())
                .unwrap();
        }
        let read = gpu.read_texture(&output).unwrap();
        let unit = 1u64 << 31;
        let max = n as u64 - 1;
        // Compare the fifth power of the sample with the twelfth
        // power of each adjoining encoded half step. No root extraction.
        let reached = |v: u64, k: u64| {
            if k == 0 {
                return true;
            }
            if k > max {
                return false;
            }
            let y = 2 * k - 1;
            let cmp = if v * 10_000_000 <= 31308 * unit {
                (v * 323 * 2 * max).cmp(&(unit * 25 * y))
            } else {
                (BigUint::from(v).pow(5) * BigUint::from(422 * max).pow(12))
                    .cmp(&(BigUint::from(unit).pow(5) * BigUint::from(200 * y + 22 * max).pow(12)))
            };
            cmp.is_gt() || cmp.is_eq() && k & 1 == 0
        };
        for (i, texel) in read.as_chunks::<16>().0.iter().enumerate() {
            let [before, at, rgb, alpha] = texel
                .as_chunks::<4>()
                .0
                .first_chunk::<4>()
                .unwrap()
                .map(u32::from_le_bytes);
            let k = i as u64;
            assert_eq!(before, i.saturating_sub(1) as u32);
            assert_eq!(at, i as u32);
            let v = u64::from(bounds[i]);
            assert!(reached(v, k));
            if i > 0 {
                assert!(!reached(v - 1, k))
            }
            let random = (k * 2654435761) & (unit - 1);
            assert!(reached(random, u64::from(rgb)) && !reached(random, u64::from(rgb) + 1));
            let product = random * max;
            let rounded = (product + unit / 2 - 1 + ((product / unit) & 1)) / unit;
            assert_eq!(u64::from(alpha), rounded);
        }
    }
}

#[test]
fn hardware_sky_projection_and_filter() {
    use crate::fixed::TAU;
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let shader = concat!(
        include_str!("screen_math.hlsl"),
        include_str!("optics.hlsl"),
        include_str!("angle.hlsl"),
        include_str!("radiance.hlsl"),
        r#"
StructuredBuffer<int4> seeds:register(t1);
RWTexture2D<uint4> result:register(u0);
[numthreads(64,1,1)]
void skyTest(uint3 tid:SV_DispatchThreadID){
    int4 seed=seeds[tid.x];
    uint2 uv=skyUV(seed.xyz);
    uint2 phase;
    uint bits=10u-min(2u,tid.x%8u);
    uint2 p=addressSky(uv,uint2(bits,bits-1u),0,true,phase);
    result[tid.xy]=uint4(uv,p);
    result[uint2(tid.x,1)]=uint4(phase,skyBlend(uint4(seed),uint4(seed.zyxw),uint(seed.w)).xy);
    result[uint2(tid.x,2)]=skyBlend(uint4(seed),uint4(seed.wzyx),uint(seed.w));
}
"#
    );
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("radiance.hlsl"),
        s!("skyTest"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let cs = gpu.compute(&blob).unwrap();
    let mut cases = vec![
        [1, 0, 0, 0],
        [-1, 0, 0, 1],
        [0, 1, 0, 3],
        [0, -1, 0, 123],
        [0, 0, 1, 577],
        [0, 0, -1, 201],
    ];
    for sign in [-1, 1] {
        for other in [-1, 1] {
            for span in [1, 1 << 20, (1 << 30) - 1, 1 << 30] {
                cases.push([-span, other, sign, 1]);
                cases.push([sign, other * span, sign, 2]);
                cases.push([sign, other, span, 3]);
            }
        }
    }
    let mut seed = 0xacab712du32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as i32
    };
    while cases.len() < 4096 {
        let mut p = [next() >> 1, next() >> 1, next() >> 1, next() & i32::MAX];
        if cases.len() % 3 == 0 {
            p[2] = 1;
        }
        cases.push(p);
    }
    let inputs = gpu.structured("sky directions", &cases).unwrap();
    let image = d3d::texture(
        &gpu,
        "sky results",
        d3d::image_desc(
            4096,
            3,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let uav = Some(gpu.uav(&image).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(1, Some(&[Some(inputs)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("sky filter", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let bytes = gpu.read_texture(&image).unwrap();
    let unit = 1u64 << 31;
    for (i, case) in cases.iter().enumerate() {
        let lane = |row: usize, k: usize| {
            let pos = 16 * (i + 4096 * row) + k * 4;
            u64::from(u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()))
        };
        let [x, y, z, _] = case.map(q);
        let radius = (x * x + z * z).sqrt();
        let az = if x == ZERO && z == ZERO {
            ZERO
        } else {
            z.atan2(x)
        };
        let expected = [
            (ONE / q(2) + az / TAU) * q(unit),
            (ONE / q(2) - q(2) * y.atan2(radius) / TAU) * q(unit),
        ];
        for (axis, v) in expected.into_iter().enumerate() {
            assert!(
                (v - q(lane(0, axis))).abs() <= q(16),
                "{case:?} axis {axis}: {v} vs {}",
                lane(0, axis)
            );
            let width = 1u64 << (10 - (i % 8).min(2) - axis);
            let c = lane(0, axis) * width;
            let want = if axis == 0 {
                c + unit / 2
            } else {
                c.clamp(unit / 2, width * unit - unit / 2) - unit / 2
            };
            assert_eq!(lane(0, axis + 2) * unit + lane(1, axis), want);
        }
        let values = case.map(|v| u64::from(v as u32));
        for j in 0..4 {
            let (a, b, f) = (values[j], values[3 - j], values[3]);
            let delta = (a.abs_diff(b) * f + unit / 2) / unit;
            assert_eq!(lane(2, j), if a > b { a - delta } else { a + delta });
        }
    }
}

#[test]
fn hardware_uv_weights() {
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let shader = concat!(
        include_str!("wide.hlsl"),
        include_str!("screen_math.hlsl"),
        include_str!("sample_uv.hlsl"),
        r#"
StructuredBuffer<Wide2> pairs:register(t0);
RWTexture2D<uint4> result:register(u0);
int2 coord(uint i){
    Wide2 v=pairs[i];
    return int2(phase30(v.x),phase30(v.y));
}
[numthreads(64,1,1)]
void checkUV(uint3 tid:SV_DispatchThreadID){
    uint i=tid.x;
    uint size=64u+i%3953u;
    uint2 samplePoint=sampleUV(uint2(i%size,(3*i)%size),i%4,(i%5)==0,size);
    uint3 v=footprintWeights(coord(i*3),coord(i*3+1),coord(i*3+2),int2(samplePoint));
    result[tid.xy]=uint4(v,samplePoint.x);
}
"#
    );
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("sample_uv.hlsl"),
        s!("checkUV"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let cs = gpu.compute(&blob).unwrap();
    let mut seed = 0xc3e9671du32;
    let mut rand = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        i64::from(seed >> 2)
    };
    let unit = 1i64 << 30;
    let mut inputs = Vec::new();
    let mut expected = Vec::new();
    for i in 0..4096i64 {
        let size = 64 + i % 3953;
        let at = |p: i64, k: i64| {
            ((4 * (p % size) + if i % 5 == 0 { 2 } else { 2 * k + 1 }) * unit + 2 * size)
                / (4 * size)
        };
        let x = at(i, i % 2);
        let y = at(3 * i, (i >> 1) % 2);
        let mut tri = match i % 8 {
            0 | 1 => [[0, 0], [unit, 0], [0, unit]],
            2 | 3 => [[x - 1, y - 1], [x + 1, y - 1], [x, y + 1]],
            4 | 5 => [[x, y], [x + 1, y], [x, y + 1]],
            _ => std::array::from_fn(|_| [rand(), rand()]),
        };
        if i % 2 == 1 {
            tri.swap(0, 1)
        }
        for pair in tri {
            inputs.push(crate::gpu_fixed::pack(pair.map(|v| q(v) / q(unit))).unwrap());
        }
        let d = tri.map(|[u, v]| [i128::from(u - x), i128::from(v - y)]);
        let mut values = [0, 1, 2].map(|j| {
            let a = d[(j + 1) % 3];
            let b = d[(j + 2) % 3];
            a[0] * b[1] - a[1] * b[0]
        });
        let sign = values.iter().sum::<i128>().signum();
        values = values.map(|v| (v * sign).max(0));
        let sum = values.iter().sum::<i128>();
        let ratio = |v: i128| (((v << 31) + sum / 2) / sum) as u32;
        let a = ratio(values[0]);
        let ab = ratio(values[0] + values[1]);
        expected.push([a, ab - a, (1 << 31) - ab, x as u32]);
    }
    let buffer = gpu.structured("UV rational cases", &inputs).unwrap();
    let image = d3d::texture(
        &gpu,
        "UV weights",
        d3d::image_desc(
            4096,
            1,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let uav = Some(gpu.uav(&image).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(0, Some(&[Some(buffer)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&uav), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("UV interpolation", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let bytes = gpu.read_texture(&image).unwrap();
    for (i, expected) in expected.into_iter().enumerate() {
        let actual = std::array::from_fn(|j| {
            let k = i * 16 + j * 4;
            u32::from_le_bytes(bytes[k..k + 4].try_into().unwrap())
        });
        assert_eq!(actual, expected, "case {i}");
    }
}

struct LinkedKernel {
    shader: ID3D11ComputeShader,
    arithmetic: [Option<ID3D11ClassInstance>; 1],
}
impl LinkedKernel {
    fn with_math(gpu: &Gpu, code: &ID3DBlob, class: PCSTR) -> Result<Self> {
        let ops = d3d::integer_instructions(gpu, code)?;
        if !ops.contains("fcall") {
            return Err(Error::new(
                "missing_math_linkage",
                "expected calls to IFixedMath",
            ));
        }
        let mut shader = None;
        unsafe {
            let linkage = gpu.check("CreateClassLinkage", gpu.device.CreateClassLinkage())?;
            gpu.check(
                "CreateComputeShader(IFixedMath)",
                gpu.device
                    .CreateComputeShader(d3d::bytes(code), &linkage, Some(&mut shader)),
            )?;
            let instance = gpu.check(
                "CreateClassInstance(IFixedMath)",
                linkage.CreateClassInstance(class, 0, 0, 0, 0),
            )?;
            Ok(Self {
                shader: shader.expect("linked compute shader"),
                arithmetic: [Some(instance)],
            })
        }
    }
    fn bind(&self, gpu: &Gpu) {
        unsafe { gpu.ctx.CSSetShader(&self.shader, Some(&self.arithmetic)) }
    }
}

#[test]
fn hardware_linked_graph_arithmetic() {
    check_graph_arithmetic(Some(s!("FixedMath")), false, Adapter::Hardware);
    check_graph_arithmetic(Some(s!("ScalarMath")), false, Adapter::Hardware);
}

#[test]
fn hardware_graph_arithmetic() {
    check_graph_arithmetic(None, false, Adapter::Hardware);
}
#[test]
fn hardware_dxil_graph_arithmetic() {
    check_graph_arithmetic(None, true, Adapter::Hardware);
}
fn check_graph_arithmetic(linked: Option<windows::core::PCSTR>, native: bool, adapter: Adapter) {
    let (gpu, engine) = if native {
        let (gpu, engine) = crate::compute::Engine::new(adapter).unwrap();
        (gpu, Some(engine))
    } else {
        (Gpu::new(adapter).unwrap(), None)
    };
    assert!(gpu.info.actual == adapter);
    eprintln!("graph arithmetic device {}", gpu.info.name);
    let shader = concat!(
        include_str!("wide.hlsl"),
        include_str!("screen_math.hlsl"),
        include_str!("textile.hlsl"),
        include_str!("noise.hlsl"),
        include_str!("graph_noise.hlsl"),
        include_str!("graph_filter.hlsl"),
        include_str!("graph_math.hlsl"),
        include_str!("graph_nodes.hlsl"),
        r#"
StructuredBuffer<uint4> pairs:register(t0);
RWTexture2D<uint4> outputData:register(u0);
#ifdef MATERIAL_ROOT
[RootSignature(MATERIAL_ROOT)]
#endif
[numthreads(64,1,1)]
void graphTest(uint3 p:SV_DispatchThreadID){
    uint4 value=pairs[p.x];uint2 a=value.xy,b=value.zw;
    graphInvalid=false;
    uint2 sum=gadd(a,b),product=gmul(a,b),ratio=gdiv(a,b);
    uint status=uint(graphInvalid);
    graphInvalid=false;
    uint2 len=glength(g2(a,b));
    outputData[p.xy]=uint4(sum,product);
    outputData[uint2(p.x,1)]=uint4(ratio,len);
    outputData[uint2(p.x,2)]=uint4(status,uint(graphInvalid),gwave(a,gi(3)));
    graphInvalid=false;
    G3 lanes=gmul(g3(a,b,a),g3(b,gneg(a),GHALF));
    outputData[uint2(p.x,3)]=uint4(lanes.x,lanes.y);
    outputData[uint2(p.x,4)]=uint4(lanes.z,uint(graphInvalid),0);
}
"#
    );
    let unit = 1i64 << 32;
    let mut seed = 0x130178ba4ce12d3fu64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed as i64) >> 19
    };
    let mut inputs = vec![
        [1, 1],
        [0, 1],
        [1, 0],
        [0, 0],
        [unit, 1],
        [unit, -1],
        [1, unit * 2],
        [-1, unit * 2],
        [i64::MAX, unit],
        [-i64::MAX, unit * 2],
        [i64::MAX, i64::MAX],
    ];
    for k in 1..32 {
        for sign in [-1, 1] {
            inputs.push([sign * (1 << k), unit / 2]);
        }
    }
    while inputs.len() < 4096 {
        inputs.push([random(), random()]);
    }
    let image = d3d::texture(
        &gpu,
        "graph results",
        d3d::image_desc(
            4096,
            5,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let view = Some(gpu.uav(&image).unwrap());
    if let Some(engine) = engine {
        let source = format!("{}{shader}", include_str!("material_root.hlsl"));
        let code = crate::compute::compile(source.as_bytes(), "graphTest").unwrap();
        let program = engine.program(&code).unwrap();
        let buffer = engine.upload("graph operands", &inputs).unwrap();
        let mut bindings = crate::compute::Bindings::new(std::slice::from_ref(&view));
        bindings.buffers[0] = Some(&buffer);
        engine
            .run(&gpu, &program, &bindings, &[0u32; 4], [64, 1, 1])
            .unwrap();
    } else {
        let shader = if linked.is_some() {
            format!("#define LINKED_FIXED 1\n{shader}")
        } else {
            shader.to_string()
        };
        let code = d3d::compile(
            shader.as_bytes(),
            s!("graph_math.hlsl"),
            s!("graphTest"),
            s!("cs_5_0"),
        )
        .unwrap();
        d3d::integer_instructions(&gpu, &code).unwrap();
        if let Some(class) = linked {
            LinkedKernel::with_math(&gpu, &code, class)
                .unwrap()
                .bind(&gpu);
        } else {
            let cs = gpu.compute(&code).unwrap();
            unsafe { gpu.ctx.CSSetShader(&cs, None) };
        }
        let buffer = gpu.structured("graph operands", &inputs).unwrap();
        unsafe {
            gpu.ctx.CSSetShaderResources(0, Some(&[Some(buffer)]));
            gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
            gpu.ctx.Dispatch(64, 1, 1);
            gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
            gpu.check("graph fixed operators", gpu.device.GetDeviceRemovedReason())
                .unwrap();
        }
    }
    let bytes = gpu.read_texture(&image).unwrap();
    let scale = i128::from(unit);
    let rounded = |a: i128, b: i128| a.signum() * b.signum() * ((a.abs() + b.abs() / 2) / b.abs());
    for (i, [a, b]) in inputs.into_iter().enumerate() {
        let raw = |row: usize, lane: usize| {
            let p = (row * 4096 + i) * 16 + lane * 8;
            i128::from(i64::from_le_bytes(bytes[p..p + 8].try_into().unwrap()))
        };
        let a = i128::from(a);
        let b = i128::from(b);
        let norm = (a * a + b * b).isqrt();
        let expected = [
            a + b,
            rounded(a * b, scale),
            if b == 0 { 0 } else { rounded(a * scale, b) },
        ];
        let bad = b == 0 || expected.iter().any(|v| v.abs() > i128::from(i64::MAX));
        assert_eq!(raw(2, 0) & 1, i128::from(bad), "arithmetic {i}, {a}, {b}");
        if !bad {
            assert_eq!(
                [raw(0, 0), raw(0, 1), raw(1, 0)],
                expected,
                "arithmetic {i}, {a}, {b}"
            );
        }
        let lane_overflow = expected[1].abs() > i128::from(i64::MAX);
        assert_eq!(raw(4, 1), i128::from(lane_overflow), "vector overflow {i}");
        if !lane_overflow {
            assert_eq!(
                [raw(3, 0), raw(3, 1), raw(4, 0)],
                [expected[1], -expected[1], rounded(a, 2)],
                "vector product {i}, {a}, {b}"
            );
        }
        let overflow = norm > i128::from(i64::MAX);
        assert_eq!(raw(2, 0) >> 32, i128::from(overflow), "norm {i}");
        if !overflow {
            assert!((raw(1, 1) - norm).abs() <= 1, "norm {i}");
        }
        let x = q(a as i64) / q(unit);
        let wave = (ONE + (x * crate::fixed::TAU / q(3)).cos()) * q(unit / 2);
        assert!((q(raw(2, 1) as i64) - wave).abs() <= q(192), "wave {i}");
    }
}

#[test]
fn hardware_ray_edges_and_slabs() {
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let shader = concat!(
        include_str!("wide.hlsl"),
        include_str!("textile.hlsl"),
        include_str!("noise.hlsl"),
        include_str!("screen_math.hlsl"),
        include_str!("graph_math.hlsl"),
        include_str!("sample_uv.hlsl"),
        include_str!("bake_streams.hlsl"),
        include_str!("ray.hlsl"),
        r#"
StructuredBuffer<uint4> edges:register(t13);
G3 edgePoint(uint i){uint4 e=edges[i];return g2(e.xy,e.zw);}
[numthreads(64,1,1)]
void rayTest(uint3 id:SV_DispatchThreadID){
    uint i=id.x;
    G3 a=edgePoint(i*3),b=edgePoint(i*3+1),c=edgePoint(i*3+2);
    uint2 u,v,du,dv;
    bool valid=rayInside(a,b,c,false,false,u,v);
    bool front=rayInside(a,b,c,true,true,du,dv);
    bool back=rayInside(a,b,c,true,false,du,dv);
    bool mirror=rayInside(c,b,a,false,false,du,dv);
    uint2 enter=GZERO,leave=gi(10);
    bool parallel=slab(gneg(GONE),GONE,GZERO,enter,leave);
    bool outside=slab(GONE,gi(3),GZERO,enter,leave);
    bool reverse=slab(gi(-5),gi(-2),gneg(GONE),enter,leave);
    baseOut[id.xy]=uint4(u,v);
    baseOut[uint2(i,1)]=uint4(valid,front,back,mirror);
    baseOut[uint2(i,2)]=uint4(parallel,outside,reverse,graphInvalid);
    baseOut[uint2(i,3)]=uint4(enter,leave);
}
"#
    );
    let code = d3d::compile(
        shader.as_bytes(),
        s!("ray.hlsl"),
        s!("rayTest"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &code).unwrap();
    let cs = gpu.compute(&code).unwrap();
    let mut seed = 0x2dcc82f8e4507ab1u64;
    let mut next = || {
        seed ^= seed << 17;
        seed ^= seed >> 13;
        seed ^= seed << 5;
        (seed as i64) >> 5
    };
    let mut data = Vec::new();
    for i in 0..4096 {
        let s = 1i64 << (i % 58);
        let mut tri = match i % 7 {
            0 => [[0, 0], [s, 0], [0, s]],
            1 => [[s, s], [-s, -s], [-s, s]],
            2 => [[s, s], [-s, -s], [s, -s]],
            3 => [[0, 0], [s, s], [2 * s, 2 * s]],
            4 => [[s, 0], [s, 1], [2 * s, 0]],
            _ => std::array::from_fn(|_| [next(), next()]),
        };
        tri.rotate_left(i % 3);
        data.extend(tri);
    }
    let inputs = gpu.structured("edge coordinates", &data).unwrap();
    let output = d3d::texture(
        &gpu,
        "ray measurements",
        d3d::image_desc(
            4096,
            4,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let view = Some(gpu.uav(&output).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&cs, None);
        gpu.ctx.CSSetShaderResources(13, Some(&[Some(inputs)]));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&view), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("ray edges", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let bytes = gpu.read_texture(&output).unwrap();
    for (i, tri) in data.as_chunks::<3>().0.iter().enumerate() {
        let row = |y: usize| -> [u32; 4] {
            std::array::from_fn(|x| {
                let pos = 16 * (y * 4096 + i) + 4 * x;
                u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap())
            })
        };
        let cross = |a: [i64; 2], b: [i64; 2]| {
            i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0])
        };
        let [a, b, c] = *tri;
        let d = [cross(b, c), cross(c, a), cross(a, b)];
        let valid = d.iter().all(|&v| v >= 0) || d.iter().all(|&v| v <= 0);
        let sum = d.iter().sum::<i128>();
        let inside = u32::from(valid && sum != 0);
        assert_eq!(
            row(1),
            [
                inside,
                inside * u32::from(sum > 0),
                inside * u32::from(sum < 0),
                inside
            ],
            "edge {i}"
        );
        assert_eq!(row(2), [1, 0, 1, 0]);
        assert_eq!(row(3), [0, 2, 0, 5]);
        if inside == 1 {
            let ratio = |v: i128| {
                let n = num_bigint::BigInt::from(v.abs()) << 32usize;
                let d = num_bigint::BigInt::from(sum.abs());
                i64::try_from((n + (&d >> 1usize)) / d).unwrap()
            };
            let u = ratio(d[0] + d[1]) - ratio(d[0]);
            let v = (1i64 << 32) - ratio(d[0] + d[1]);
            assert_eq!(
                row(0),
                [u as u32, (u >> 32) as u32, v as u32, (v >> 32) as u32],
                "weights {i}"
            );
        }
    }
}

#[test]
fn hardware_material_numeric_contract() {
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    let shader = concat!(
        include_str!("wide.hlsl"),
        include_str!("textile.hlsl"),
        include_str!("noise.hlsl"),
        include_str!("screen_math.hlsl"),
        include_str!("graph_math.hlsl"),
        include_str!("optics.hlsl"),
        include_str!("gpu_storage.hlsl"),
        r#"
StructuredBuffer<int4> cases:register(t0);
StructuredBuffer<Wide> positions:register(t1);
RWTexture2D<uint4> values:register(u0);
[numthreads(64,1,1)]
void numeric(uint3 tid:SV_DispatchThreadID){
    int4 v=cases[tid.x];
    int3 n=normalFX(v.xyz);
    int u=abs(v.w);
    uint2 x=gread(positions[tid.x]);
    values[tid.xy]=uint4(n,graphInvalid);
    values[uint2(tid.x,1)]=uint4(decayFX(uint(u)),powerFX(u,fxK(3100)),mipLevel(gabs(x),16),powIntegerFX(u,28));
    values[uint2(tid.x,2)]=uint4(x,rootFX(u),innerFX(n,n));
}
"#
    );
    let blob = d3d::compile(
        shader.as_bytes(),
        s!("gpu_storage.hlsl"),
        s!("numeric"),
        s!("cs_5_0"),
    )
    .unwrap();
    d3d::integer_instructions(&gpu, &blob).unwrap();
    let shader = gpu.compute(&blob).unwrap();
    const U: i32 = 1 << 27;
    let mut cases = vec![
        [0, 0, 0, 0],
        [1, 0, 0, 1],
        [0, -1, 0, U],
        [-U, U, U, U / 2],
        [U, 0, -U, 3 * U / 4],
    ];
    let mut seed = 0xab459c7bu32;
    while cases.len() < 4096 {
        cases.push(std::array::from_fn(|k| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            if k == 3 {
                (seed >> 5) as i32
            } else {
                (seed as i32) >> 3
            }
        }));
    }
    let positions: Vec<_> = (0..4096)
        .map(|i| match i {
            0 => ZERO,
            1 => ONE,
            2 => -ONE,
            3 => q(1u64 << 31),
            4 => -q(1u64 << 31),
            5 => q(1u64 << 31) - ONE / q(1u64 << 32),
            _ => q(2 * i - 4096) / q(7),
        })
        .collect();
    let packed: Vec<_> = positions
        .iter()
        .map(|&x| crate::gpu_fixed::scalar(x).unwrap())
        .collect();
    let inputs = [
        Some(gpu.structured("direction cases", &cases).unwrap()),
        Some(gpu.structured("position cases", &packed).unwrap()),
    ];
    let output = d3d::texture(
        &gpu,
        "fixed shading measurements",
        d3d::image_desc(
            4096,
            3,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        ),
    )
    .unwrap();
    let out = Some(gpu.uav(&output).unwrap());
    unsafe {
        gpu.ctx.CSSetShader(&shader, None);
        gpu.ctx.CSSetShaderResources(0, Some(&inputs));
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&out), None);
        gpu.ctx.Dispatch(64, 1, 1);
        gpu.ctx.CSSetUnorderedAccessViews(0, 1, Some(&None), None);
        gpu.check("material arithmetic", gpu.device.GetDeviceRemovedReason())
            .unwrap();
    }
    let bytes = gpu.read_texture(&output).unwrap();
    for (i, input) in cases.into_iter().enumerate() {
        let row = |y: usize| -> [u32; 4] {
            std::array::from_fn(|x| {
                let p = (4096 * y + i) * 16 + 4 * x;
                u32::from_le_bytes(bytes[p..p + 4].try_into().unwrap())
            })
        };
        let n = row(0);
        let v = row(1);
        let words = row(2);
        let [x, y, z, t] = input.map(q);
        let norm = (x * x + y * y + z * z).sqrt();
        for (a, code) in [x, y, z].into_iter().zip(n) {
            let expected = if norm == ZERO { ZERO } else { q(U) * a / norm };
            assert!((q(code as i32) - expected).abs() <= q(4), "direction {i}");
        }
        let value = positions[i];
        let invalid = value.abs() >= q(1u64 << 31);
        assert_eq!(n[3], u32::from(invalid), "range {i}");
        if !invalid {
            let raw = ((u64::from(words[1]) << 32) | u64::from(words[0])) as i64;
            assert_eq!(q(raw), (value * q(1u64 << 32)).round(), "position {i}");
        }
        let u = t / q(U);
        let expected = [q(2).powi(4).recip(), ONE];
        if i == 2 {
            assert_eq!(q(v[0]) / q(U), expected[0]);
            assert_eq!(q(v[1]) / q(U), expected[1]);
        }
        let decay = (-u
            * q(4)
            * "0.693147180559945309417232121458176568"
                .parse::<crate::fixed::Q>()
                .unwrap())
        .exp();
        assert!((q(v[0]) - q(U) * decay).abs() <= q(4), "decay {i}");
        assert!(
            (q(v[1]) - q(U) * u.pow_ratio(31, 10)).abs() <= q(24),
            "power {i}"
        );
        assert!((q(v[3]) - q(U) * u.powi(28)).abs() <= q(5), "gloss {i}");
        if !invalid {
            let lod = value.abs().max(ONE).log2().min(q(15)) * q(65536);
            assert!((q(v[2]) - lod).abs() <= ONE, "mip {i}");
        }
        assert!((q(words[2]) - u.sqrt() * q(U)).abs() <= ONE, "root {i}");
        assert!(
            words[3].abs_diff(if norm == ZERO { 0 } else { U as u32 }) <= 12,
            "dot {i}"
        );
    }
}
