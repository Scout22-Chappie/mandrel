use super::*;

const MASKS: [u32; 4] = [0xff0000, 0xff00, 0xff, 0xff000000];

pub(super) fn encode(img: &Image) -> Result<Vec<u8>> {
    let n = img.n;
    if img.kind != Unorm8 || !matches!(n, 1 | 3 | 4) {
        return Err(unsupported("BMP expects R8 or RGB(A)8"));
    }
    // BITMAPV4HEADER explicitly identifies alpha; BI_RGB's high byte is
    // otherwise treated as padding by many readers.
    let dib = if n == 4 { 108 } else { 40 };
    let offset = 14 + dib + if n == 1 { 256 * 4 } else { 0 };
    let row = img.w as usize * n;
    let stride = row.next_multiple_of(4);
    let length = stride * img.h as usize;
    let mut out = Vec::with_capacity(offset + length);
    out.resize(offset, 0);
    out[..2].copy_from_slice(b"BM");
    for (i, v) in [
        (2, (offset + length) as u32),
        (10, offset as u32),
        (14, dib as u32),
        (18, img.w),
        (22, img.h),
        (26, 1 | (n as u32 * 8) << 16),
        (34, length as u32),
    ] {
        out[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    if n == 4 {
        out[30] = 3;
        for (mask, v) in out[54..70].as_chunks_mut::<4>().0.iter_mut().zip(MASKS) {
            *mask = v.to_le_bytes();
        }
        out[70..74].copy_from_slice(&0x73524742u32.to_le_bytes()); // LCS_sRGB
    } else if n == 1 {
        for (i, entry) in out[54..].as_chunks_mut::<4>().0.iter_mut().enumerate() {
            entry[..3].fill(i as u8);
        }
    }
    for src in img.pixels.chunks_exact(img.w as usize).rev() {
        for p in src {
            write_bgr(&mut out, p, n);
        }
        out.resize(out.len() + stride - row, 0);
    }
    Ok(out)
}

pub(super) fn decode(b: &[u8]) -> Result<Image> {
    if !b.starts_with(b"BM") || u16at(b, 26)? != 1 {
        return Err(error("BMP signature or plane count"));
    }
    let dib = word(b, 14)?;
    if !matches!(dib, 40 | 52 | 56 | 108 | 124) {
        return Err(unsupported(format!("BMP DIB header length {dib}")));
    }
    let offset = word(b, 10)?;
    if offset < 14 + dib {
        return Err(error("BMP pixel offset overlaps header"));
    }
    let w = word(b, 18)? as u32;
    let height = word(b, 22)? as i32;
    let h = height.unsigned_abs();
    let size = dimensions(w, h)?;
    let bits = u16at(b, 28)?;
    let compression = word(b, 30)?;
    let mut order = [2, 1, 0, 3];
    let mut palette = &[][..];
    let n = match (bits, compression) {
        (8, 0) => {
            let entries = match word(b, 46)? {
                0 => 256,
                n @ 1..=256 => n,
                _ => return Err(error("BMP palette size")),
            };
            if 14 + dib + 4 * entries > offset {
                return Err(error("BMP palette overlaps pixels"));
            }
            palette = slice(b, 14 + dib, 4 * entries)?;
            if palette
                .as_chunks::<4>()
                .0
                .iter()
                .all(|v| v[0] == v[1] && v[0] == v[2])
            {
                1
            } else {
                3
            }
        }
        (24, 0) => 3,
        // Preserve the fourth byte from legacy BGRA files as stored.
        (32, 0) => 4,
        (32, 3 | 6) => {
            let alpha = dib >= 56 || dib == 40 && (compression == 6 || offset == 70);
            let mask_end = if alpha { 70 } else { 66 };
            if offset < mask_end || compression == 6 && !alpha {
                return Err(error("BMP missing bit masks"));
            }
            let n = if compression == 6 || alpha && word(b, 66)? != 0 {
                4
            } else {
                3
            };
            let mut seen = 0;
            for (c, byte) in order.iter_mut().take(n).enumerate() {
                let mask = word(b, 54 + c * 4)? as u32;
                if !MASKS.contains(&mask) || seen & mask != 0 {
                    return Err(unsupported("BMP expects disjoint 8-bit component masks"));
                }
                *byte = mask.trailing_zeros() as usize / 8;
                seen |= mask;
            }
            n
        }
        _ => {
            return Err(unsupported(format!(
                "BMP {bits} bits, compression {compression}"
            )));
        }
    };
    let depth = bits as usize / 8;
    let row = w as usize * depth;
    let stride = row.next_multiple_of(4);
    let data = slice(b, offset, stride * h as usize)?;
    let mut pixels = Vec::with_capacity(size);
    for y in 0..h as usize {
        let src = if height < 0 { y } else { h as usize - 1 - y };
        let start = src * stride;
        for raw in data[start..start + row].chunks_exact(depth) {
            let v = if depth == 1 {
                slice(palette, 4 * raw[0] as usize, 4)?
            } else {
                raw
            };
            let mut p = [0, 0, 0, 255];
            for c in 0..n {
                p[c] = v[order[c]] as u32;
            }
            pixels.push(p);
        }
    }
    Ok(Image {
        w,
        h,
        n,
        kind: Unorm8,
        origin: [0; 2],
        pixels,
    })
}
