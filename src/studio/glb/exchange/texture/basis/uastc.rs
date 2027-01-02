//! Khronos Data Format Specification, Universal ASTC Compressed Texture Images:
//! https://registry.khronos.org/DataFormat/specs/1.4/dataformat.1.4.html#UASTC
use super::*;
mod fit;

// Prefix values in little-endian bit order, indexed by mode.
const PREFIX: [(u8, u8); 19] = [
    (1, 4),
    (53, 6),
    (29, 5),
    (3, 5),
    (19, 5),
    (11, 5),
    (27, 5),
    (7, 5),
    (23, 5),
    (15, 5),
    (2, 3),
    (0, 2),
    (6, 3),
    (31, 5),
    (13, 5),
    (5, 7),
    (21, 6),
    (37, 6),
    (9, 4),
];
const LOOKUP: [u8; 128] = {
    let mut lookup = [19; 128];
    let mut i = 0;
    while i < PREFIX.len() {
        let (code, len) = PREFIX[i];
        let mut j = code as usize;
        while j < 128 {
            lookup[j] = i as u8;
            j += 1 << len;
        }
        i += 1;
    }
    lookup
};

// Two bits per texel in raster order. The first occurrence of each subset is
// its weight anchor, so no additional anchor table is needed.
const TWO: &[u32] = &[
    0x50505050, 0x40404040, 0x01010101, 0x54505040, 0x05151555, 0x55545450, 0x00010515, 0x01051555,
    0x50400000, 0x00000105, 0x55544000, 0x01155555, 0x00000115, 0x00005555, 0x55555500, 0x00555555,
    0x55551501, 0x40545555, 0x00405054, 0x00004050, 0x15050100, 0x50545555, 0x15050501, 0x00404050,
    0x50545455, 0x14141414, 0x55000055, 0x11111111, 0x00550055, 0x05145041,
];
const SEVEN: &[u32] = &[
    0x00005500, 0x10101010, 0x00010505, 0x50504000, 0x55005555, 0x04040404, 0x55555040, 0x50505054,
    0x05500005, 0x00005454, 0x15150000, 0x05000005, 0x00005054, 0x55554000, 0x14555555, 0x01050505,
    0x01015555, 0x01051450, 0x00005455,
];
const THREE: &[u32] = &[
    0xa5a50000, 0xaa005555, 0xaa000055, 0x0000aa55, 0x25252525, 0x94949494, 0x58585858, 0x56560202,
    0x92929292, 0x55aa0055, 0xa05050a0,
];

#[derive(Clone, Copy)]
struct Mode {
    id: usize,
    channels: usize,
    subsets: usize,
    dual: bool,
    ebits: u8,
    wbits: u8,
    radix: u32,
}

impl Mode {
    const fn new(id: usize) -> Self {
        let channels = match id {
            15..=17 => 2,
            9..=14 => 4,
            _ => 3,
        };
        let subsets = match id {
            3 => 3,
            2 | 4 | 7 | 9 | 16 => 2,
            _ => 1,
        };
        Self {
            id,
            channels,
            subsets,
            dual: matches!(id, 6 | 11 | 13 | 17),
            ebits: [6, 8, 4, 2, 3, 8, 5, 3, 0, 4, 4, 4, 6, 8, 8, 8, 8, 8, 5][id],
            wbits: [4, 2, 3, 2, 2, 3, 2, 2, 0, 2, 4, 2, 3, 1, 2, 4, 2, 2, 5][id],
            radix: match id {
                0 | 3 | 10..=12 => 3,
                4 | 6 | 7 => 5,
                _ => 1,
            },
        }
    }

