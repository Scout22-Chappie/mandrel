//! Fit in the coordinates the hardware interpolates: bytes or signed
//! binary16 magnitudes. No conversion through linear machine floats.
use super::*;

struct Line<const N: usize> {
    endpoints: [[i32; N]; 2],
    selectors: [u8; 16],
    error: u64,
}

impl<const N: usize> Line<N> {
    fn indices(&self, width: u32) -> u128 {
        let mut bits = 0;
        for (i, &s) in self.selectors.iter().enumerate().rev() {
            bits = (bits << (width - u32::from(i == 0))) | u128::from(s);
        }
        bits
    }

    fn components(&self, width: u32) -> u128 {
        let mut bits = 0;
        for c in (0..N).rev() {
            for e in self.endpoints.iter().rev() {
                bits = (bits << width) | (e[c] >> (8 - width)) as u128;
            }
        }
        bits
    }
}

fn distance<const N: usize>(a: &[i32; N], b: &[i32; N]) -> u64 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| u64::from(x.abs_diff(y)).pow(2))
        .sum()
}

fn extremes<const N: usize>(px: &[[i32; N]; 16]) -> [[i32; N]; 2] {
    let mut pair = [px[0]; 2];
    let mut longest = 0;
    for (i, p) in px.iter().enumerate() {
        for q in &px[..i] {
            let d = distance(p, q);
            if d > longest {
                pair = [*q, *p];
                longest = d;
            }
        }
    }
    pair
}

// Solve the two-variable normal equations per channel, keeping selectors
// fixed. A singular matrix means every texel picked the same palette entry.
fn solve<const N: usize>(
    px: &[[i32; N]; 16],
    selectors: &[u8; 16],
    weights: &[i32],
) -> Option<[[i32; N]; 2]> {
    let (mut aa, mut ab, mut bb) = (0, 0, 0);
    let mut ap = [0; N];
    let mut bp = [0; N];
    for (p, &s) in px.iter().zip(selectors) {
        let b = i64::from(weights[s as usize]);
        let a = 64 - b;
        aa += a * a;
        ab += a * b;
        bb += b * b;
        for c in 0..N {
            ap[c] += a * i64::from(p[c]);
            bp[c] += b * i64::from(p[c]);
        }
    }
    let det = aa * bb - ab * ab;
    if det == 0 {
        return None;
    }
    let round = |v: i64| ((v * 64 + v.signum() * (det / 2)) / det) as i32;
    Some([
        std::array::from_fn(|c| round(bb * ap[c] - ab * bp[c])),
        std::array::from_fn(|c| round(aa * bp[c] - ab * ap[c])),
    ])
}

// Alternate exact nearest-selector search and least squares. Score the
// actual quantized palette, including both stages of BC6H unquantization.
fn fit<const N: usize>(
    px: &[[i32; N]; 16],
    mut endpoints: [[i32; N]; 2],
    weights: &[i32],
    quantize: impl Fn([[i32; N]; 2]) -> [[i32; N]; 2],
    unquantize: impl Fn(i32) -> i32,
    finish: impl Fn(i32) -> i32,
) -> Line<N> {
    let mut best = Line {
        endpoints,
        selectors: [0; 16],
        error: u64::MAX,
    };
    let mut palette = [[0; N]; 16];
    let active = &mut palette[..weights.len()];
    for iteration in 0..4 {
        if iteration != 0 && endpoints == best.endpoints {
            break;
        }
        let [a, b] = endpoints.map(|p| p.map(&unquantize));
        for (entry, &w) in active.iter_mut().zip(weights) {
            *entry = std::array::from_fn(|c| finish(interpolate(a[c], b[c], w)));
        }
        let mut error = 0;
        let mut selectors = [0; 16];
        for (p, s) in px.iter().zip(&mut selectors) {
            let mut least = u64::MAX;
            for (i, entry) in active.iter().enumerate() {
                let d = distance(p, entry);
                if d < least {
                    least = d;
                    *s = i as u8;
                    if d == 0 {
                        break;
                    }
                }
            }
            error += least;
        }
        if error >= best.error {
            break;
        }
        best = Line {
            endpoints,
            selectors,
            error,
        };
        if error == 0 || iteration == 3 {
            break;
        }
        let Some(pair) = solve(px, &selectors, weights) else {
            break;
        };
        endpoints = quantize(pair);
    }
    // Anchor texel 0 omits its selector MSB. The factor tables are symmetric.
    if best.selectors[0] as usize >= weights.len() / 2 {
        best.endpoints.swap(0, 1);
        for s in &mut best.selectors {
            *s = weights.len() as u8 - 1 - *s;
        }
    }
    best
}

