//! Integer cluster fit. Select a line in color space from the extrema, then
//! refine its endpoints by solving the two-variable least squares problem for
//! the actual quantized weights. Score the reconstructed UNORM8 texels.
use super::*;

type Pixels = [[u32; 4]; 16];

// Invert each distinct endpoint expansion at compile time. Fill unused byte
// values from their closest representable neighbors, breaking ties downward.
const fn inverse(mode: Mode) -> [u8; 256] {
    let mut map = [0; 256];
    let mut code = 0;
    while code < mode.radix << mode.ebits {
        map[mode.expand(code) as usize] = code as u8;
        code += 1;
    }
    let mut lo = 0;
    while lo < 255 {
        let mut hi = lo + 1;
        while map[hi] == 0 {
            hi += 1;
        }
        let mut i = lo + 1;
        while i < hi {
            map[i] = map[if i - lo <= hi - i { lo } else { hi }];
            i += 1;
        }
        lo = hi;
    }
    map
}

const MAPS: [[u8; 256]; 8] = [
    inverse(Mode::new(0)),
    inverse(Mode::new(1)),
    inverse(Mode::new(2)),
    inverse(Mode::new(3)),
    inverse(Mode::new(4)),
    inverse(Mode::new(6)),
    inverse(Mode::new(10)),
    inverse(Mode::new(18)),
];

impl Mode {
    fn quantizer(self) -> &'static [u8; 256] {
        &MAPS[match self.id {
            0 | 12 => 0,
            2 | 9 => 2,
            3 => 3,
            4 | 7 => 4,
            6 => 5,
            10 | 11 => 6,
            18 => 7,
            _ => 1,
        }]
    }
}

// Solid mode carries a complete ETC1 transcoding hint; search the 32 possible
// shifts of a differential RGB555 color rather than biasing dark colors.
fn solid(p: [u32; 4]) -> [u8; 16] {
    let mut best = u32::MAX;
    let mut hint = 0;
    for (table, shifts) in lz::ETC.iter().enumerate() {
        for (sel, &delta) in shifts.iter().enumerate() {
            let mut bits = 1 | (table << 1) | (sel << 4);
            let mut err = 0;
            for (i, &c) in p[..3].iter().enumerate() {
                let base = ((c as i32 - delta).clamp(0, 255) * 31 + 127) / 255;
                bits |= (base as usize) << (6 + 5 * i);
                let v = (((base << 3) | (base >> 2)) + delta).clamp(0, 255);
                err += c.abs_diff(v as u32).pow(2);
            }
            if err < best {
                hint = bits;
                best = err;
            }
        }
    }
    let rgba = u32::from_le_bytes(p.map(|v| v as u8));
    (23 | (u128::from(rgba) << 5) | ((hint as u128) << 37)).to_le_bytes()
}

// Select the ETC subblock orientation preserving the stronger color edge.
// The two intensity tables approximate the luminance span of each half.
fn hints(mode: Mode, px: &Pixels, alpha_range: u32) -> u32 {
    let mut sum = [[0i32; 3]; 2];
    for (i, p) in px.iter().enumerate() {
        for (split, row) in sum.iter_mut().enumerate() {
            for (d, &x) in row.iter_mut().zip(p) {
                *d += if i & (2 << (split * 2)) == 0 {
                    x as i32
                } else {
                    -(x as i32)
                };
            }
        }
    }
    let scores = sum.map(|v| v.iter().map(|x| x * x).sum::<i32>());
    let flip = u32::from(scores[1] > scores[0]);
    let mut lo = [765; 2];
    let mut hi = [0; 2];
    for (i, p) in px.iter().enumerate() {
        let half = (i >> (1 + flip * 2)) & 1;
        let luma = p[0] + p[1] + p[2];
        lo[half] = lo[half].min(luma);
        hi[half] = hi[half].max(luma);
    }
    let mut rgb = flip;
    for i in 0..2 {
        let radius = (hi[i] - lo[i] + 3) / 6;
        let table = lz::ETC.iter().position(|t| t[3] as u32 >= radius).unwrap();
        rgb |= (table as u32) << (2 + 3 * i);
    }
    let mut bits = if matches!(mode.id, 10..=12) {
        rgb << 1
    } else {
        (rgb << 2) | (13 << 10)
    };
    if mode.channels != 3 {
        // EAC table 13 has a span of 19 steps. A constant alpha needs 13/1.
        let mult = ((alpha_range + 9) / 19).max(1);
        bits |= (13 | (mult << 4)) << (mode.hints() - 8);
    }
    bits
}

struct Candidate {
    mode: Mode,
    config: usize,
    codes: [u8; 18],
    indices: [[u8; 2]; 16],
    loss: u32,
}

