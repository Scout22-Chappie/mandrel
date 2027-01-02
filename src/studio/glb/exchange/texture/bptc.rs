//! Integer BPTC blocks. Layouts: Direct3D BC6H/BC7 and the appendix of
//! Khronos ARB_texture_compression_bptc (tables M, MF, F, P2/P3, A2/A3).
use super::*;
mod fit;
#[cfg(test)]
mod tests;

pub(super) fn encode(px: &[[u32; 4]; 16], bc: u32) -> Result<[u8; 16]> {
    match bc {
        6 | 8 => fit::bc6(px, bc == 8),
        7 => fit::bc7(px),
        _ => Err(unsupported(format!("BPTC format {bc}"))),
    }
}

pub(super) fn decode(data: &[u8], bc: u32) -> Result<[[u32; 4]; 16]> {
    let block =
        u128::from_le_bytes(data.try_into().map_err(|_| {
            unsupported(format!("BPTC block: expected 16 bytes, got {}", data.len()))
        })?);
    match bc {
        6 | 8 => bc6(block, bc == 8),
        7 => bc7(block),
        _ => Err(unsupported(format!("BPTC format {bc}"))),
    }
}

// Two bits per texel, top left in the least significant pair. BC6H uses
// the first 32 two-subset partitions, including their anchor positions.
const P2: [u32; 64] = [
    0x50505050, 0x40404040, 0x54545454, 0x54505040, 0x50404000, 0x55545450, 0x55545040, 0x54504000,
    0x50400000, 0x55555450, 0x55544000, 0x54400000, 0x55555440, 0x55550000, 0x55555500, 0x55000000,
    0x55150100, 0x00004054, 0x15010000, 0x00405054, 0x00004050, 0x15050100, 0x05010000, 0x40505054,
    0x00404050, 0x05010100, 0x14141414, 0x05141450, 0x01155440, 0x00555500, 0x15014054, 0x05414150,
    0x44444444, 0x55005500, 0x11441144, 0x05055050, 0x05500550, 0x11114444, 0x41144114, 0x44111144,
    0x15055054, 0x01055040, 0x05041050, 0x05455150, 0x14414114, 0x50050550, 0x41411414, 0x00141400,
    0x00041504, 0x00105410, 0x10541000, 0x04150400, 0x50410514, 0x41051450, 0x05415014, 0x14054150,
    0x41050514, 0x41505014, 0x40011554, 0x54150140, 0x50505500, 0x00555050, 0x15151010, 0x54540404,
];
const P3: [u32; 64] = [
    0xaa685050, 0x6a5a5040, 0x5a5a4200, 0x5450a0a8, 0xa5a50000, 0xa0a05050, 0x5555a0a0, 0x5a5a5050,
    0xaa550000, 0xaa555500, 0xaaaa5500, 0x90909090, 0x94949494, 0xa4a4a4a4, 0xa9a59450, 0x2a0a4250,
    0xa5945040, 0x0a425054, 0xa5a5a500, 0x55a0a0a0, 0xa8a85454, 0x6a6a4040, 0xa4a45000, 0x1a1a0500,
    0x0050a4a4, 0xaaa59090, 0x14696914, 0x69691400, 0xa08585a0, 0xaa821414, 0x50a4a450, 0x6a5a0200,
    0xa9a58000, 0x5090a0a8, 0xa8a09050, 0x24242424, 0x00aa5500, 0x24924924, 0x24499224, 0x50a50a50,
    0x500aa550, 0xaaaa4444, 0x66660000, 0xa5a0a5a0, 0x50a050a0, 0x69286928, 0x44aaaa44, 0x66666600,
    0xaa444444, 0x54a854a8, 0x95809580, 0x96969600, 0xa85454a8, 0x80959580, 0xaa141414, 0x96960000,
    0xaaaa1414, 0xa05050a0, 0xa0a5a5a0, 0x96000000, 0x40804080, 0xa9a8a9a8, 0xaaaaaa44, 0x2a4a5254,
];
const A2: [u8; 64] = [
    15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 15, 2, 8, 2, 2, 8, 8, 15, 2, 8,
    2, 2, 8, 8, 2, 2, 15, 15, 6, 8, 2, 8, 15, 15, 2, 8, 2, 2, 2, 15, 15, 6, 6, 2, 6, 8, 15, 15, 2,
    2, 15, 15, 15, 15, 15, 2, 2, 15,
];
const A3_1: [u8; 64] = [
    3, 3, 15, 15, 8, 3, 15, 15, 8, 8, 6, 6, 6, 5, 3, 3, 3, 3, 8, 15, 3, 3, 6, 10, 5, 8, 8, 6, 8, 5,
    15, 15, 8, 15, 3, 5, 6, 10, 8, 15, 15, 3, 15, 5, 15, 15, 15, 15, 3, 15, 5, 5, 5, 8, 5, 10, 5,
    10, 8, 13, 15, 12, 3, 3,
];
const A3_2: [u8; 64] = [
    15, 8, 8, 3, 15, 15, 3, 8, 15, 15, 15, 15, 15, 15, 15, 8, 15, 8, 15, 3, 15, 8, 15, 8, 3, 15, 6,
    10, 15, 15, 10, 8, 15, 3, 15, 10, 10, 8, 9, 10, 6, 15, 8, 15, 3, 6, 6, 8, 15, 3, 15, 15, 15,
    15, 15, 15, 15, 15, 15, 15, 3, 15, 15, 8,
];

