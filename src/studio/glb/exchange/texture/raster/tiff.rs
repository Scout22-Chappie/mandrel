use super::*;
use flate2::{Decompress, FlushDecompress, Status};

pub(super) fn encode(img: &Image) -> Vec<u8> {
    let n = img.n as u32;
    let width = img.kind.bytes() as u32;
    let sample = if matches!(img.kind, Float16 | Float32) {
        3u32
    } else {
        1
    };
    let row = img.w * n * width;
    let rows = (65536 / row).clamp(1, img.h);
    let strips = img.h.div_ceil(rows);
    let count = 11 + u16::from(n == 4);
    let bits = 14 + 12 * u32::from(count);
    let sample_format = bits + if n == 1 { 0 } else { 2 * n };
    let offsets = sample_format + if n == 1 { 0 } else { 2 * n };
    let counts = offsets + if strips == 1 { 0 } else { 4 * strips };
    let start = counts + if strips == 1 { 0 } else { 4 * strips };
    let mut out = Vec::with_capacity((start + row * img.h) as usize);
    out.extend(b"II*\0\x08\0\0\0");
    out.extend(count.to_le_bytes());
    let mut tag = |id: u16, kind: u16, len: u32, v: u32| {
        out.extend(id.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(len.to_le_bytes());
        out.extend(v.to_le_bytes());
    };
    tag(256, 4, 1, img.w);
    tag(257, 4, 1, img.h);
    tag(258, 3, n, if n == 1 { width * 8 } else { bits });
    tag(259, 3, 1, 1);
    tag(262, 3, 1, if n == 1 { 1 } else { 2 });
    tag(273, 4, strips, if strips == 1 { start } else { offsets });
    tag(277, 3, 1, n);
    tag(278, 4, 1, rows);
    tag(
        279,
        4,
        strips,
        if strips == 1 { row * img.h } else { counts },
    );
    tag(284, 3, 1, 1);
    if n == 4 {
        tag(338, 3, 1, 2);
    }
    tag(339, 3, n, if n == 1 { sample } else { sample_format });
    out.extend([0; 4]);
    if n > 1 {
        for x in [width * 8, sample] {
            for _ in 0..n {
                out.extend((x as u16).to_le_bytes());
            }
        }
    }
    if strips > 1 {
        for i in 0..strips {
            out.extend((start + i * rows * row).to_le_bytes());
        }
        for i in 0..strips {
            out.extend(((img.h - i * rows).min(rows) * row).to_le_bytes());
        }
    }
    for p in &img.pixels {
        for x in &p[..img.n] {
            out.extend(&x.to_le_bytes()[..width as usize]);
        }
    }
    out
}

#[derive(Clone, Copy)]
enum Order {
    Little,
    Big,
}

impl Order {
    fn value(self, b: &[u8]) -> usize {
        match (self, b) {
            (_, [x]) => *x as usize,
            (Self::Little, [a, b]) => u16::from_le_bytes([*a, *b]) as usize,
            (Self::Big, [a, b]) => u16::from_be_bytes([*a, *b]) as usize,
            (Self::Little, [a, b, c, d]) => u32::from_le_bytes([*a, *b, *c, *d]) as usize,
            (Self::Big, [a, b, c, d]) => u32::from_be_bytes([*a, *b, *c, *d]) as usize,
            _ => unreachable!(),
        }
    }
}

struct Field<'a> {
    bytes: &'a [u8],
    width: usize,
}

fn directory(b: &[u8], order: Order) -> Result<BTreeMap<usize, Field<'_>>> {
    let off = order.value(slice(b, 4, 4)?);
    let count = order.value(slice(b, off, 2)?);
    let entries = slice(b, off + 2, count * 12)?;
    if order.value(slice(b, off + 2 + entries.len(), 4)?) != 0 {
        return Err(unsupported("multi-page TIFF"));
    }
    let mut fields = BTreeMap::new();
    for entry in entries.as_chunks::<12>().0 {
        let id = order.value(&entry[..2]);
        if !matches!(
            id,
            256 | 257 | 258 | 259 | 262 | 266 | 273 | 274 | 277 | 278 | 279 | 284 | 317 | 338 | 339
        ) {
            continue;
        }
        let width = match order.value(&entry[2..4]) {
            3 => 2,
            4 => 4,
            ty => return Err(unsupported(format!("TIFF tag {id} has field type {ty}"))),
        };
        let len = order.value(&entry[4..8]) * width;
        let bytes = if len <= 4 {
            &entry[8..8 + len]
        } else {
            slice(b, order.value(&entry[8..]), len)?
        };
        if len == 0 || fields.insert(id, Field { bytes, width }).is_some() {
            return Err(error(format!("empty or duplicate TIFF tag {id}")));
        }
    }
    Ok(fields)
}