impl Candidate {
    fn consider(&mut self, px: &Pixels, id: usize, config: usize) {
        if self.loss != 0 {
            let trial = Self::fit(px, id, config);
            if trial.loss < self.loss {
                *self = trial;
            }
        }
    }

    fn fit(px: &Pixels, id: usize, config: usize) -> Self {
        let mode = Mode::new(id);
        let mut result = Self {
            mode,
            config,
            codes: [0; 18],
            indices: [[0; 2]; 16],
            loss: 0,
        };
        let mut components = if mode.channels == 2 {
            [0, 3, 1, 2]
        } else {
            [0, 1, 2, 3]
        };
        let count = mode.channels - usize::from(mode.dual);
        if mode.dual {
            components.swap(if id == 17 { 1 } else { config }, count);
        }
        if mode.subsets == 1 {
            result.fit_line(px, &components[..count], 0, 0, u16::MAX);
            if mode.dual {
                result.fit_line(px, &components[count..=count], 0, 1, u16::MAX);
            }
        } else {
            let mut masks = [0u16; 3];
            let pattern = mode.patterns()[config];
            for i in 0..16 {
                masks[((pattern >> (i * 2)) & 3) as usize] |= 1 << i;
            }
            for (s, &mask) in masks[..mode.subsets].iter().enumerate() {
                result.fit_line(px, &components[..count], s, 0, mask);
            }
        }
        result
    }

    fn fit_line(
        &mut self,
        px: &Pixels,
        channels: &[usize],
        subset: usize,
        plane: usize,
        mask: u16,
    ) {
        let mode = self.mode;
        let table = mode.weights();
        let quant = mode.quantizer();
        let anchor = mask.trailing_zeros() as usize;
        // Two farthest-point sweeps also handle negatively correlated channels.
        let mut ends = [px[anchor]; 2];
        for end in 0..2 {
            let mut far = 0;
            for i in Members(mask) {
                let mut distance = 0;
                for &c in channels {
                    distance += px[i][c].abs_diff(ends[1 - end][c]).pow(2);
                }
                if distance > far {
                    ends[end] = px[i];
                    far = distance;
                }
            }
        }
        let mut best = u32::MAX;
        for pass in 0..2 {
            let mut line = [0i32; 4];
            let mut norm = 0;
            for &c in channels {
                for endpoint in &mut ends {
                    endpoint[c] = mode.expand(quant[endpoint[c] as usize].into());
                }
                line[c] = ends[1][c] as i32 - ends[0][c] as i32;
                norm += line[c] * line[c];
            }
            let mut indices = [0; 16];
            let mut loss = 0;
            for i in Members(mask) {
                let mut dot = 0;
                for &c in channels {
                    dot += (px[i][c] as i32 - ends[0][c] as i32) * line[c];
                }
                let idx = if norm == 0 {
                    0
                } else {
                    ((dot.clamp(0, norm) * (table.len() as i32 - 1) + norm / 2) / norm) as usize
                };
                indices[i] = idx as u8;
                for &c in channels {
                    let actual = interpolate(ends[0][c], ends[1][c], table[idx], false);
                    let weight = if mode.channels == 2 && c == 0 { 3 } else { 1 };
                    loss += weight * actual.abs_diff(px[i][c]).pow(2);
                }
            }
            if loss < best {
                best = loss;
                // The anchor's high bit is implicit. Swap only the channels
                // of this plane, then complement its indices in this subset.
                let swap = usize::from(indices[anchor] >= (1 << (mode.wbits - 1)));
                for &c in channels {
                    let slot = if mode.channels == 2 && c == 3 { 1 } else { c };
                    let at = 2 * (subset * mode.channels + slot);
                    for j in 0..2 {
                        self.codes[at + j] = quant[ends[j ^ swap][c] as usize];
                    }
                }
                let invert = (swap * (table.len() - 1)) as u8;
                for i in Members(mask) {
                    self.indices[i][plane] = indices[i] ^ invert;
                }
            }
            if pass == 1 || loss == 0 || norm == 0 || channels.len() == 1 {
                break;
            }
            // Regress channel values against the decoded weights in [0, 64].
            let (mut sum, mut squares) = (0i64, 0i64);
            let mut values = [0i64; 4];
            let mut products = [0i64; 4];
            for i in Members(mask) {
                let w = i64::from(table[indices[i] as usize]);
                sum += w;
                squares += w * w;
                for &c in channels {
                    values[c] += i64::from(px[i][c]);
                    products[c] += w * i64::from(px[i][c]);
                }
            }
            let n = i64::from(mask.count_ones());
            let det = n * squares - sum * sum;
            if det == 0 {
                break;
            }
            for &c in channels {
                let offset = values[c] * squares - products[c] * sum;
                let slope = n * products[c] - sum * values[c];
                ends[0][c] = ((offset + det / 2) / det).clamp(0, 255) as u32;
                ends[1][c] = ((offset + 64 * slope + det / 2) / det).clamp(0, 255) as u32;
            }
        }
        self.loss += best;
    }