fn partition(count: usize, shape: usize) -> (u32, u32) {
    match count {
        1 => (0, 1),
        2 => (P2[shape], 1 | 1 << A2[shape]),
        3 => (P3[shape], 1 | 1 << A3_1[shape] | 1 << A3_2[shape]),
        _ => unreachable!(),
    }
}

const W2: [i32; 4] = [0, 21, 43, 64];
const W3: [i32; 8] = [0, 9, 18, 27, 37, 46, 55, 64];
const W4: [i32; 16] = [0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64];

fn take(bits: &mut u128, width: u32) -> usize {
    let v = *bits as usize & ((1 << width) - 1);
    *bits >>= width;
    v
}

fn weights(bits: &mut u128, width: u32, anchors: u32) -> [i32; 16] {
    let table: &[i32] = match width {
        2 => &W2,
        3 => &W3,
        4 => &W4,
        _ => unreachable!(),
    };
    std::array::from_fn(|i| table[take(bits, width - ((anchors >> i) & 1))])
}

fn interpolate(a: i32, b: i32, w: i32) -> i32 {
    ((64 - w) * a + w * b + 32) >> 6
}

fn expand(v: i32, width: u32) -> i32 {
    let high = v << (8 - width);
    high | (high >> width)
}

fn bc7(mut bits: u128) -> Result<[[u32; 4]; 16]> {
    let mode = bits.trailing_zeros();
    let (count, shape_bits, rgb_bits, alpha_bits, primary, secondary) = match mode {
        0 => (3, 4, 4, 0, 3, 0),
        1 => (2, 6, 6, 0, 3, 0),
        2 => (3, 6, 5, 0, 2, 0),
        3 => (2, 6, 7, 0, 2, 0),
        4 => (1, 0, 5, 6, 2, 3),
        5 => (1, 0, 7, 8, 2, 2),
        6 => (1, 0, 7, 7, 4, 0),
        7 => (2, 6, 5, 5, 2, 0),
        _ => return Err(unsupported("reserved BC7 mode (zero prefix byte)")),
    };
    bits >>= mode + 1;
    let (subsets, anchors) = partition(count, take(&mut bits, shape_bits));
    let rotation = if secondary == 0 {
        0
    } else {
        take(&mut bits, 2)
    };
    let swap = mode == 4 && take(&mut bits, 1) != 0;
    let mut endpoints = [[255; 4]; 6];
    let active = &mut endpoints[..2 * count];
    let widths = [rgb_bits, rgb_bits, rgb_bits, alpha_bits];
    for (c, width) in widths.into_iter().enumerate().filter(|&(_, n)| n != 0) {
        for endpoint in &mut *active {
            endpoint[c] = take(&mut bits, width) as i32;
        }
    }
    let extra = u32::from(matches!(mode, 0 | 1 | 3 | 6 | 7));
    let mut parity = 0;
    for (i, endpoint) in active.iter_mut().enumerate() {
        if extra != 0 && (mode != 1 || i % 2 == 0) {
            parity = take(&mut bits, 1) as i32;
        }
        for (value, width) in endpoint.iter_mut().zip(widths) {
            if width != 0 {
                *value = expand((*value << extra) | parity, width + extra);
            }
        }
    }
    let first = weights(&mut bits, primary, anchors);
    let second = (secondary != 0).then(|| weights(&mut bits, secondary, anchors));
    let (mut color, mut alpha) = (&first, second.as_ref().unwrap_or(&first));
    if swap {
        std::mem::swap(&mut color, &mut alpha);
    }
    Ok(std::array::from_fn(|i| {
        let e = 2 * ((subsets >> (2 * i)) & 3) as usize;
        let mut px: [u32; 4] = std::array::from_fn(|c| {
            let w = if c == 3 { alpha[i] } else { color[i] };
            interpolate(endpoints[e][c], endpoints[e + 1][c], w) as u32
        });
        if rotation != 0 {
            px.swap(3, rotation - 1);
        }
        px
    }))
}

