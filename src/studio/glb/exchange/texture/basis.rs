//! Single 2D image and mip chain in the Basis Universal v0x13 container.
//! Layout reference: Binomial LLC, basisu_file_headers.h and basisu_basis_file.cpp
//! (Apache-2.0, https://github.com/BinomialLLC/basis_universal).
use super::*;

mod lz;
#[cfg(test)]
mod tests;
mod uastc;

pub(super) fn encode(px: &[[u32; 4]; 16]) -> [u8; 16] {
    uastc::encode(px)
}

pub(super) fn decode(data: &[u8]) -> Result<[[u32; 4]; 16]> {
    uastc::decode(data, false)
}

pub(super) fn decode_srgb(data: &[u8]) -> Result<[[u32; 4]; 16]> {
    uastc::decode(data, true)
}

const HEADER: usize = 77;
const DESC: usize = 23;

fn short(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap())
}

fn triple(b: &[u8], at: usize) -> usize {
    usize::from(short(b, at)) | (usize::from(b[at + 2]) << 16)
}

fn word(b: &[u8], at: usize) -> usize {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize
}

// CRC-16/GENIBUS: non-reflected CCITT, initial and final XOR both 0xffff.
fn crc_update(mut crc: u16, data: &[u8]) -> u16 {
    const TABLE: [u16; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut c = (i as u16) << 8;
            let mut j = 0;
            while j < 8 {
                c = (c << 1) ^ if c & 0x8000 != 0 { 0x1021 } else { 0 };
                j += 1;
            }
            table[i] = c;
            i += 1;
        }
        table
    };
    for &x in data {
        crc = (crc << 8) ^ TABLE[usize::from((crc >> 8) as u8 ^ x)];
    }
    crc
}

pub(super) fn crc16(data: &[u8]) -> u16 {
    !crc_update(0xffff, data)
}

fn blank(w: u32, h: u32, alpha: bool) -> Result<Image> {
    Ok(Image {
        w,
        h,
        n: if alpha { 4 } else { 3 },
        kind: Unorm8,
        pixels: vec![[0, 0, 0, 255]; dimensions(w, h)?],
        origin: [0; 2],
    })
}

// KTX2 BasisLZ global data; level offsets are relative to each mip, not the file.
pub(super) fn read_lz(sgd: &[u8], levels: &[&[u8]], w: u32, h: u32) -> Result<Vec<Image>> {
    if levels.is_empty() || w.min(h) == 0 || levels.len() > w.max(h).ilog2() as usize + 1 {
        return Err(error("invalid BasisLZ mip count"));
    }
    let desc = slice(sgd, 20, 20 * levels.len())?;
    let start = 20 + desc.len();
    let selectors = start + word(sgd, 4);
    let tables = selectors + word(sgd, 8);
    if word(sgd, 16) != 0 || tables + word(sgd, 12) != sgd.len() {
        return Err(error("invalid BasisLZ global data lengths"));
    }
    let book = lz::Codebook::read(
        short(sgd, 0),
        short(sgd, 2),
        &sgd[start..selectors],
        &sgd[selectors..tables],
        &sgd[tables..],
    )?;
    let alpha = word(desc, 16) != 0;
    let mut images = Vec::with_capacity(levels.len());
    for (mip, (d, &level)) in desc.as_chunks::<20>().0.iter().zip(levels).enumerate() {
        if word(d, 0) != 0 {
            return Err(unsupported("BasisLZ image flags (video)"));
        }
        let (rgb_at, rgb_len) = (word(d, 4), word(d, 8));
        let (a_at, a_len) = (word(d, 12), word(d, 16));
        if rgb_len == 0
            || alpha != (a_len != 0)
            || (!alpha && a_at != 0)
            || (alpha && a_at < rgb_at + rgb_len && rgb_at < a_at + a_len)
        {
            return Err(error(format!("invalid BasisLZ slices at mip {mip}")));
        }
        let mut img = blank((w >> mip).max(1), (h >> mip).max(1), alpha)?;
        book.unpack(slice(level, rgb_at, rgb_len)?, &mut img, false, None)?;
        if alpha {
            book.unpack(slice(level, a_at, a_len)?, &mut img, true, None)?;
        }
        images.push(img);
    }
    Ok(images)
}

