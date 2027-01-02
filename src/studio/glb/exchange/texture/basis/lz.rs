//! KTX 2.0, BasisLZ/ETC1S Bitstream Specification. Both containers use
//! the same codebooks, selector history and raster-order prediction stream.
use super::*;

struct Bits<'a> {
    bytes: &'a [u8],
    buffer: u32,
    available: u8,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            buffer: 0,
            available: 0,
        }
    }

    fn bits(&mut self, n: u8) -> Result<usize> {
        while self.available < n {
            let (&v, rest) = self
                .bytes
                .split_first()
                .ok_or_else(|| error("truncated BasisLZ stream"))?;
            self.bytes = rest;
            self.buffer |= u32::from(v) << self.available;
            self.available += 8;
        }
        let v = self.buffer & ((1 << n) - 1);
        self.buffer >>= n;
        self.available -= n;
        Ok(v as usize)
    }

    fn run(&mut self, bits: u8) -> Result<usize> {
        let mut n = 0;
        for shift in (0..32).step_by(bits.into()) {
            let v = self.bits(bits + 1)?;
            n |= (v & ((1 << bits) - 1)) << shift;
            if v >> bits == 0 && n <= u32::MAX as usize {
                return Ok(n);
            }
        }
        Err(error("invalid BasisLZ variable-length run"))
    }
}

// Codes in each length class occupy a single consecutive range. The symbols
// are stored in canonical order, so there is no tree traversal or 64K table.
struct Huffman {
    starts: [u32; 17],
    offsets: [usize; 18],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self> {
        let mut starts = [0; 17];
        let mut offsets = [0; 18];
        for &len in lengths {
            if len > 0 {
                offsets[usize::from(len) + 1] += 1;
            }
        }
        let mut code = 0;
        for i in 1..=16 {
            starts[i] = code;
            code += offsets[i + 1] as u32;
            if code > 1 << i {
                return Err(error("oversubscribed BasisLZ Huffman tree"));
            }
            code <<= 1;
            offsets[i + 1] += offsets[i];
        }
        if offsets[17] == 0 || (offsets[17] > 1 && code != 1 << 17) {
            return Err(error("incomplete BasisLZ Huffman tree"));
        }
        let mut symbols = vec![0; offsets[17]];
        let mut cursor = offsets;
        for (symbol, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let p = &mut cursor[len as usize];
                symbols[*p] = symbol as u16;
                *p += 1;
            }
        }
        Ok(Self {
            starts,
            offsets,
            symbols,
        })
    }

    fn next(&self, input: &mut Bits<'_>) -> Result<usize> {
        let mut code = 0u32;
        for i in 1..=16 {
            code = (code << 1) | input.bits(1)? as u32;
            let index = self.offsets[i] + (code - self.starts[i]) as usize;
            if index < self.offsets[i + 1] {
                return Ok(self.symbols[index].into());
            }
        }
        Err(error("invalid BasisLZ Huffman code"))
    }

    fn read(input: &mut Bits<'_>) -> Result<Self> {
        let n = input.bits(14)?;
        Self::read_lengths(input, n)
    }

    fn read_lengths(input: &mut Bits<'_>, n: usize) -> Result<Self> {
        const ORDER: [usize; 21] = [
            17, 18, 19, 20, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15, 16,
        ];
        let k = input.bits(5)?;
        if n == 0 || k == 0 || k > ORDER.len() {
            return Err(error("invalid BasisLZ Huffman header"));
        }
        let mut sizes = [0; 21];
        for &index in &ORDER[..k] {
            sizes[index] = input.bits(3)? as u8;
        }
        let table = Self::new(&sizes)?;
        let mut lengths = Vec::with_capacity(n);
        while lengths.len() < n {
            let symbol = table.next(input)?;
            if symbol <= 16 {
                lengths.push(symbol as u8);
                continue;
            }
            let (base, bits) = [(3, 3), (11, 7), (3, 2), (7, 7)][symbol - 17];
            let end = lengths.len() + base + input.bits(bits)?;
            if end > n {
                return Err(error("BasisLZ code length run exceeds table"));
            }
            let value = if symbol < 19 {
                0
            } else {
                *lengths
                    .last()
                    .filter(|&&v| v != 0)
                    .ok_or_else(|| error("invalid BasisLZ repeat"))?
            };
            lengths.resize(end, value);
        }
        Self::new(&lengths)
    }
}