fn sign_extend(x: i32, width: u32) -> i32 {
    (x << (32 - width)) >> (32 - width)
}

fn unquantize(x: i32, width: u32, signed: bool) -> i32 {
    if width == 16 || x == 0 {
        return x;
    }
    let sign = u32::from(signed);
    let magnitude = if x.abs() >= (1 << (width - sign)) - 1 {
        65535 >> sign
    } else {
        ((x.abs() << 16) + 32768) >> width
    };
    x.signum() * magnitude
}

// Keep negative values in signed magnitude coordinates until the final
// conversion to binary16 bits. Division must truncate towards zero.
fn finish(x: i32, signed: bool) -> i32 {
    if signed { x * 31 / 32 } else { x * 31 / 64 }
}

fn bc6(block: u128, signed: bool) -> Result<[[u32; 4]; 16]> {
    let mode = block as u32 & if block & 2 == 0 { 3 } else { 31 };
    let mut ep = [[0; 3]; 4];
    let (width, delta, count) = match mode {
        3 | 7 | 11 | 15 => {
            let width = [10, 11, 12, 16][(mode >> 2) as usize];
            let d = 20 - width;
            for c in 0..3 {
                let second = (block >> (35 + 10 * c)) as u32 & 1023;
                let high = (second.reverse_bits() >> 22) & ((1 << (width - 10)) - 1);
                ep[0][c] = ((block >> (5 + 10 * c)) as i32 & 1023) | (high << 10) as i32;
                ep[1][c] = (second as i32) & ((1 << d) - 1);
            }
            (width, [d; 3], 1)
        }
        19 | 23 | 27 | 31 => return Err(unsupported(format!("reserved BC6H mode {mode}"))),
        _ => {
            let (width, delta) = split_endpoints(block, mode, &mut ep);
            (width, delta, 2)
        }
    };
    let transformed = !matches!(mode, 3 | 30);
    let base = ep[0];
    for (i, endpoint) in ep[..2 * count].iter_mut().enumerate() {
        for (c, x) in endpoint.iter_mut().enumerate() {
            if transformed && i != 0 {
                *x = (base[c] + sign_extend(*x, delta[c])) & ((1 << width) - 1);
            }
            if signed {
                *x = sign_extend(*x, width);
            }
            *x = unquantize(*x, width, signed);
        }
    }
    let (subsets, anchors) = partition(count, (block >> 77) as usize & 31);
    let mut bits = block >> if count == 1 { 65 } else { 82 };
    let w = weights(&mut bits, if count == 1 { 4 } else { 3 }, anchors);
    let mut pixels = [[0, 0, 0, 0x3c00]; 16];
    for (i, p) in pixels.iter_mut().enumerate() {
        let e = 2 * ((subsets >> (2 * i)) & 1) as usize;
        for (c, v) in p[..3].iter_mut().enumerate() {
            let x = finish(interpolate(ep[e][c], ep[e + 1][c], w[i]), signed);
            // The most negative 16-bit endpoint is the sole BC6H encoding of infinity.
            if x == -0x7c00 {
                return Err(unsupported(format!("BC6H -INF at texel {i}, channel {c}")));
            }
            *v = x.unsigned_abs() | if x < 0 { 0x8000 } else { 0 };
        }
    }
    Ok(pixels)
}

