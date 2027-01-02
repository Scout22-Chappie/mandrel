use super::*;

pub(super) fn decode(b: &[u8]) -> Result<Image> {
    let header = slice(b, 0, 18)?;
    if header[17] & 0xc0 != 0 {
        return Err(unsupported("interleaved TGA"));
    }
    let w = u32::from(u16at(header, 12)?);
    let h = u32::from(u16at(header, 14)?);
    let size = dimensions(w, h)?;
    let mut off = 18 + header[0] as usize;
    let depth = header[16] as usize / 8;
    let first = u16at(header, 3)? as usize;
    let (n, palette) = match (header[1], header[2], header[16]) {
        (0, 2 | 10, 24 | 32) | (0, 3 | 11, 8) => (depth, None),
        (1, 1 | 9, 8 | 16) if matches!(header[7], 24 | 32) => {
            let n = header[7] as usize / 8;
            let table = slice(b, off, n * u16at(header, 5)? as usize)?;
            off += table.len();
            (n, Some(table))
        }
        _ => return Err(unsupported("TGA expects R8, RGB(A)8 or indexed RGB(A)8")),
    };
    let pixel = |data: &[u8]| -> Result<[u32; 4]> {
        let v = if let Some(table) = palette {
            let index = if depth == 1 {
                data[0] as usize
            } else {
                u16::from_le_bytes([data[0], data[1]]) as usize
            };
            let pos = index
                .checked_sub(first)
                .ok_or_else(|| error("TGA index before color map"))?;
            slice(table, pos * n, n)?
        } else {
            data
        };
        Ok(if n == 1 {
            [v[0] as u32, 0, 0, 255]
        } else {
            [
                v[2] as u32,
                v[1] as u32,
                v[0] as u32,
                v.get(3).copied().unwrap_or(255) as u32,
            ]
        })
    };
    let mut pixels = Vec::with_capacity(size);
    while pixels.len() < size {
        let (len, repeat) = if header[2] & 8 != 0 {
            let code = slice(b, off, 1)?[0];
            off += 1;
            ((code & 127) as usize + 1, code & 128 != 0)
        } else {
            (size, false)
        };
        let end = pixels.len() + len;
        if end > size {
            return Err(error("TGA packet exceeds image"));
        }
        if repeat {
            pixels.resize(end, pixel(slice(b, off, depth)?)?);
            off += depth;
        } else {
            for raw in slice(b, off, len * depth)?.chunks_exact(depth) {
                pixels.push(pixel(raw)?);
            }
            off += len * depth;
        }
    }
    // File-order packets can span scanlines in older writers. Reverse in place
    // after expansion so a bottom-right image needs only one reversal.
    let bottom = header[17] & 32 == 0;
    let right = header[17] & 16 != 0;
    if bottom {
        pixels.reverse();
    }
    if bottom != right {
        for row in pixels.chunks_exact_mut(w as usize) {
            row.reverse();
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

pub(super) fn encode(img: &Image) -> Result<Vec<u8>> {
    let n = img.n;
    if img.kind != Unorm8 || !matches!(n, 1 | 3 | 4) {
        return Err(unsupported("TGA expects R8 or RGB(A)8"));
    }
    let mut out = Vec::with_capacity(18 + img.pixels.len() * n);
    out.resize(18, 0);
    out[12..14].copy_from_slice(&u16::try_from(img.w).map_err(error)?.to_le_bytes());
    out[14..16].copy_from_slice(&u16::try_from(img.h).map_err(error)?.to_le_bytes());
    out[16] = (n * 8) as u8;
    out[17] = if n == 4 { 40 } else { 32 };
    let rows = img.pixels.chunks_exact(img.w as usize);
    let equal = |pair: &[[u32; 4]]| pair[0][..n] == pair[1][..n];
    let rle = rows.clone().any(|row| row.windows(2).any(equal));
    out[2] = (if n == 1 { 3 } else { 2 }) + if rle { 8 } else { 0 };
    for mut row in rows {
        while !row.is_empty() {
            let mut count = row.len();
            let mut repeat = false;
            if rle {
                // TGA 2.0 packets contain 1..=128 pixels, within a single row.
                count = count.min(128);
                repeat = count > 1 && equal(row);
                if repeat {
                    count = 1 + row[..count].windows(2).take_while(|p| equal(p)).count();
                } else if let Some(i) = row.windows(2).take(count).position(equal) {
                    count = i;
                }
                out.push((count - 1) as u8 | if repeat { 128 } else { 0 });
            }
            for p in &row[..if repeat { 1 } else { count }] {
                write_bgr(&mut out, p, n);
            }
            row = &row[count..];
        }
    }
    Ok(out)
}
