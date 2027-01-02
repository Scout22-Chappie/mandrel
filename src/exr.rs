//! OpenEXR version 2, single-part, ordered scanlines, full sampling.
use super::*;
// OpenEXR attribute headers consist of two consecutive NUL-terminated strings.
// Compare and write the same borrowed wire records without formatting or allocation.
const CHANNELS: &str = "channels\0chlist\0";
const COMPRESSION: &str = "compression\0compression\0";
const DISPLAY_WINDOW: &str = "displayWindow\0box2i\0";
const DATA_WINDOW: &str = "dataWindow\0box2i\0";
const LINE_ORDER: &str = "lineOrder\0lineOrder\0";
const PIXEL_ASPECT_RATIO: &str = "pixelAspectRatio\0float\0";
const SCREEN_WINDOW_CENTER: &str = "screenWindowCenter\0v2f\0";
const SCREEN_WINDOW_WIDTH: &str = "screenWindowWidth\0float\0";
const MANDREL_UNIT: &str = "mandrelUnit\0string\0";
const CHROMATICITIES: &str = "chromaticities\0chromaticities\0";
const MANDREL_SEMANTIC: &str = "mandrelSemantic\0string\0";
const MANDREL_SPACE: &str = "mandrelSpace\0string\0";
const MANDREL_ALPHA: &str = "mandrelAlpha\0string\0";

