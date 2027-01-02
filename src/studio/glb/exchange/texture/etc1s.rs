//! BasisLZ ETC1S: one differential ETC endpoint and a selector pattern per block.
use super::*;

pub(super) struct Encoded {
    pub(super) endpoint_count: u16,
    pub(super) selector_count: u16,
    pub(super) endpoints: Vec<u8>,
    pub(super) selectors: Vec<u8>,
    pub(super) tables: Vec<u8>,
    pub(super) slices: Vec<Vec<u8>>,
    pub(super) slice_crc: Vec<u16>,
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    used: u32,
}
impl Bits {
    fn put(&mut self, mut v: u32, mut n: u32) {
        while n > 0 {
            if self.used == 0 {
                self.bytes.push(0);
            }
            let k = n.min(8 - self.used);
            *self.bytes.last_mut().unwrap() |= ((v & ((1 << k) - 1)) << self.used) as u8;
            self.used = (self.used + k) % 8;
            v >>= k;
            n -= k;
        }
    }
    fn symbol(&mut self, v: u32, n: u32) {
        self.put(v.reverse_bits() >> (32 - n), n);
    }
    // A canonical equal-length tree; the code-length alphabet has a single symbol.
    fn tree(&mut self, n: u32) {
        self.put(1 << n, 14);
        self.put(21, 5);
        for x in [
            17, 18, 19, 20, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15, 16,
        ] {
            self.put(u32::from(x == n), 3);
        }
        self.put(0, 1 << n);
    }
}

const DIST: [[i32; 2]; 8] = [
    [2, 8],
    [5, 17],
    [9, 29],
    [13, 42],
    [18, 60],
    [24, 80],
    [33, 106],
    [47, 183],
];
type End = [u8; 4];
fn fit(pixels: &[[u32; 4]; 16], alpha: bool) -> (End, u32) {
    let rgb = pixels.map(|p| {
        if alpha {
            [p[3] as i32; 3]
        } else {
            [p[0] as i32, p[1] as i32, p[2] as i32]
        }
    });
    let mut mean = [0; 3];
    for p in rgb {
        for c in 0..3 {
            mean[c] += p[c];
        }
    }
    let mut best = (u32::MAX, [0; 4], 0);
    for (table, [s, l]) in DIST.into_iter().enumerate() {
        let mut center = mean;
        for _ in 0..3 {
            let q = center.map(|v| ((v * 31 + 2040) / 4080).clamp(0, 31) as u8);
            let colors =
                [-l, -s, s, l].map(|d| q.map(|x| (i32::from(x << 3 | x >> 2) + d).clamp(0, 255)));
            let mut total = 0;
            let mut mask = 0;
            let mut shift = 0;
            for (i, p) in rgb.iter().enumerate() {
                let (err, j) = colors
                    .iter()
                    .enumerate()
                    .map(|(j, r)| ((0..3).map(|c| p[c].abs_diff(r[c]).pow(2)).sum::<u32>(), j))
                    .min()
                    .unwrap();
                total += err;
                mask |= (j as u32) << (2 * i);
                shift += [-l, -s, s, l][j];
            }
            if total < best.0 {
                best = (total, [q[0], q[1], q[2], table as u8], mask);
            }
            let next = mean.map(|x| x - shift);
            if total == 0 || next == center {
                break;
            }
            center = next;
        }
        if best.0 == 0 {
            break;
        }
    }
    (best.1, best.2)
}