fn packbits(src: &[u8], out: &mut Vec<u8>, expected: usize) -> Result<()> {
    let mut i = 0;
    while i < src.len() {
        let code = src[i] as usize;
        i += 1;
        if code == 128 {
            continue;
        }
        let count = if code < 128 { code + 1 } else { 257 - code };
        if out.len() + count > expected {
            return Err(error("TIFF PackBits span exceeds strip"));
        }
        if code < 128 {
            out.extend_from_slice(slice(src, i, count)?);
            i += count;
        } else {
            out.resize(out.len() + count, slice(src, i, 1)?[0]);
            i += 1;
        }
    }
    Ok(())
}

// TIFF LZW is MSB-first, with early width changes. Each dictionary entry is
// a previous output phrase plus the first byte of its successor. The adjacent
// phrase boundaries let us reference the strip itself instead of copying strings.
fn lzw(src: &[u8], out: &mut Vec<u8>, expected: usize, starts: &mut [usize]) -> Result<()> {
    let (mut input, mut bits, mut acc) = (0, 0, 0u32);
    let (mut width, mut next, mut previous) = (9, 258, None);
    loop {
        while bits < width {
            acc = acc << 8 | u32::from(slice(src, input, 1)?[0]);
            input += 1;
            bits += 8;
        }
        bits -= width;
        let code = (acc >> bits) as usize & ((1 << width) - 1);
        if code == 256 {
            (width, next, previous) = (9, 258, None);
            continue;
        }
        if code == 257 {
            if input != src.len() {
                return Err(error("trailing TIFF LZW data"));
            }
            return Ok(());
        }
        let pos = out.len();
        if let Some(last) = previous
            && next < 4096
        {
            starts[next] = last;
            starts[next + 1] = pos;
            next += 1;
            if width < 12 && next == (1 << width) - 1 {
                width += 1;
            }
        }
        if code >= next || pos == expected {
            return Err(error("invalid TIFF LZW code or strip length"));
        }
        if code < 256 {
            out.push(code as u8);
        } else {
            let start = starts[code];
            let end = starts[code + 1];
            if end - start >= expected - pos {
                return Err(error("TIFF LZW phrase exceeds strip"));
            }
            out.extend_from_within(start..end);
            out.push(out[end]);
        }
        previous = Some(pos);
    }
}