fn half_code(x: i32, width: u32, signed: bool) -> i32 {
    let v = x.clamp(if signed { -0x7bff } else { 0 }, 0x7bff);
    let m = v.unsigned_abs();
    if width == 16 {
        return v.signum() * (m << if signed { 5 } else { 6 }).div_ceil(31) as i32;
    }
    let magnitude_bits = width - u32::from(signed);
    let max = (1 << magnitude_bits) - 1;
    let q = ((m << magnitude_bits) / 0x7c00) as i32;
    let decode = |q| finish(unquantize(q, width, signed), signed);
    let a = decode(q);
    let other = (q + (v.abs() - a).signum()).clamp(0, max);
    // The endpoint bins for zero and the maximum are not uniform.
    let best = if a.abs_diff(v.abs()) <= decode(other).abs_diff(v.abs()) {
        q
    } else {
        other
    };
    v.signum() * best
}

fn deltas([a, b]: [[i32; 3]; 2], width: u32) -> [i32; 3] {
    std::array::from_fn(|c| sign_extend(b[c] - a[c], width))
}

pub(super) fn bc6(px: &[[u32; 4]; 16], signed: bool) -> Result<[u8; 16]> {
    let mut rgb = [[0; 3]; 16];
    for (i, (p, dst)) in px.iter().zip(&mut rgb).enumerate() {
        if p[3] != 0x3c00 {
            return Err(unsupported(format!(
                "BC6H requires opaque alpha at texel {i}"
            )));
        }
        for (c, out) in dst.iter_mut().enumerate() {
            let bits = p[c];
            if bits > 0xffff || bits & 0x7c00 == 0x7c00 || (!signed && bits > 0x8000) {
                return Err(unsupported(format!(
                    "invalid BC6H {} half {bits:#x} at texel {i}, channel {c}",
                    if signed { "signed" } else { "unsigned" }
                )));
            }
            let m = (bits & 0x7fff) as i32;
            *out = if bits & 0x8000 == 0 { m } else { -m };
        }
    }
    let seed = extremes(&rgb);
    // Try the most precise one-subset representation first. A transformed
    // pair must still fit after refinement and anchor reversal. Mode 11
    // stores independent 10-bit endpoints and covers the entire domain.
    for (mode, width) in [(15u128, 16), (11, 12), (7, 11), (3, 10)] {
        let d = 20 - width;
        let quantize = |pair: [[i32; 3]; 2]| pair.map(|e| e.map(|x| half_code(x, width, signed)));
        let start = quantize(seed);
        if width > 10 && deltas(start, width).iter().any(|x| x.abs() > 1 << (d - 1)) {
            continue;
        }
        let line = fit(
            &rgb,
            start,
            &W4,
            quantize,
            |x| unquantize(x, width, signed),
            |x| finish(x, signed),
        );
        let [a, mut b] = line.endpoints;
        if width > 10 {
            b = deltas(line.endpoints, width);
            if b.iter().any(|&v| sign_extend(v, d) != v) {
                continue;
            }
        }
        let mut word = mode | line.indices(4) << 65;
        for c in 0..3 {
            word |= (a[c] as u128 & 1023) << (5 + 10 * c);
            let high = ((a[c] as u32 >> 10).reverse_bits() >> 22) & (1023 << d);
            let second = (b[c] as u32 & ((1 << d) - 1)) | (high & 1023);
            word |= u128::from(second) << (35 + 10 * c);
        }
        return Ok(word.to_le_bytes());
    }
    unreachable!()
}