    fn pack(&self, px: &Pixels, alpha_range: u32) -> [u8; 16] {
        let m = self.mode;
        let (code, len) = PREFIX[m.id];
        let mut bits = u128::from(code);
        let mut offset = len;
        let mut put = |value: u32, n: u8| {
            debug_assert!(value < 1 << n && offset + n <= 128);
            bits |= u128::from(value) << offset;
            offset += n;
        };
        put(hints(m, px, alpha_range), m.hints());
        let pattern = if m.subsets > 1 {
            put(self.config as u32, m.pattern_bits());
            m.patterns()[self.config]
        } else {
            if m.dual && m.id != 17 {
                put(self.config as u32, 2);
            }
            0
        };
        let codes = &self.codes[..m.channels * 2 * m.subsets];
        if m.radix != 1 {
            for group in codes.chunks(m.group()) {
                let value = group
                    .iter()
                    .rev()
                    .fold(0, |v, &c| v * m.radix + u32::from(c >> m.ebits));
                put(value, m.digit_bits(group.len()));
            }
        }
        for &v in codes {
            put(u32::from(v) & ((1 << m.ebits) - 1), m.ebits);
        }
        let mut seen = 0;
        for (i, pair) in self.indices.iter().enumerate() {
            let subset = (pattern >> (i * 2)) & 3;
            let n = m.wbits - u8::from(seen & (1 << subset) == 0);
            seen |= 1 << subset;
            put(pair[0].into(), n);
            if m.dual {
                put(pair[1].into(), n);
            }
        }
        bits.to_le_bytes()
    }
}

struct Members(u16);

impl Iterator for Members {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        if self.0 == 0 {
            return None;
        }
        let i = self.0.trailing_zeros();
        self.0 &= self.0 - 1;
        Some(i as usize)
    }
}

// Rank partition shapes by the variance explained by their subset means.
// The global sum of squares is common to every shape and cancels out.
fn partition(px: &Pixels, patterns: &[u32]) -> usize {
    let mut best = 0;
    let mut score = 0;
    for (i, &pattern) in patterns.iter().enumerate() {
        let mut counts = [0u32; 3];
        let mut sums = [[0u32; 4]; 3];
        for (j, p) in px.iter().enumerate() {
            let s = ((pattern >> (j * 2)) & 3) as usize;
            counts[s] += 1;
            for (v, c) in sums[s].iter_mut().zip(p) {
                *v += c;
            }
        }
        let mut value = 0;
        for (sum, n) in sums.iter().zip(counts) {
            if let Some(n) = std::num::NonZeroU32::new(n) {
                value += sum.iter().map(|x| x * x).sum::<u32>() / n;
            }
        }
        if value > score {
            score = value;
            best = i;
        }
    }
    best
}

pub(super) fn encode(px: &Pixels) -> [u8; 16] {
    if px.iter().all(|p| *p == px[0]) {
        return solid(px[0]);
    }
    let mut low = px[0];
    let mut high = px[0];
    let mut gray = true;
    for p in px {
        for c in 0..4 {
            low[c] = low[c].min(p[c]);
            high[c] = high[c].max(p[c]);
        }
        gray &= p[0] == p[1] && p[1] == p[2];
    }
    let opaque = low[3] == 255;
    let alpha = high[3] - low[3];
    let mut best = Candidate::fit(
        px,
        if gray {
            15
        } else if opaque {
            5
        } else {
            14
        },
        0,
    );
    if best.loss == 0 {
        return best.pack(px, alpha);
    }
    if gray {
        if alpha > 0 {
            best.consider(px, 17, 0);
        }
    } else if opaque {
        best.consider(px, 0, 0);
        best.consider(px, 1, 0);
    } else {
        best.consider(px, 12, 0);
        best.consider(px, 10, 0);
    }
    if best.loss > 16 {
        if opaque {
            best.consider(px, 18, 0);
        }
        if !gray {
            for c in 0..if opaque { 3 } else { 4 } {
                if low[c] != high[c] {
                    best.consider(px, if opaque { 6 } else { 11 }, c);
                    if !opaque {
                        best.consider(px, 13, c);
                    }
                }
            }
        }
    }
    if best.loss > 256 {
        let pat = partition(px, TWO);
        if gray {
            best.consider(px, 16, pat);
        } else if opaque {
            best.consider(px, 2, pat);
            best.consider(px, 4, pat);
            best.consider(px, 3, partition(px, THREE));
            best.consider(px, 7, partition(px, SEVEN));
        } else {
            best.consider(px, 9, pat);
        }
    }
    best.pack(px, alpha)
}