pub(super) fn read_images(b: &[u8]) -> Result<Vec<Image>> {
    if b.len() < HEADER || !b.starts_with(b"sB") {
        return Err(error("invalid Basis header"));
    }
    if short(b, 2) != 0x13 || usize::from(short(b, 4)) != HEADER {
        return Err(unsupported("Basis version or header size"));
    }
    if crc16(&b[8..HEADER]) != short(b, 6)
        || word(b, 8) != b.len() - HEADER
        || crc16(&b[HEADER..]) != short(b, 12)
    {
        return Err(error("Basis size or checksum mismatch"));
    }
    let flags = short(b, 21);
    if triple(b, 17) != 1 || b[23] != 0 || flags & !0x17 != 0 || b[20] > 1 {
        return Err(unsupported(
            "Basis requires a single 2D UASTC LDR or local ETC1S image",
        ));
    }
    let etc = b[20] == 0;
    let alpha = flags & 4 != 0;
    let stride = if etc && alpha { 2 } else { 1 };
    let count = triple(b, 14);
    let offset = word(b, 65);
    if etc != (flags & 1 != 0) || offset < HEADER || count == 0 || !count.is_multiple_of(stride) {
        return Err(error("invalid Basis flags or slice table"));
    }
    let (meta, len) = (word(b, 69), word(b, 73));
    if len != 0 {
        if meta < HEADER || len < 8 || meta + len > offset {
            return Err(error("invalid Basis metadata extent"));
        }
        let kv = slice(b, meta, len)?;
        if short(kv, 0) != 0x564b || short(kv, 6) != crc16(&kv[8..]) {
            return Err(error("invalid Basis metadata signature or checksum"));
        }
    }
    let desc = slice(b, offset, count * DESC)?;
    let w = u32::from(short(desc, 5));
    let h = u32::from(short(desc, 7));
    if w.min(h) == 0 || count / stride > w.max(h).ilog2() as usize + 1 {
        return Err(error("invalid Basis dimensions or mip count"));
    }
    let mut end = offset + desc.len();
    let book = if etc {
        let mut section = |at, len| {
            if at < end {
                return Err(error("overlapping Basis codebook sections"));
            }
            end = at + len;
            slice(b, at, len)
        };
        Some(lz::Codebook::read(
            short(b, 39),
            short(b, 48),
            section(word(b, 41), triple(b, 45))?,
            section(word(b, 50), triple(b, 54))?,
            section(word(b, 57), word(b, 61))?,
        )?)
    } else {
        None
    };
    let mut images = Vec::with_capacity(count / stride);
    for (mip, group) in desc.chunks_exact(stride * DESC).enumerate() {
        let (mw, mh) = ((w >> mip).max(1), (h >> mip).max(1));
        let mut img = blank(mw, mh, alpha)?;
        let (nx, ny) = (mw.div_ceil(4), mh.div_ceil(4));
        for (plane, d) in group.as_chunks::<DESC>().0.iter().enumerate() {
            let (at, len) = (word(d, 13), word(d, 17));
            if triple(d, 0) != 0
                || usize::from(d[3]) != mip
                || d[4] & !3 != 0
                || (etc && usize::from(d[4] & 1) != plane)
                || (!alpha && d[4] & 1 != 0)
                || [5, 7, 9, 11].map(|i| u32::from(short(d, i))) != [mw, mh, nx, ny]
                || at < end
                || len == 0
            {
                return Err(error(format!(
                    "invalid Basis descriptor at mip {mip}, plane {plane}"
                )));
            }
            let data = slice(b, at, len)?;
            end = at + len;
            let crc = short(d, 21);
            if let Some(book) = &book {
                book.unpack(data, &mut img, plane != 0, Some(crc))?;
            } else {
                if len != (nx * ny) as usize * 16 || crc16(data) != crc {
                    return Err(error(format!("invalid UASTC slice at mip {mip}")));
                }
                for (i, bytes) in data.as_chunks::<16>().0.iter().enumerate() {
                    let x = i as u32 % nx * 4;
                    let y = i as u32 / nx * 4;
                    let block = uastc::decode(bytes, flags & 16 != 0)?;
                    let cols = (mw - x).min(4) as usize;
                    for j in 0..(mh - y).min(4) {
                        let to = ((y + j) * mw + x) as usize;
                        let from = j as usize * 4;
                        img.pixels[to..to + cols].copy_from_slice(&block[from..from + cols]);
                    }
                }
            }
        }
        images.push(img);
    }
    Ok(images)
}