    fn patterns(self) -> &'static [u32] {
        match self.id {
            3 => THREE,
            7 => SEVEN,
            _ if self.subsets == 2 => TWO,
            _ => &[0],
        }
    }

    fn pattern_bits(self) -> u8 {
        match self.subsets {
            3 => 4,
            2 => 5,
            _ => 0,
        }
    }

    fn hints(self) -> u8 {
        match self.id {
            10..=12 => 17,
            9..=17 => 23,
            _ => 15,
        }
    }

    fn weights(self) -> &'static [u32] {
        match self.wbits {
            1 => &[0, 64],
            2 => &[0, 21, 43, 64],
            3 => &[0, 9, 18, 27, 37, 46, 55, 64],
            4 => &[0, 4, 8, 12, 17, 21, 25, 29, 35, 39, 43, 47, 52, 56, 60, 64],
            _ => &[
                0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 34, 36, 38, 40, 42, 44,
                46, 48, 50, 52, 54, 56, 58, 60, 62, 64,
            ],
        }
    }

    // ASTC color unquantization: the low bit mirrors the lower half of
    // the range, while a trit/quint interleaves the intermediate values.
    const fn expand(self, code: u32) -> u32 {
        if self.radix == 1 {
            return (code << (8 - self.ebits)) | (code >> (2 * self.ebits - 8));
        }
        let d = code >> self.ebits;
        let v = (code & ((1 << self.ebits) - 1)) >> 1;
        let t = match self.ebits {
            2 => 278 * v + 93 * d,
            3 => ((v << 7) | (v << 1) | (v >> 1)) + 26 * d,
            4 => ((v << 6) | v) + 22 * d,
            5 => ((v << 5) | (v >> 3)) + 6 * d,
            _ => ((v << 4) | (v >> 4)) + 5 * d,
        };
        if code & 1 == 0 {
            t >> 2
        } else {
            255 - (t >> 2)
        }
    }

    fn group(self) -> usize {
        if self.radix == 3 { 5 } else { 3 }
    }

    fn digit_bits(self, n: usize) -> u8 {
        match (self.radix, n) {
            (5, _) => 7,
            (3, 5) => 8,
            (3, 3) => 5,
            _ => 2,
        }
    }
}

fn take(stream: &mut u128, bits: u8) -> u32 {
    let value = *stream as u32 & ((1 << bits) - 1);
    *stream >>= bits;
    value
}

fn interpolate(lo: u32, hi: u32, w: u32, srgb: bool) -> u32 {
    let sum = lo * (64 - w) + hi * w;
    if srgb {
        (sum + 32) >> 6
    } else {
        (sum * 257 + 32) >> 14
    }
}

pub(super) fn decode(data: &[u8], srgb: bool) -> Result<[[u32; 4]; 16]> {
    let mut stream = u128::from_le_bytes(data.try_into().map_err(|_| error("UASTC block size"))?);
    let id = LOOKUP[(stream & 127) as usize] as usize;
    if id == 19 {
        return Err(error("reserved UASTC mode 19"));
    }
    stream >>= PREFIX[id].1;
    if id == 8 {
        let color = std::array::from_fn(|_| take(&mut stream, 8));
        if stream >> 21 != 0 {
            return Err(error("nonzero UASTC solid block padding"));
        }
        return Ok([color; 16]);
    }
    let mode = Mode::new(id);
    let hints = take(&mut stream, mode.hints());
    if mode.channels != 3 && (hints >> (mode.hints() - 4)) == 0 {
        return Err(error("zero UASTC ETC2 multiplier"));
    }
    let pat = take(&mut stream, mode.pattern_bits()) as usize;
    let mut pattern = *mode
        .patterns()
        .get(pat)
        .ok_or_else(|| error(format!("invalid UASTC partition {pat} in mode {id}")))?;
    let csel = match id {
        17 => 3,
        _ if mode.dual => take(&mut stream, 2) as usize,
        _ => 4,
    };
    let mut digits = [0; 18];
    if mode.radix != 1 {
        let n = mode.channels * 2 * mode.subsets;
        for group in digits[..n].chunks_mut(mode.group()) {
            let mut packed = take(&mut stream, mode.digit_bits(group.len()));
            for d in group {
                *d = packed % mode.radix;
                packed /= mode.radix;
            }
        }
    }
    let mut pairs = [[[255; 2]; 4]; 3];
    let mut i = 0;
    for pair in &mut pairs[..mode.subsets] {
        for channel in &mut pair[..mode.channels] {
            for v in channel {
                *v = mode.expand(take(&mut stream, mode.ebits) | digits[i] << mode.ebits);
                i += 1;
            }
        }
        if mode.channels == 2 {
            *pair = [pair[0], pair[0], pair[0], pair[1]];
        }
    }
    let table = mode.weights();
    let mut seen = 0;
    let pixels = std::array::from_fn(|_| {
        let subset = (pattern & 3) as usize;
        pattern >>= 2;
        let bits = mode.wbits - u8::from(seen & (1 << subset) == 0);
        seen |= 1 << subset;
        let first = table[take(&mut stream, bits) as usize];
        let second = if mode.dual {
            table[take(&mut stream, bits) as usize]
        } else {
            0
        };
        std::array::from_fn(|c| {
            let [lo, hi] = pairs[subset][c];
            interpolate(lo, hi, if c == csel { second } else { first }, srgb)
        })
    });
    if stream != 0 {
        return Err(error("nonzero UASTC block padding"));
    }
    Ok(pixels)
}

pub(super) fn encode(px: &[[u32; 4]; 16]) -> [u8; 16] {
    fit::encode(px)
}