fn byte_code(x: i32, width: u32) -> i32 {
    expand((x.clamp(0, 255) * ((1 << width) - 1) + 127) / 255, width)
}

fn dual<const N: usize>(
    px: &[[i32; N]; 16],
    seed: [[i32; N]; 2],
    width: u32,
    weights: &[i32],
) -> Line<N> {
    let quantize = |pair: [[i32; N]; 2]| pair.map(|e| e.map(|x| byte_code(x, width)));
    fit(px, quantize(seed), weights, quantize, |x| x, |x| x)
}

pub(super) fn bc7(px: &[[u32; 4]; 16]) -> Result<[u8; 16]> {
    if let Some(i) = px.iter().position(|p| p.iter().any(|&x| x > 255)) {
        return Err(unsupported(format!("BC7 requires UNORM8 at texel {i}")));
    }
    let rgba = px.map(|p| p.map(|x| x as i32));
    // Mode 6: each endpoint shares one low bit across RGBA. Keep an opaque
    // or fully transparent plane exact, otherwise minimize parity changes.
    let fixed_alpha = matches!(px[0][3], 0 | 255) && px.iter().all(|p| p[3] == px[0][3]);
    let quantize = |pair: [[i32; 4]; 2]| {
        std::array::from_fn(|i| {
            let p = pair[i].map(|x| x.clamp(0, 255));
            let parity = if fixed_alpha {
                px[0][3] as i32 & 1
            } else {
                i32::from(p.iter().filter(|&&x| x & 1 != 0).count() >= 2)
            };
            p.map(|x| {
                if x & 1 == parity {
                    x
                } else if x == 0 || (i == 1 && x != 255) {
                    x + 1
                } else {
                    x - 1
                }
            })
        })
    };
    let line = fit(
        &rgba,
        quantize(extremes(&rgba)),
        &W4,
        quantize,
        |x| x,
        |x| x,
    );
    let [a, b] = line.endpoints;
    let mut word = 64 | line.components(7) << 7 | line.indices(4) << 65;
    word |= ((a[0] & 1) as u128) << 63 | ((b[0] & 1) as u128) << 64;
    let mut error = line.error;
    if error != 0 {
        // Separate the channel least well explained by the shared indices.
        // Modes 4 and 5 have independent color and scalar selector streams.
        let mut residual = [0; 4];
        for (p, &s) in rgba.iter().zip(&line.selectors) {
            for c in 0..4 {
                residual[c] += (p[c] - interpolate(a[c], b[c], W4[s as usize])).pow(2);
            }
        }
        let channel = (0..4).max_by_key(|&c| residual[c]).unwrap();
        let rotation = (channel + 1) as u128 % 4;
        let rgb = rgba.map(|mut p| {
            p.swap(channel, 3);
            [p[0], p[1], p[2]]
        });
        let scalar = rgba.map(|p| [p[channel]]);
        let rgb_seed = extremes(&rgb);
        let scalar_seed = [*scalar.iter().min().unwrap(), *scalar.iter().max().unwrap()];
        for (color_bits, alpha_bits) in [(7, 8), (5, 6)] {
            let mode5 = color_bits == 7;
            let factors: &[i32] = if mode5 { &W2 } else { &W3 };
            let colors = dual(&rgb, rgb_seed, color_bits, factors);
            if colors.error >= error {
                continue;
            }
            let alpha = dual(&scalar, scalar_seed, alpha_bits, &W2);
            if colors.error + alpha.error < error {
                error = colors.error + alpha.error;
                word = if mode5 {
                    32 | rotation << 6
                        | colors.components(7) << 8
                        | alpha.components(8) << 50
                        | colors.indices(2) << 66
                        | alpha.indices(2) << 97
                } else {
                    16 | rotation << 5
                        | 1 << 7
                        | colors.components(5) << 8
                        | alpha.components(6) << 38
                        | alpha.indices(2) << 50
                        | colors.indices(3) << 81
                };
                if error == 0 {
                    break;
                }
            }
        }
    }
    Ok(word.to_le_bytes())
}