fn store(b: &mut [u8], at: usize, v: usize, n: usize) {
    debug_assert!(v < 1usize << (8 * n));
    b[at..at + n].copy_from_slice(&v.to_le_bytes()[..n]);
}

pub(super) fn write_images(images: &[Image], srgb: bool) -> Result<Vec<u8>> {
    write_file(images, None, srgb)
}

pub(super) fn write_etc1s(images: &[Image], data: &etc1s::Encoded, srgb: bool) -> Result<Vec<u8>> {
    write_file(images, Some(data), srgb)
}

fn write_file(images: &[Image], etc: Option<&etc1s::Encoded>, srgb: bool) -> Result<Vec<u8>> {
    let base = &images[0];
    if base.w > 65535 || base.h > 65535 {
        return Err(unsupported("Basis image axes must be <= 65535"));
    }
    let alpha = base.n == 4;
    let stride = if etc.is_some() && alpha { 2 } else { 1 };
    let count = images.len() * stride;
    let mut b = vec![0; HEADER + count * DESC];
    b[..4].copy_from_slice(b"sB\x13\0");
    store(&mut b, 4, HEADER, 2);
    store(&mut b, 14, count, 3);
    b[17] = 1;
    b[20] = u8::from(etc.is_none());
    b[21] = u8::from(etc.is_some()) | u8::from(alpha) << 2 | u8::from(srgb) << 4;
    store(&mut b, 65, HEADER, 4);
    if let Some(data) = etc {
        store(&mut b, 39, data.endpoint_count.into(), 2);
        store(&mut b, 48, data.selector_count.into(), 2);
        for (at, buf, size) in [
            (41, &data.endpoints, 3),
            (50, &data.selectors, 3),
            (57, &data.tables, 4),
        ] {
            let pos = b.len();
            store(&mut b, at, pos, 4);
            store(&mut b, at + 4, buf.len(), size);
            b.extend_from_slice(buf);
        }
    }
    for (i, img) in images.iter().enumerate() {
        let (nx, ny) = (img.w.div_ceil(4), img.h.div_ceil(4));
        for plane in 0..stride {
            let index = i * stride + plane;
            let pos = b.len();
            let crc = if let Some(data) = etc {
                b.extend_from_slice(&data.slices[index]);
                data.slice_crc[index]
            } else {
                b.reserve((nx * ny) as usize * 16);
                for y in (0..img.h).step_by(4) {
                    for x in (0..img.w).step_by(4) {
                        b.extend_from_slice(&encode(&gpu_file::tile(img, x, y)));
                    }
                }
                crc16(&b[pos..])
            };
            let size = b.len() - pos;
            let d = &mut b[HEADER + DESC * index..];
            d[3] = i as u8;
            d[4] = u8::from(alpha && (etc.is_none() || plane == 1));
            for (j, value) in [img.w, img.h, nx, ny].into_iter().enumerate() {
                store(d, 5 + 2 * j, value as usize, 2);
            }
            store(d, 13, pos, 4);
            store(d, 17, size, 4);
            store(d, 21, crc.into(), 2);
        }
    }
    let size = b.len() - HEADER;
    store(&mut b, 8, size, 4);
    let data_crc = crc16(&b[HEADER..]);
    store(&mut b, 12, data_crc.into(), 2);
    let header_crc = crc16(&b[8..HEADER]);
    store(&mut b, 6, header_crc.into(), 2);
    Ok(b)
}