fn take<'a>(b: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, rest) = b.split_at_checked(n).ok_or_else(|| bad("truncated EXR"))?;
    *b = rest;
    Ok(head)
}
fn word(b: &mut &[u8]) -> Result<u32> {
    Ok(u32::from_le_bytes(take(b, 4)?.try_into().unwrap()))
}
fn name<'a>(b: &mut &'a [u8]) -> Result<&'a str> {
    let n = b
        .iter()
        .take(32)
        .position(|&v| v == 0)
        .ok_or_else(|| bad("invalid EXR name"))?;
    std::str::from_utf8(&take(b, n + 1)?[..n]).map_err(bad)
}
pub fn read(bytes: &[u8]) -> Result<Image> {
    let mut b = &bytes[4..];
    if word(&mut b)? != 2 {
        return Err(bad("EXR requires version 2 single scanline part, no flags"));
    }
    let mut fields = BTreeMap::new();
    loop {
        let start = b;
        let key = name(&mut b)?;
        if key.is_empty() {
            break;
        }
        name(&mut b)?;
        let header = &start[..start.len() - b.len()];
        let len = word(&mut b)? as usize;
        if fields.insert(key, (header, take(&mut b, len)?)).is_some() {
            return Err(bad(format!("duplicate EXR field {key}")));
        }
    }
    let field = |header: &str, n: usize| {
        let key = header.split_once('\0').unwrap().0;
        match fields.get(key) {
            Some(&(t, d)) if t == header.as_bytes() && (n == 0 || d.len() == n) => Ok(d),
            _ => Err(bad(format!("invalid EXR {key}"))),
        }
    };
    let compression = field(COMPRESSION, 1)?[0];
    let descending = field(LINE_ORDER, 1)?[0];
    if compression > 3 || descending > 1 {
        return Err(bad(
            "expected ordered EXR scanlines (none, RLE, ZIPS or ZIP)",
        ));
    }
    field(DISPLAY_WINDOW, 16)?;
    field(PIXEL_ASPECT_RATIO, 4)?;
    field(SCREEN_WINDOW_CENTER, 8)?;
    field(SCREEN_WINDOW_WIDTH, 4)?;
    let mut window = field(DATA_WINDOW, 16)?;
    let x = word(&mut window)? as i32;
    let y = word(&mut window)? as i32;
    let w = word(&mut window)? as i32 as i64 - x as i64 + 1;
    let h = word(&mut window)? as i32 as i64 - y as i64 + 1;
    if w <= 0 || h <= 0 || w > 16777216 || h > 16777216 || w * h > 16777216 {
        return Err(bad("invalid EXR data window (maximum 16 megapixels)"));
    }
    let (w, h) = (w as usize, h as usize);
    let mut list = field(CHANNELS, 0)?;
    let mut order = vec![];
    let mut sample = None;
    loop {
        let label = name(&mut list)?;
        if label.is_empty() {
            break;
        }
        let index = match label {
            "R" => 0,
            "G" => 1,
            "B" => 2,
            "A" => 3,
            _ => return Err(bad(format!("unsupported EXR channel {label}"))),
        };
        let kind = match word(&mut list)? {
            1 => Float16,
            2 => Float32,
            _ => return Err(bad("EXR requires HALF or FLOAT")),
        };
        let flags = word(&mut list)?;
        if flags > 1
            || word(&mut list)? != 1
            || word(&mut list)? != 1
            || order.contains(&index)
            || sample.replace(kind).is_some_and(|s| s != kind)
        {
            return Err(bad(format!("invalid EXR channel layout {label}")));
        }
        order.push(index)
    }
    let n = order.len();
    if !list.is_empty() || !matches!(n, 1 | 3 | 4) || !(0..n).all(|c| order.contains(&c)) {
        return Err(bad("EXR requires R, RGB or RGBA"));
    }
    let kind = sample.unwrap();
    let row = w * n * kind.bytes();
    let rows = if compression == 3 { 16 } else { 1 };
    let count = h.div_ceil(rows);
    let offsets = take(&mut b, 8 * count)?;
    let mut scratch = vec![];
    let mut raw = vec![];
    let mut pixels = vec![[0, 0, 0, kind.one()]; w * h];
    for block in 0..count {
        let id = if descending == 1 {
            count - 1 - block
        } else {
            block
        };
        let first = id * rows;
        let end = h.min(first + rows);
        let off = u64::from_le_bytes(offsets[id * 8..][..8].try_into().unwrap()) as usize;
        if off != bytes.len() - b.len()
            || word(&mut b)? as i32 as i64 != i64::from(y) + first as i64
        {
            return Err(bad(format!("invalid EXR offset at row {first}")));
        }
        let len = word(&mut b)? as usize;
        let expected = (end - first) * row;
        let mut data = take(&mut b, len)?;
        if len != expected {
            if compression == 0 || len > expected {
                return Err(bad(format!("invalid EXR chunk size at row {first}")));
            }
            scratch.resize(expected, 0);
            if compression == 1 {
                let mut out = scratch.as_mut_slice();
                while !data.is_empty() {
                    let run = take(&mut data, 1)?[0] as i8;
                    let n = usize::from(run.unsigned_abs()) + usize::from(run >= 0);
                    let (head, tail) = out
                        .split_at_mut_checked(n)
                        .ok_or_else(|| bad("EXR RLE chunk overflow"))?;
                    if run < 0 {
                        head.copy_from_slice(take(&mut data, n)?);
                    } else {
                        head.fill(take(&mut data, 1)?[0]);
                    }
                    out = tail;
                }
                if !out.is_empty() {
                    return Err(bad("short EXR RLE chunk"));
                }
            } else {
                let mut z = flate2::Decompress::new(true);
                if z.decompress(data, &mut scratch, flate2::FlushDecompress::Finish)
                    .map_err(bad)?
                    != flate2::Status::StreamEnd
                    || z.total_in() != len as u64
                    || z.total_out() != expected as u64
                {
                    return Err(bad("invalid EXR ZIP chunk"));
                }
            }
            for i in 1..expected {
                scratch[i] = scratch[i - 1].wrapping_add(scratch[i]).wrapping_sub(128);
            }
            raw.resize(expected, 0);
            for (i, pair) in raw.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                pair[0] = scratch[i];
                pair[1] = scratch[i + expected / 2];
            }
            data = &raw;
        }
        for j in first..end {
            for &c in &order {
                for i in 0..w {
                    let (v, mask) = if kind == Float32 {
                        (word(&mut data)?, 0x7f800000)
                    } else {
                        (
                            u16::from_le_bytes(take(&mut data, 2)?.try_into().unwrap()) as u32,
                            0x7c00,
                        )
                    };
                    if v & mask == mask {
                        return Err(bad(format!("nonfinite EXR ({i},{j}) channel {c}")));
                    }
                    pixels[j * w + i][c] = v;
                }
            }
        }
    }
    if !b.is_empty() {
        return Err(bad("trailing EXR scanline data"));
    }
    Ok(Image {
        w: w as u32,
        h: h as u32,
        origin: [x, y],
        n,
        kind,
        pixels,
    })
}
fn field(out: &mut Vec<u8>, header: &str, v: &[u8]) {
    out.extend_from_slice(header.as_bytes());
    out.extend((v.len() as u32).to_le_bytes());
    out.extend(v)
}
fn rle(mut input: &[u8], out: &mut Vec<u8>) {
    while !input.is_empty() {
        let count = input
            .iter()
            .take(128)
            .take_while(|&&x| x == input[0])
            .count();
        if count >= 3 {
            out.extend([(count - 1) as u8, input[0]]);
            input = &input[count..];
        } else {
            let n = input
                .windows(3)
                .take(127)
                .position(|s| s[0] == s[1] && s[1] == s[2])
                .unwrap_or(input.len().min(127));
            out.push((-(n as i8)) as u8);
            out.extend_from_slice(&input[..n]);
            input = &input[n..];
        }
    }
}
pub fn write(img: &Image, semantic: &str, compression: u8) -> Result<Vec<u8>> {
    let mut out = MAGIC.to_vec();
    out.extend(2u32.to_le_bytes());
    let mut list = vec![];
    let order: Vec<_> = [3, 2, 1, 0].into_iter().filter(|&c| c < img.n).collect();
    for &c in &order {
        list.extend([b"RGBA"[c], 0]);
        list.extend((if img.kind == Float32 { 2u32 } else { 1 }).to_le_bytes());
        list.extend([0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    }
    list.push(0);
    field(&mut out, CHANNELS, &list);
    field(&mut out, COMPRESSION, &[compression]);
    let [x, y] = img.origin;
    let window = [x, y, x + (img.w - 1) as i32, y + (img.h - 1) as i32].map(i32::to_le_bytes);
    for k in [DATA_WINDOW, DISPLAY_WINDOW] {
        field(&mut out, k, window.as_flattened())
    }
    field(&mut out, LINE_ORDER, &[0]);
    for k in [PIXEL_ASPECT_RATIO, SCREEN_WINDOW_WIDTH] {
        field(&mut out, k, &0x3f800000u32.to_le_bytes())
    }
    field(&mut out, SCREEN_WINDOW_CENTER, &[0; 8]);
    field(
        &mut out,
        MANDREL_UNIT,
        if semantic == "height_mm" {
            b"mm"
        } else {
            b"relative"
        },
    );
    if matches!(
        semantic,
        "base_color" | "emissive" | "shaded" | "linear_srgb"
    ) {
        let xy = [64000, 33000, 30000, 60000, 15000, 6000, 31270, 32900].map(|v| {
            Float32
                .encode((v * UNIT + 50000) / 100000)
                .unwrap()
                .to_le_bytes()
        });
        field(&mut out, CHROMATICITIES, xy.as_flattened());
    }
    field(&mut out, MANDREL_SEMANTIC, semantic.as_bytes());
    field(
        &mut out,
        MANDREL_SPACE,
        if matches!(
            semantic,
            "base_color" | "emissive" | "shaded" | "linear_srgb"
        ) {
            b"linear_srgb D65"
        } else {
            b"linear_data"
        },
    );
    field(
        &mut out,
        MANDREL_ALPHA,
        if img.n < 4 {
            b"absent"
        } else if matches!(semantic, "base_color" | "shaded" | "linear_srgb") {
            b"straight"
        } else {
            b"data"
        },
    );
    out.push(0);
    let row = img.w as usize * img.n * img.kind.bytes();
    let rows = if compression == 3 { 16 } else { 1 };
    let index = out.len();
    let count = (img.h as usize).div_ceil(rows);
    out.resize(index + 8 * count, 0);
    if compression == 0 {
        out.reserve((row + 8) * count);
    }
    let mut prediction = vec![];
    let mut encoded = vec![];
    for (j, chunk) in img.pixels.chunks(img.w as usize * rows).enumerate() {
        let offset = out.len();
        out[index + 8 * j..][..8].copy_from_slice(&(offset as u64).to_le_bytes());
        out.extend((y + (j * rows) as i32).to_le_bytes());
        out.extend([0; 4]);
        for line in chunk.chunks_exact(img.w as usize) {
            for &c in &order {
                for px in line {
                    out.extend(&px[c].to_le_bytes()[..img.kind.bytes()]);
                }
            }
        }
        let start = offset + 8;
        if compression != 0 {
            let data = &out[start..];
            prediction.clear();
            for parity in 0..2 {
                prediction.extend(data[parity..].iter().step_by(2).copied());
            }
            for i in (1..prediction.len()).rev() {
                prediction[i] = prediction[i]
                    .wrapping_sub(prediction[i - 1])
                    .wrapping_add(128);
            }
            encoded.clear();
            if compression == 1 {
                rle(&prediction, &mut encoded);
            } else {
                use std::io::Write;
                let mut z =
                    flate2::write::ZlibEncoder::new(&mut encoded, flate2::Compression::fast());
                z.write_all(&prediction).map_err(bad)?;
                z.finish().map_err(bad)?;
            }
            if encoded.len() < data.len() {
                out.truncate(start);
                out.extend_from_slice(&encoded);
            }
        }
        let len = (out.len() - start) as u32;
        out[start - 4..start].copy_from_slice(&len.to_le_bytes());
    }
    Ok(out)
}
