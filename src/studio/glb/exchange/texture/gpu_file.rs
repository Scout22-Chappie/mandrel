//! 2D DX10 DDS and KTX2 level tables. BC endpoints and selectors use integer distances.
use super::*;
const MAGIC: &[u8] = b"\xABKTX 20\xBB\r\n\x1A\n";
fn rgb565(v: u16) -> [u8; 3] {
    let r = (v >> 11) as u8;
    let g = ((v >> 5) & 63) as u8;
    let b = (v & 31) as u8;
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}
fn palette(a: u16, b: u16, four: bool) -> [[u8; 3]; 4] {
    let mut p = [rgb565(a), rgb565(b), [0; 3], [0; 3]];
    for i in 0..3 {
        let (x, y) = (u16::from(p[0][i]), u16::from(p[1][i]));
        if a > b || four {
            p[2][i] = ((2 * x + y) / 3) as u8;
            p[3][i] = ((x + 2 * y) / 3) as u8
        } else {
            p[2][i] = ((x + y) / 2) as u8
        }
    }
    p
}
fn alpha(a: u8, b: u8) -> [u8; 8] {
    let mut p = [a, b, 0, 0, 0, 0, 0, 255];
    let d = if a > b { 7 } else { 5 };
    for i in 1..d {
        p[1 + i] = (((d - i) * a as usize + i * b as usize) / d) as u8
    }
    p
}
fn block(out: &mut Vec<u8>, px: &[[u32; 4]; 16], bc: u32) {
    if bc == 2 {
        for pair in px.as_chunks::<2>().0 {
            let nibble = |p: [u32; 4]| ((p[3] + 8) / 17) as u8;
            out.push(nibble(pair[0]) | nibble(pair[1]) << 4)
        }
    }
    for &c in match bc {
        3 => &[3][..],
        4 => &[0],
        5 => &[0, 1],
        _ => &[],
    } {
        let values = px.map(|p| p[c] as u8);
        let a = *values.iter().max().unwrap();
        let b = *values.iter().min().unwrap();
        let table = alpha(a, b);
        let mut bits = 0u64;
        for (i, x) in values.iter().enumerate() {
            let id = (0..8).min_by_key(|&j| x.abs_diff(table[j])).unwrap();
            bits |= (id as u64) << (3 * i)
        }
        out.extend([a, b]);
        out.extend(&bits.to_le_bytes()[..6])
    }
    if matches!(bc, 1..=3) {
        let mut endpoints = [0; 2];
        let mut best = None;
        for p in px {
            for q in px {
                let d = (0..3).map(|k| p[k].abs_diff(q[k]).pow(2)).sum::<u32>();
                if best.is_none_or(|b| d > b) {
                    best = Some(d);
                    endpoints = [p, q].map(|v| {
                        (((v[0] * 31 + 127) / 255) << 11
                            | ((v[1] * 63 + 127) / 255) << 5
                            | ((v[2] * 31 + 127) / 255)) as u16
                    })
                }
            }
        }
        endpoints.sort();
        let [b, a] = endpoints;
        let table = palette(a, b, bc != 1);
        let mut bits = 0u32;
        for (i, p) in px.iter().enumerate() {
            let j = (0..if a == b && bc == 1 { 3 } else { 4 })
                .min_by_key(|&j| {
                    (0..3)
                        .map(|c| p[c].abs_diff(u32::from(table[j][c])).pow(2))
                        .sum::<u32>()
                })
                .unwrap();
            bits |= (j as u32) << (2 * i)
        }
        out.extend(a.to_le_bytes());
        out.extend(b.to_le_bytes());
        out.extend(bits.to_le_bytes())
    }
}
fn unblock(mut bytes: &[u8], bc: u32) -> [[u32; 4]; 16] {
    let mut px = [[0, 0, 0, 255]; 16];
    if bc == 2 {
        for (i, p) in px.iter_mut().enumerate() {
            p[3] = u32::from((bytes[i / 2] >> (4 * (i % 2))) & 15) * 17;
        }
        bytes = &bytes[8..]
    }
    for &c in match bc {
        3 => &[3][..],
        4 => &[0],
        5 => &[0, 1],
        _ => &[],
    } {
        let table = alpha(bytes[0], bytes[1]);
        let mut bits = u64::from_le_bytes(bytes[..8].try_into().unwrap()) >> 16;
        for p in &mut px {
            p[c] = u32::from(table[(bits & 7) as usize]);
            bits >>= 3
        }
        bytes = &bytes[8..]
    }
    if matches!(bc, 1..=3) {
        let a = u16::from_le_bytes(bytes[..2].try_into().unwrap());
        let b = u16::from_le_bytes(bytes[2..4].try_into().unwrap());
        let table = palette(a, b, bc != 1);
        let mut bits = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        for p in &mut px {
            let id = (bits & 3) as usize;
            p[..3].copy_from_slice(&table[id].map(u32::from));
            if bc == 1 && a <= b && id == 3 {
                p[3] = 0
            }
            bits >>= 2
        }
    }
    px
}
fn block_size(bc: u32) -> usize {
    if matches!(bc, 1 | 4) { 8 } else { 16 }
}
fn size(w: u32, h: u32, k: Sample, n: usize, bc: u32) -> usize {
    if bc == 0 {
        w as usize * h as usize * k.bytes() * n
    } else {
        w.div_ceil(4) as usize * h.div_ceil(4) as usize * block_size(bc)
    }
}
pub(super) fn tile(img: &Image, x: u32, y: u32) -> [[u32; 4]; 16] {
    std::array::from_fn(|i| {
        img.pixels[((y + i as u32 / 4).min(img.h - 1) * img.w + (x + i as u32 % 4).min(img.w - 1))
            as usize]
    })
}
const UASTC: u32 = 9;
const ETC1S: u32 = 10;
fn write_level(b: &mut Vec<u8>, img: &Image, bc: u32, n: usize) -> Result<()> {
    b.reserve(size(img.w, img.h, img.kind, n, bc));
    if bc == 0 {
        for p in &img.pixels {
            for x in &p[..n] {
                b.extend(&x.to_le_bytes()[..img.kind.bytes()])
            }
        }
    } else {
        for y in (0..img.h).step_by(4) {
            for x in (0..img.w).step_by(4) {
                let px = tile(img, x, y);
                match bc {
                    UASTC => b.extend(basis::encode(&px)),
                    6..=8 => b.extend(
                        bptc::encode(&px, bc)
                            .map_err(|e| error(format!("block ({x},{y}): {}", e.message)))?,
                    ),
                    _ => block(b, &px, bc),
                }
            }
        }
    }
    Ok(())
}
fn level(bytes: &[u8], w: u32, h: u32, k: Sample, n: usize, bc: u32, srgb: bool) -> Result<Image> {
    let mut pixels = vec![[0, 0, 0, k.one()]; w as usize * h as usize];
    if bc == 0 {
        for (p, row) in pixels.iter_mut().zip(bytes.chunks_exact(n * k.bytes())) {
            for (c, v) in row.chunks_exact(k.bytes()).enumerate() {
                let mut buf = [0; 4];
                buf[..k.bytes()].copy_from_slice(v);
                p[c] = u32::from_le_bytes(buf)
            }
        }
    } else {
        for (i, chunk) in bytes.chunks_exact(block_size(bc)).enumerate() {
            let a = i as u32 % w.div_ceil(4) * 4;
            let b = i as u32 / w.div_ceil(4) * 4;
            let decoded = match bc {
                UASTC if srgb => basis::decode_srgb(chunk),
                UASTC => basis::decode(chunk),
                6..=8 => bptc::decode(chunk, bc),
                _ => Ok(unblock(chunk, bc)),
            }
            .map_err(|e| error(format!("block ({a},{b}): {}", e.message)))?;
            for (j, p) in decoded.into_iter().enumerate() {
                let x = a + j as u32 % 4;
                let y = b + j as u32 / 4;
                if x < w && y < h {
                    pixels[(y * w + x) as usize] = p
                }
            }
        }
    }
    Ok(Image {
        w,
        h,
        n,
        kind: k,
        pixels,
        origin: [0; 2],
    })
}
fn put(b: &mut [u8], i: usize, x: u32) {
    b[i..i + 4].copy_from_slice(&x.to_le_bytes())
}
const FORMATS: [(Sample, usize, u32, u32); 8] = [
    (Unorm8, 1, 61, 9),
    (Unorm8, 4, 28, 37),
    (Unorm16, 1, 56, 70),
    (Unorm16, 4, 11, 91),
    (Float16, 1, 54, 76),
    (Float16, 4, 10, 97),
    (Float32, 1, 41, 100),
    (Float32, 4, 2, 109),
];
// Block index -> DXGI/Vulkan format. Index 8 denotes signed BC6H.
const DX: [u32; 9] = [0, 71, 74, 77, 80, 83, 95, 98, 96];
const VK: [u32; 9] = [0, 131, 135, 137, 139, 141, 143, 145, 144];