// BC6H two-subset headers share the low fields. The remaining bits are
// scattered; each list of absolute bit positions runs least significant first.
fn split_endpoints(bits: u128, mode: u32, ep: &mut [[i32; 3]; 4]) -> (u32, [u32; 3]) {
    let field = |pos: u32, n: u32| (bits >> pos) as i32 & ((1 << n) - 1);
    let gather = |positions: &[u32]| positions.iter().rev().fold(0, |v, &p| v * 2 + field(p, 1));
    let (width, delta, g2, g3, b2, b3) = match mode {
        0 => (10, [5; 3], 2, 40, 3, gather(&[50, 60, 70, 76, 4])),
        1 => (7, [6; 3], 24, 3, 14, gather(&[12, 13, 23, 32, 34, 33])),
        2 => (11, [5, 4, 4], 0, 0, 0, gather(&[50, 60, 70, 76])),
        6 => (11, [4, 5, 4], 75, 40, 0, gather(&[69, 60, 70, 76])),
        10 => (11, [4, 4, 5], 0, 0, 40, gather(&[50, 69, 70, 76, 75])),
        14 => (9, [5; 3], 24, 40, 14, gather(&[50, 60, 70, 76, 34])),
        18 => (8, [6, 5, 5], 24, 13, 14, gather(&[50, 60, 23, 33, 34])),
        22 => (8, [5, 6, 5], 24, 40, 14, gather(&[13, 60, 70, 76, 34])),
        26 => (8, [5, 5, 6], 24, 40, 14, gather(&[50, 13, 70, 76, 34, 33])),
        30 => (6, [6; 3], 24, 11, 14, gather(&[12, 13, 23, 32, 34, 33])),
        _ => unreachable!(),
    };
    for (c, &d) in delta.iter().enumerate() {
        let offset = 10 * c as u32;
        ep[0][c] = field(5 + offset, width.min(10));
        if width == 11 {
            ep[0][c] |= field(35 + offset + d, 1) << 10;
        }
        ep[1][c] = field(35 + offset, d);
    }
    ep[2] = [field(65, delta[0]), field(41, 4), field(61, 4)];
    ep[3] = [field(71, delta[0]), field(51, 4), b3];
    if delta[1] > 4 {
        ep[2][1] |= field(g2, 1) << 4;
        ep[3][1] |= field(g3, 1) << 4;
    }
    if delta[2] > 4 {
        ep[2][2] |= field(b2, 1) << 4;
    }
    if delta[1] == 6 {
        let (y, z) = match mode {
            1 => (2, 4),
            22 => (23, 33),
            30 => (21, 31),
            _ => unreachable!(),
        };
        ep[2][1] |= field(y, 1) << 5;
        ep[3][1] |= field(z, 1) << 5;
    }
    if delta[2] == 6 {
        ep[2][2] |= field(if mode == 26 { 23 } else { 22 }, 1) << 5;
    }
    (width, delta)
}