// Median-cut in endpoint and selector space, retaining real representatives.
fn palette<const N: usize>(
    v: &mut [([u8; N], usize)],
    ids: &mut [u16],
    book: &mut Vec<[u8; N]>,
    depth: u8,
) {
    let mut lo = v[0].0;
    let mut hi = lo;
    for (x, _) in v.iter() {
        for i in 0..N {
            lo[i] = lo[i].min(x[i]);
            hi[i] = hi[i].max(x[i]);
        }
    }
    let axis = (0..N).max_by_key(|&i| hi[i] - lo[i]).unwrap();
    if depth == 0 || hi == lo {
        let id = book.len() as u16;
        let p = v
            .iter()
            .min_by_key(|(x, _)| {
                (0..N)
                    .map(|j| u32::from((2 * x[j]).abs_diff(lo[j] + hi[j])).pow(2))
                    .sum::<u32>()
            })
            .unwrap()
            .0;
        book.push(p);
        for &(_, i) in v.iter() {
            ids[i] = id;
        }
        return;
    }
    let mid = (lo[axis] + hi[axis]) / 2;
    let mut k = 0;
    for i in 0..v.len() {
        if v[i].0[axis] <= mid {
            v.swap(k, i);
            k += 1;
        }
    }
    let (a, b) = v.split_at_mut(k);
    palette(a, ids, book, depth - 1);
    palette(b, ids, book, depth - 1);
}
fn book<const N: usize>(mut entries: Vec<([u8; N], usize)>) -> (Vec<[u8; N]>, Vec<u16>) {
    let mut ids = vec![0; entries.len()];
    let mut book = vec![];
    palette(&mut entries, &mut ids, &mut book, 13);
    (book, ids)
}
fn raw_block([r, g, b, t]: End, pattern: &[u8; 16]) -> [u8; 8] {
    let mut bits = 0u32;
    for (i, &j) in pattern.iter().enumerate() {
        let k = [3u32, 2, 0, 1][j as usize];
        bits |= ((k & 1) | ((k >> 1) << 16)) << ((i % 4) * 4 + i / 4);
    }
    let [a, c, d, e] = bits.to_be_bytes();
    [r << 3, g << 3, b << 3, t * 36 + 2, a, c, d, e]
}

pub(super) fn encode(images: &[Image]) -> Encoded {
    let mut ep = vec![];
    let mut patterns = vec![];
    let mut ranges = vec![];
    for img in images {
        for plane in 0..if img.n == 4 { 2 } else { 1 } {
            let start = ep.len();
            for y in (0..img.h).step_by(4) {
                for x in (0..img.w).step_by(4) {
                    let (mut end, mask) = fit(&gpu_file::tile(img, x, y), plane == 1);
                    end[3] *= 4;
                    ep.push((end, ep.len()));
                    patterns.push((
                        std::array::from_fn::<_, 16, _>(|i| ((mask >> (i * 2)) & 3) as u8),
                        patterns.len(),
                    ));
                }
            }
            ranges.push((start..ep.len(), img.w.div_ceil(4) as usize));
        }
    }
    let (mut ends, ei) = book(ep);
    for e in &mut ends {
        e[3] /= 4;
    }
    let (sels, si) = book(patterns);
    let mut endpoints = Bits::default();
    for n in [5, 5, 5, 3] {
        endpoints.tree(n);
    }
    endpoints.put(0, 1);
    let mut prev = [16, 16, 16, 0];
    for e in &ends {
        for c in [3, 0, 1, 2] {
            endpoints.symbol(
                u32::from(e[c].wrapping_sub(prev[c])),
                if c == 3 { 3 } else { 5 },
            );
        }
        prev = *e;
    }
    let mut selectors = Bits::default();
    selectors.put(4, 3);
    for s in &sels {
        for &x in s {
            selectors.put(x.into(), 2);
        }
    }
    let eb = ends.len().next_power_of_two().ilog2().max(1);
    let sb = sels.len().next_power_of_two().ilog2().max(1);
    let mut tables = Bits::default();
    for n in [8, eb, sb, 1] {
        tables.tree(n);
    }
    tables.put(8, 13);
    let mut slices = vec![];
    let mut slice_crc = vec![];
    for (range, w) in ranges {
        let mut data = Bits::default();
        let mut raw = Vec::with_capacity(8 * range.len());
        let mut last = 0;
        for (i, k) in range.enumerate() {
            if (i / w) % 2 == 0 && (i % w) % 2 == 0 {
                data.symbol(255, 8);
            }
            let id = ei[k] as usize;
            data.symbol(((id + ends.len() - last) % ends.len()) as u32, eb);
            data.symbol(si[k].into(), sb);
            raw.extend(raw_block(ends[id], &sels[si[k] as usize]));
            last = id;
        }
        slices.push(data.bytes);
        slice_crc.push(basis::crc16(&raw));
    }
    Encoded {
        endpoint_count: ends.len() as u16,
        selector_count: sels.len() as u16,
        endpoints: endpoints.bytes,
        selectors: selectors.bytes,
        tables: tables.bytes,
        slices,
        slice_crc,
    }
}