pub(super) const ETC: [[i32; 4]; 8] = [
    [-8, -2, 2, 8],
    [-17, -5, 5, 17],
    [-29, -9, 9, 29],
    [-42, -13, 13, 42],
    [-60, -18, 18, 60],
    [-80, -24, 24, 80],
    [-106, -33, 33, 106],
    [-183, -47, 47, 183],
];

struct Endpoint {
    bytes: [u8; 4],
    colors: [[u8; 3]; 4],
}

fn endpoints(n: u16, data: &[u8]) -> Result<Vec<Endpoint>> {
    let mut b = Bits::new(data);
    let colors = [
        Huffman::read(&mut b)?,
        Huffman::read(&mut b)?,
        Huffman::read(&mut b)?,
    ];
    let intensity = Huffman::read(&mut b)?;
    let gray = b.bits(1)? != 0;
    let mut rgb = [16; 3];
    let mut index = 0;
    let mut out = Vec::with_capacity(n.into());
    for _ in 0..n {
        index = (index + intensity.next(&mut b)?) & 7;
        for v in &mut rgb[..if gray { 1 } else { 3 }] {
            let model = match *v {
                0..=9 => 0,
                10..=21 => 1,
                _ => 2,
            };
            *v = (*v + colors[model].next(&mut b)?) & 31;
        }
        if gray {
            rgb = [rgb[0]; 3];
        }
        let [r, g, blue] = rgb.map(|v| (v << 3) as u8);
        let base = rgb.map(|x| ((x << 3) | (x >> 2)) as i32);
        out.push(Endpoint {
            bytes: [r, g, blue, (index as u8 * 36) | 2],
            colors: ETC[index].map(|delta| base.map(|v| (v + delta).clamp(0, 255) as u8)),
        });
    }
    Ok(out)
}

fn selectors(n: u16, data: &[u8]) -> Result<Vec<u32>> {
    let mut b = Bits::new(data);
    if b.bits(2)? != 0 {
        return Err(unsupported("external BasisLZ selector book"));
    }
    let delta = if b.bits(1)? == 0 {
        let size = b.bits(14)?;
        if size == 0 && n == 1 {
            None
        } else {
            Some(Huffman::read_lengths(&mut b, size)?)
        }
    } else {
        None
    };
    let mut out = Vec::with_capacity(n.into());
    let mut rows = [0; 4];
    for i in 0..n {
        for row in &mut rows {
            match &delta {
                Some(t) if i != 0 => *row ^= u8::try_from(t.next(&mut b)?).map_err(error)?,
                _ => *row = b.bits(8)? as u8,
            }
        }
        out.push(u32::from_le_bytes(rows));
    }
    Ok(out)
}

// The per-slice checksum in a .basis file covers the unpacked ETC1S blocks.
// ETC1 uses column-major bitplanes, not the row-major BasisLZ selector order.
fn block_crc(crc: u16, endpoint: &Endpoint, selectors: u32) -> u16 {
    let mut planes = 0u32;
    for i in 0..16 {
        let code = [3u32, 2, 0, 1][((selectors >> (2 * i)) & 3) as usize];
        planes |= ((code & 1) | ((code >> 1) << 16)) << (4 * (i % 4) + i / 4);
    }
    crc_update(crc_update(crc, &endpoint.bytes), &planes.to_be_bytes())
}

pub(super) struct Codebook {
    endpoints: Vec<Endpoint>,
    selectors: Vec<u32>,
    predict: Huffman,
    delta: Huffman,
    select: Huffman,
    repeat: Huffman,
    history: usize,
}