pub(super) fn write_images(
    f: &str,
    images: &[Image],
    compression: Option<&str>,
    srgb: bool,
) -> Result<Vec<u8>> {
    let img = &images[0];
    let (k, w, h, m) = (img.kind, img.w, img.h, images.len() as u32);
    let opaque = || {
        img.n == 3
            || img.n == 4
                && images
                    .iter()
                    .all(|v| v.pixels.iter().all(|p| p[3] == k.one()))
    };
    let bc = match compression {
        None => 0,
        Some("zstd" | "zlib") if f == "ktx2" => 0,
        Some("bc1") if opaque() => 1,
        Some("bc2") if img.n >= 3 => 2,
        Some("bc3") if img.n >= 3 => 3,
        Some("bc4") if img.n == 1 => 4,
        Some("bc5") if img.n == 3 => 5,
        Some("bc6h") if opaque() => 6,
        Some("bc7") if img.n >= 3 => 7,
        Some("bc6h_signed") if opaque() => 8,
        Some("basis" | "uastc") if f != "dds" && img.n >= 3 => UASTC,
        Some("uastc_zstd") if f == "ktx2" && img.n >= 3 => UASTC,
        Some("etc1s") if f != "dds" && img.n >= 3 => ETC1S,
        _ => {
            return Err(unsupported(format!(
                "{compression:?} on {f} with {} channels; BC1/BC6H require opaque RGB",
                img.n
            )));
        }
    };
    if bc != 0 && k != if matches!(bc, 6 | 8) { Float16 } else { Unorm8 } {
        return Err(unsupported(
            "BC6H requires float16; other block codecs require unorm8",
        ));
    }
    if f == "basis" {
        return match bc {
            UASTC => basis::write_images(images, srgb),
            ETC1S => basis::write_etc1s(images, &etc1s::encode(images), srgb),
            _ => Err(unsupported(".basis requires UASTC or ETC1S")),
        };
    }
    let n = if img.n == 1 { 1 } else { 4 };
    let (_, _, dx, vk) = *FORMATS.iter().find(|a| a.0 == k && a.1 == n).unwrap();
    let standard_srgb =
        srgb && img.n >= 3 && k == Unorm8 && matches!(bc, 0..=3 | 7 | UASTC | ETC1S);
    if f == "dds" {
        let mut b = vec![0; 148];
        b[..4].copy_from_slice(b"DDS ");
        let flags = 0x1007 | if m > 1 { 0x20000 } else { 0 } | if bc == 0 { 8 } else { 0x80000 };
        let pitch = if bc == 0 {
            w * n as u32 * k.bytes() as u32
        } else {
            size(w, h, k, n, bc) as u32
        };
        for (i, v) in [
            (4, 124),
            (8, flags),
            (12, h),
            (16, w),
            (20, pitch),
            (28, m),
            (76, 32),
            (80, 4),
            (84, 0x30315844),
            (108, if m > 1 { 0x401008 } else { 4096 }),
            (
                128,
                (if bc == 0 { dx } else { DX[bc as usize] }) + u32::from(standard_srgb),
            ),
            (132, 3),
            (140, 1),
        ] {
            put(&mut b, i, v)
        }
        for image in images {
            write_level(&mut b, image, bc, n)?
        }
        return Ok(b);
    }
    let scheme = match compression {
        Some("etc1s") => 1,
        Some("zstd" | "uastc_zstd") => 2,
        Some("zlib") => 3,
        _ => 0,
    };
    let code = match bc {
        0 => vk + if standard_srgb { 6 } else { 0 },
        UASTC | ETC1S => 0,
        _ => VK[bc as usize] + u32::from(standard_srgb),
    };
    let alpha = img.n == 4;
    let d = 80 + 24 * images.len();
    let samples = match bc {
        0 => n,
        2 | 3 | 5 => 2,
        ETC1S if alpha => 2,
        _ => 1,
    };
    let len = 28 + 16 * samples;
    let mut b = vec![0; d + len];
    b[..12].copy_from_slice(MAGIC);
    let unit = if bc == 0 { k.bytes() as u32 } else { 1 };
    let plane = match bc {
        0 => unit * n as u32,
        ETC1S if alpha => 0x808,
        ETC1S => 8,
        _ => block_size(bc) as u32,
    };
    let transfer = if standard_srgb { 2 } else { 1 };
    for (i, v) in [
        (12, code),
        (16, unit),
        (20, w),
        (24, h),
        (36, 1),
        (40, m),
        (44, scheme),
        (48, d as u32),
        (52, len as u32),
        (d, len as u32),
        (d + 8, 2 | ((len as u32 - 4) << 16)),
        (d + 12, model(bc) | 0x100 | (transfer << 16)),
        (d + 16, if bc == 0 { 0 } else { 0x303 }),
        (d + 20, plane),
    ] {
        put(&mut b, i, v)
    }
    for i in 0..samples {
        let at = d + 28 + 16 * i;
        let mut channel = match bc {
            0 if i == 3 => 15,
            0 | 5 => i as u32,
            2 | 3 if i == 0 => 15,
            UASTC if alpha => 3,
            ETC1S if i == 1 => 15,
            _ => 0,
        };
        let bits = match bc {
            0 => unit * 8,
            6..=9 => 128,
            _ => 64,
        };
        let real = matches!(k, Float16 | Float32);
        if real {
            channel |= if bc == 6 { 128 } else { 192 };
        }
        if standard_srgb && channel == 15 {
            channel |= 16;
        }
        put(
            &mut b,
            at,
            (i as u32 * bits) | ((bits - 1) << 16) | (channel << 24),
        );
        put(&mut b, at + 8, if real && bc != 6 { 0xbf800000 } else { 0 });
        put(
            &mut b,
            at + 12,
            if real {
                0x3f800000
            } else if bc == 0 {
                k.one()
            } else {
                u32::MAX
            },
        );
    }
    let mut slices = vec![];
    if bc == ETC1S {
        let data = etc1s::encode(images);
        b.resize(b.len().next_multiple_of(8), 0);
        let start = b.len();
        b.extend(data.endpoint_count.to_le_bytes());
        b.extend(data.selector_count.to_le_bytes());
        for l in [
            data.endpoints.len(),
            data.selectors.len(),
            data.tables.len(),
            0,
        ] {
            b.extend((l as u32).to_le_bytes());
        }
        for pair in data.slices.chunks(samples) {
            let rgb = pair[0].len() as u32;
            for value in [
                0,
                0,
                rgb,
                if alpha { rgb } else { 0 },
                if alpha { pair[1].len() as u32 } else { 0 },
            ] {
                b.extend(value.to_le_bytes());
            }
        }
        b.extend(data.endpoints);
        b.extend(data.selectors);
        b.extend(data.tables);
        let length = b.len() - start;
        put(&mut b, 64, start as u32);
        put(&mut b, 72, length as u32);
        slices = data.slices;
    }
    for (j, image) in images.iter().enumerate().rev() {
        if scheme == 0 {
            b.resize(b.len().next_multiple_of(plane.max(4) as usize), 0);
        }
        let off = b.len();
        let raw_len = match scheme {
            0 => {
                write_level(&mut b, image, bc, n)?;
                b.len() - off
            }
            1 => {
                for data in &slices[j * samples..(j + 1) * samples] {
                    b.extend_from_slice(data);
                }
                0
            }
            _ => {
                let mut raw = vec![];
                write_level(&mut raw, image, bc, n)?;
                if scheme == 2 {
                    use ruzstd::encoding::{CompressionLevel, compress};
                    compress(raw.as_slice(), &mut b, CompressionLevel::Fastest);
                } else {
                    use std::io::Write;
                    let mut z =
                        flate2::write::ZlibEncoder::new(&mut b, flate2::Compression::fast());
                    z.write_all(&raw).map_err(error)?;
                    z.finish().map_err(error)?;
                }
                raw.len()
            }
        };
        for (i, x) in [off, b.len() - off, raw_len].into_iter().enumerate() {
            put(&mut b, 80 + 24 * j + 8 * i, x as u32)
        }
    }
    Ok(b)
}
fn model(bc: u32) -> u32 {
    match bc {
        0 => 1,
        8 => 133,
        UASTC => 166,
        ETC1S => 163,
        _ => 127 + bc,
    }
}
fn small64(b: &[u8], i: usize) -> Result<usize> {
    if word(b, i + 4)? != 0 {
        return Err(unsupported("KTX2 offset or length exceeds 32 bits"));
    }
    word(b, i)
}
fn inflate(data: &[u8], scheme: usize, len: usize) -> Result<Vec<u8>> {
    let mut out = vec![0; len];
    let valid = if scheme == 2 {
        let mut z = ruzstd::decoding::FrameDecoder::new();
        z.set_max_window_size(268435456);
        z.decode_all(data, &mut out).map_err(error)? == len
            && z.bytes_read_from_source() == data.len() as u64
            && z.get_checksum_from_data()
                .is_none_or(|c| Some(c) == z.get_calculated_checksum())
    } else {
        let mut z = flate2::Decompress::new(true);
        z.decompress(data, &mut out, flate2::FlushDecompress::Finish)
            .map_err(error)?
            == flate2::Status::StreamEnd
            && z.total_in() == data.len() as u64
            && z.total_out() == len as u64
    };
    if !valid {
        return Err(error("KTX2 supercompression length or checksum mismatch"));
    }
    Ok(out)
}
pub(super) fn read_images(f: &str, b: &[u8]) -> Result<Vec<Image>> {
    let dds = f == "dds";
    let (w, h, m, mut code) = if dds {
        if !b.starts_with(b"DDS ") || word(b, 4)? != 124 || word(b, 76)? != 32 || word(b, 112)? != 0
        {
            return Err(unsupported("expected single 2D DDS"));
        }
        (
            word(b, 16)?,
            word(b, 12)?,
            word(b, 28)?.max(1),
            word(b, 84)? as u32,
        )
    } else {
        if !b.starts_with(MAGIC) || word(b, 28)? != 0 || word(b, 32)? != 0 || word(b, 36)? != 1 {
            return Err(unsupported("expected single 2D KTX2"));
        }
        (
            word(b, 20)?,
            word(b, 24)?,
            word(b, 40)?.max(1),
            word(b, 12)? as u32,
        )
    };
    dimensions(w as u32, h as u32)?;
    if m > w.max(h).ilog2() as usize + 1 {
        return Err(error("too many levels"));
    }
    let mut off = 128;
    let mut scheme = 0;
    let mut srgb = false;
    let mut sgd = &[][..];
    let mut descriptor = &[][..];
    let bc = if dds {
        if code == 0x30315844 {
            if word(b, 132)? != 3 || word(b, 136)? != 0 || word(b, 140)? != 1 {
                return Err(unsupported("DDS must be a single 2D surface"));
            }
            code = word(b, 128)? as u32;
            off = 148;
            if matches!(code, 29 | 72 | 75 | 78 | 99) {
                code -= 1;
            }
            DX.iter().position(|&x| x == code).unwrap_or(0) as u32
        } else {
            match &code.to_le_bytes() {
                b"DXT1" => 1,
                b"DXT3" => 2,
                b"DXT5" => 3,
                b"ATI1" | b"BC4U" => 4,
                b"ATI2" | b"BC5U" => 5,
                _ => return Err(unsupported("DDS FourCC")),
            }
        }
    } else {
        scheme = word(b, 44)?;
        if scheme > 3 {
            return Err(unsupported(format!("KTX2 scheme {scheme}")));
        }
        let d = word(b, 48)?;
        let len = word(b, 52)?;
        descriptor = slice(b, d, len)?;
        if d != 80 + 24 * m
            || len < 44
            || word(descriptor, 0)? != len
            || word(descriptor, 4)? != 0
            || !(40..=len - 4).contains(&(word(descriptor, 8)? >> 16))
        {
            return Err(error("invalid KTX2 data format descriptor"));
        }
        srgb = descriptor[14] == 2;
        if descriptor[15] != 0 {
            return Err(unsupported("KTX2 premultiplied alpha or unknown flags"));
        }
        let kv = word(b, 56)?;
        let kl = word(b, 60)?;
        off = d + len;
        if kl != 0 {
            if kv != off {
                return Err(error("invalid KTX2 metadata offset"));
            }
            slice(b, kv, kl)?;
            off += kl;
        }
        let start = small64(b, 64)?;
        let length = small64(b, 72)?;
        if scheme == 1 {
            if start != off.next_multiple_of(8) || length < 20 + 20 * m || code != 0 {
                return Err(error("invalid BasisLZ global data"));
            }
            sgd = slice(b, start, length)?;
            off = start + length;
        } else if start != 0 || length != 0 {
            return Err(error("unexpected KTX2 global data"));
        }
        let block = match code {
            0 if scheme == 1 => ETC1S,
            0 if descriptor[12] == 166 => UASTC,
            0 => {
                return Err(unsupported(
                    "KTX2 undefined format without Basis descriptor",
                ));
            }
            43 => {
                code = 37;
                0
            }
            131..=134 => 1,
            135 | 136 => 2,
            137 | 138 => 3,
            139 => 4,
            141 => 5,
            143 => 6,
            144 => 8,
            145 | 146 => 7,
            _ => 0,
        };
        if descriptor[12] as u32 != model(block)
            || word(descriptor, 16)? != if block == 0 { 0 } else { 0x303 }
        {
            return Err(error("KTX2 model or texel block mismatch"));
        }
        if block == UASTC && !matches!(descriptor[31] & 15, 0 | 3..=6) {
            return Err(unsupported("KTX2 UASTC channel layout"));
        }
        if block == ETC1S {
            let alpha = word(sgd, 36)? != 0;
            if !matches!(descriptor[31] & 15, 0 | 3)
                || alpha && (len < 60 || !matches!(descriptor[47] & 15, 4 | 15))
                || !alpha && len != 44
            {
                return Err(error("KTX2 ETC1S descriptor disagrees with slices"));
            }
        }
        block
    };
    let (k, n) = match bc {
        0 => {
            let a = FORMATS
                .iter()
                .find(|a| (if dds { a.2 } else { a.3 }) == code)
                .ok_or_else(|| unsupported(format!("texture format {code}")))?;
            (a.0, a.1)
        }
        4 => (Unorm8, 1),
        5 => (Unorm8, 3),
        6 | 8 => (Float16, 3),
        UASTC if descriptor[31] & 15 == 0 => (Unorm8, 3),
        _ => (Unorm8, 4),
    };
    if !dds && word(b, 16)? != if bc == 0 { k.bytes() } else { 1 } {
        return Err(error("KTX2 typeSize mismatch"));
    }
    let mut levels = Vec::with_capacity(m);
    let mut limit = b.len();
    for i in 0..m {
        let (x, y) = ((w >> i).max(1) as u32, (h >> i).max(1) as u32);
        let len = size(x, y, k, n, bc);
        let data = if dds {
            let bytes = slice(b, off, len)?;
            off += len;
            bytes
        } else {
            let j = 80 + 24 * i;
            let start = small64(b, j)?;
            let bytes = small64(b, j + 8)?;
            let raw = small64(b, j + 16)?;
            let align = if scheme != 0 {
                1
            } else if bc != 0 {
                block_size(bc)
            } else {
                (n * k.bytes()).max(4)
            };
            if start < off
                || start % align != 0
                || start + bytes > limit
                || bytes == 0
                || scheme == 0 && bytes != len
                || raw != if scheme == 1 { 0 } else { len }
            {
                return Err(error(format!("KTX2 level {i} length or offset")));
            }
            limit = start;
            slice(b, start, bytes)?
        };
        levels.push(data);
    }
    if dds && off != b.len() {
        return Err(error("unexpected DDS data"));
    }
    let mut images = if scheme == 1 {
        basis::read_lz(sgd, &levels, w as u32, h as u32)?
    } else {
        levels
            .into_iter()
            .enumerate()
            .map(|(i, data)| {
                let (x, y) = ((w >> i).max(1) as u32, (h >> i).max(1) as u32);
                let inflated;
                let payload = if scheme == 0 {
                    data
                } else {
                    inflated = inflate(data, scheme, size(x, y, k, n, bc))?;
                    &inflated
                };
                level(payload, x, y, k, n, bc, srgb)
            })
            .collect::<Result<Vec<_>>>()?
    };
    if matches!(bc, UASTC | ETC1S) {
        let channel = descriptor[31] & 15;
        let red =
            bc == UASTC && channel == 4 || bc == ETC1S && channel == 3 && descriptor.len() == 44;
        let green_alpha = bc == UASTC && channel == 5
            || bc == ETC1S && descriptor.len() >= 60 && descriptor[47] & 15 == 4;
        if red || green_alpha || channel == 6 {
            for img in &mut images {
                img.n = if red { 1 } else { 3 };
                for p in &mut img.pixels {
                    *p = [
                        p[0],
                        if red {
                            0
                        } else if green_alpha {
                            p[3]
                        } else {
                            p[1]
                        },
                        0,
                        255,
                    ];
                }
            }
        }
    }
    Ok(images)
}