pub(super) fn decode(b: &[u8]) -> Result<Image> {
    let order = match slice(b, 0, 4)? {
        b"II*\0" => Order::Little,
        b"MM\0*" => Order::Big,
        _ => return Err(unsupported("expected classic TIFF")),
    };
    let fields = directory(b, order)?;
    let get = |id, default| -> Result<usize> {
        let Some(field) = fields.get(&id) else {
            return Ok(default);
        };
        if field.bytes.len() != field.width {
            return Err(error(format!("expected one value for TIFF tag {id}")));
        }
        Ok(order.value(field.bytes))
    };
    let (cols, rows, n) = (get(256, 0)?, get(257, 0)?, get(277, 1)?);
    let scan = Scan::new(cols as u32, rows as u32, get(274, 1)?)?;
    let photo = get(262, usize::MAX)?;
    if !matches!((n, photo), (1, 0 | 1) | (3 | 4, 2))
        || get(338, 0)? != (if n == 4 { 2 } else { 0 })
        || get(266, 1)? != 1
    {
        return Err(unsupported("TIFF expects MSB-first R/RGB/straight RGBA"));
    }
    let uniform = |id| -> Result<usize> {
        let Some(field) = fields.get(&id) else {
            return Ok(1);
        };
        let mut items = field.bytes.chunks_exact(field.width);
        if items.len() != n && items.len() != 1 {
            return Err(error(format!("wrong TIFF tag {id} sample count")));
        }
        let first = items.next().unwrap();
        if items.any(|v| v != first) {
            return Err(unsupported(format!("mixed TIFF samples for tag {id}")));
        }
        Ok(order.value(first))
    };
    let kind = match (uniform(258)?, uniform(339)?) {
        (8, 1) => Unorm8,
        (16, 1) => Unorm16,
        (16, 3) => Float16,
        (32, 3) => Float32,
        _ => return Err(unsupported("TIFF sample")),
    };
    let predictor = get(317, 1)?;
    let float = matches!(kind, Float16 | Float32);
    if float && photo == 0 || !matches!((predictor, float), (1, _) | (2, false) | (3, true)) {
        return Err(unsupported(
            "TIFF sample, predictor or photometric combination",
        ));
    }
    let planes = match get(284, 1)? {
        1 => 1,
        2 => n,
        _ => return Err(unsupported("TIFF planar configuration")),
    };
    let channels = n / planes;
    let width = kind.bytes();
    let row = cols * width * channels;
    let strip_rows = get(278, rows)?;
    if strip_rows == 0 {
        return Err(error("zero TIFF rows per strip"));
    }
    let per_plane = rows.div_ceil(strip_rows);
    let strips = |id| {
        let field = fields
            .get(&id)
            .ok_or_else(|| error(format!("missing TIFF strip tag {id}")))?;
        let items = field.bytes.chunks_exact(field.width);
        if items.len() != planes * per_plane {
            return Err(error(format!("wrong TIFF strip count for tag {id}")));
        }
        Ok(items.map(move |item| order.value(item)))
    };
    let offsets = strips(273)?;
    let counts = strips(279)?;
    let compression = get(259, 1)?;
    let mut inflater = match compression {
        1 | 5 | 32773 => None,
        8 | 32946 => Some(Decompress::new(true)),
        _ => return Err(unsupported(format!("TIFF compression {compression}"))),
    };
    let mut starts = if compression == 5 {
        vec![0; 4097]
    } else {
        vec![]
    };
    let mut scratch = if compression == 1 {
        Vec::new()
    } else {
        Vec::with_capacity(strip_rows.min(rows) * row + 1)
    };
    let mut pixels = vec![[0, 0, 0, kind.one()]; cols * rows];
    for (index, (off, len)) in offsets.zip(counts).enumerate() {
        let first = (index % per_plane) * strip_rows;
        let plane = index / per_plane;
        let expected = (rows - first).min(strip_rows) * row;
        let src = slice(b, off, len)?;
        let data = match compression {
            1 => src,
            5 | 32773 => {
                scratch.clear();
                if compression == 5 {
                    lzw(src, &mut scratch, expected, &mut starts)?;
                } else {
                    packbits(src, &mut scratch, expected)?;
                }
                scratch.as_slice()
            }
            _ => {
                let z = inflater.as_mut().unwrap();
                if index > 0 {
                    z.reset(true);
                }
                // One spare byte lets the inflater verify the zlib trailer and
                // distinguishes exact output from an oversized stream.
                scratch.resize(expected + 1, 0);
                let status = z
                    .decompress(src, &mut scratch, FlushDecompress::Finish)
                    .map_err(|e| error(format!("TIFF Deflate strip {index}: {e}")))?;
                if status != Status::StreamEnd || z.total_in() as usize != src.len() {
                    return Err(error(format!("invalid TIFF Deflate strip {index}")));
                }
                &scratch[..z.total_out() as usize]
            }
        };
        if data.len() != expected {
            return Err(error(format!("wrong decoded length of TIFF strip {index}")));
        }
        for (y, line) in data.chunks_exact(row).enumerate() {
            if predictor == 3 {
                // Float differencing runs across the byte planes, most significant
                // byte first regardless of the byte order of the TIFF directory.
                let mut prev = [0u8; 4];
                for (byte, part) in line.chunks_exact(cols * channels).enumerate() {
                    for (x, raw) in part.chunks_exact(channels).enumerate() {
                        let p = &mut pixels[scan.at(x, first + y)];
                        for (c, &delta) in raw.iter().enumerate() {
                            prev[c] = prev[c].wrapping_add(delta);
                            let v = &mut p[plane + c];
                            *v = (if byte == 0 { 0 } else { *v << 8 }) | u32::from(prev[c]);
                        }
                    }
                }
            } else {
                let mut prev = [0; 4];
                for (x, raw) in line.chunks_exact(width * channels).enumerate() {
                    let p = &mut pixels[scan.at(x, first + y)];
                    for (c, bytes) in raw.chunks_exact(width).enumerate() {
                        let mut v = order.value(bytes) as u32;
                        if predictor == 2 {
                            v = (v + prev[c]) & kind.one();
                            prev[c] = v;
                        }
                        p[plane + c] = if photo == 0 { kind.one() - v } else { v };
                    }
                }
            }
        }
    }
    Ok(Image {
        w: scan.w,
        h: scan.h,
        n,
        kind,
        origin: [0; 2],
        pixels,
    })
}