impl Codebook {
    pub(super) fn read(ne: u16, ns: u16, ep: &[u8], sel: &[u8], tables: &[u8]) -> Result<Self> {
        if ne == 0 || ns == 0 {
            return Err(error("empty BasisLZ codebook"));
        }
        let mut b = Bits::new(tables);
        Ok(Self {
            endpoints: endpoints(ne, ep)?,
            selectors: selectors(ns, sel)?,
            predict: Huffman::read(&mut b)?,
            delta: Huffman::read(&mut b)?,
            select: Huffman::read(&mut b)?,
            repeat: Huffman::read(&mut b)?,
            history: b.bits(13)?,
        })
    }

    pub(super) fn unpack(
        &self,
        data: &[u8],
        img: &mut Image,
        alpha: bool,
        checksum: Option<u16>,
    ) -> Result<()> {
        let mut input = Bits::new(data);
        let mut history = vec![0; self.history];
        let mut rover = self.history / 2;
        let mut crc = 0xffff;
        let (w, h) = (img.w as usize, img.h as usize);
        let (nx, ny) = (w.div_ceil(4), h.div_ceil(4));
        let mut above = vec![0; nx];
        let mut predictors = vec![0; nx.div_ceil(2)];
        let mut previous = 0;
        let mut prediction = 0;
        let mut pred_run = 0;
        let mut sel_run = 0;
        let count = self.selectors.len();
        for y in 0..ny {
            let mut upper_left = 0;
            for x in 0..nx {
                // Each prediction symbol covers a 2x2 block group. Retain its
                // bottom row and a single scanline of endpoint indices.
                let pred = &mut predictors[x / 2];
                if (x | y) & 1 == 0 {
                    if pred_run != 0 {
                        pred_run -= 1;
                    } else {
                        match self.predict.next(&mut input)? {
                            n @ 0..=255 => prediction = n,
                            256 => pred_run = input.run(4)? + 2,
                            _ => return Err(error("invalid BasisLZ predictor")),
                        }
                    }
                    *pred = prediction;
                }
                let shift = 4 * (y & 1) + 2 * (x & 1);
                let index = match (*pred >> shift) & 3 {
                    0 if x > 0 => previous,
                    1 if y > 0 => above[x],
                    2 if x > 0 && y > 0 => upper_left,
                    3 => {
                        let d = self.delta.next(&mut input)?;
                        if d >= self.endpoints.len() {
                            return Err(error("BasisLZ endpoint delta outside codebook"));
                        }
                        (previous + d) % self.endpoints.len()
                    }
                    _ => return Err(error(format!("BasisLZ predictor outside image at {x},{y}"))),
                };
                upper_left = std::mem::replace(&mut above[x], index);
                previous = index;
                let mut s = if sel_run == 0 {
                    self.select.next(&mut input)?
                } else {
                    sel_run -= 1;
                    count
                };
                if s == count + self.history {
                    let run = match self.repeat.next(&mut input)? {
                        63 => input.run(7)?,
                        n @ 0..=62 => n,
                        _ => return Err(error("invalid BasisLZ selector run")),
                    };
                    sel_run = run + 2;
                    s = count;
                }
                if s >= count {
                    let slot = s - count;
                    s = *history
                        .get(slot)
                        .ok_or_else(|| error("BasisLZ selector history index"))?;
                    history.swap(slot, slot / 2);
                } else if self.history != 0 {
                    history[rover] = s;
                    rover += 1;
                    if rover == self.history {
                        rover = self.history / 2;
                    }
                }
                let ep = &self.endpoints[index];
                let mask = self.selectors[s];
                if checksum.is_some() {
                    crc = block_crc(crc, ep, mask);
                }
                for row in 0..(h - 4 * y).min(4) {
                    let offset = (4 * y + row) * w + 4 * x;
                    for col in 0..(w - 4 * x).min(4) {
                        let c = ep.colors[((mask >> (8 * row + 2 * col)) & 3) as usize];
                        let p = &mut img.pixels[offset + col];
                        if alpha {
                            p[3] = c[1].into();
                        } else {
                            *p = [c[0].into(), c[1].into(), c[2].into(), 255];
                        }
                    }
                }
            }
        }
        if sel_run != 0 || pred_run != 0 {
            return Err(error("BasisLZ run extends past last block"));
        }
        if checksum.is_some_and(|expected| expected != !crc) {
            return Err(error("ETC1S slice checksum mismatch"));
        }
        Ok(())
    }
}
