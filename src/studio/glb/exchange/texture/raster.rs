use super::*;

mod bmp;
#[cfg(test)]
mod tests;
mod tga;
mod tiff;

fn u16at(b: &[u8], i: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(slice(b, i, 2)?.try_into().unwrap()))
}

fn write_bgr(out: &mut Vec<u8>, p: &[u32; 4], n: usize) {
    if n == 1 {
        out.push(p[0] as u8);
    } else {
        out.extend([p[2] as u8, p[1] as u8, p[0] as u8]);
        if n == 4 {
            out.push(p[3] as u8);
        }
    }
}

// Map file scanlines onto the top-left image grid, including column-major scans.
// Orientation numbers follow TIFF 6.0.
struct Scan {
    w: u32,
    h: u32,
    start: isize,
    step: isize,
    line: isize,
}

impl Scan {
    fn new(cols: u32, rows: u32, orientation: usize) -> Result<Self> {
        let (w, h) = if orientation <= 4 {
            (cols, rows)
        } else {
            (rows, cols)
        };
        let size = dimensions(w, h)? as isize;
        let stride = w as isize;
        let (start, step, line) = match orientation {
            1 => (0, 1, stride),
            2 => (stride - 1, -1, stride),
            3 => (size - 1, -1, -stride),
            4 => (size - stride, 1, -stride),
            5 => (0, stride, 1),
            6 => (stride - 1, stride, -1),
            7 => (size - 1, -stride, -1),
            8 => (size - stride, -stride, 1),
            _ => return Err(error(format!("invalid orientation {orientation}"))),
        };
        Ok(Self {
            w,
            h,
            start,
            step,
            line,
        })
    }

    fn at(&self, x: usize, y: usize) -> usize {
        (self.start + self.step * x as isize + self.line * y as isize) as usize
    }
}

fn hdr(img: &Image) -> Result<Vec<u8>> {
    if img.n != 3 {
        return Err(unsupported("RGBE requires RGB"));
    }
    let mut b = format!(
        "#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {} +X {}\n",
        img.h, img.w
    )
    .into_bytes();
    let mut line = Vec::with_capacity(img.w as usize);
    for row in img.pixels.chunks_exact(img.w as usize) {
        line.clear();
        for p in row {
            let mut values = [0u64; 3];
            for i in 0..3 {
                values[i] = u64::try_from(
                    img.kind
                        .fixed(p[i])
                        .ok_or_else(|| error("HDR Q31.32 range"))?,
                )
                .map_err(error)?
            }
            let max = *values.iter().max().unwrap();
            let mut v = [0; 4];
            if max > 0 {
                let e = max.ilog2();
                v[3] = (e + 97) as u8;
                for c in 0..3 {
                    v[c] = ((u128::from(values[c]) << 7) >> e) as u8
                }
            }
            line.push(v)
        }
        if (8..=32767).contains(&img.w) {
            b.extend([2, 2, (img.w >> 8) as u8, img.w as u8]);
            for c in 0..4 {
                let mut rest = line.as_slice();
                while !rest.is_empty() {
                    let run = rest
                        .iter()
                        .take(127)
                        .take_while(|p| p[c] == rest[0][c])
                        .count();
                    if run >= 3 {
                        b.extend([128 + run as u8, rest[0][c]]);
                        rest = &rest[run..];
                    } else {
                        let len = rest
                            .windows(3)
                            .take(128)
                            .position(|v| v[0][c] == v[1][c] && v[1][c] == v[2][c])
                            .unwrap_or(rest.len().min(128));
                        b.push(len as u8);
                        b.extend(rest[..len].iter().map(|p| p[c]));
                        rest = &rest[len..];
                    }
                }
            }
        } else {
            b.extend(line.iter().flatten())
        }
    }
    Ok(b)
}
fn read_hdr(b: &[u8]) -> Result<Image> {
    let mut i = 0;
    let mut next_line = || -> Result<&str> {
        let n = b[i..]
            .iter()
            .position(|&x| x == b'\n')
            .ok_or_else(|| error("truncated HDR header"))?;
        let line = std::str::from_utf8(&b[i..i + n]).map_err(error)?;
        i += n + 1;
        Ok(line.trim())
    };
    let mut rgbe = false;
    loop {
        match next_line()? {
            "" => break,
            "FORMAT=32-bit_rle_rgbe" => rgbe = true,
            _ => {}
        }
    }
    if !rgbe {
        return Err(unsupported("HDR encoding"));
    }
    let mut size = next_line()?.split_whitespace();
    let (Some(major), Some(rows), Some(minor), Some(cols), None) = (
        size.next(),
        size.next(),
        size.next(),
        size.next(),
        size.next(),
    ) else {
        return Err(error("HDR resolution"));
    };
    let orientation = match (major, minor) {
        ("-Y", "+X") => 1,
        ("-Y", "-X") => 2,
        ("+Y", "-X") => 3,
        ("+Y", "+X") => 4,
        ("+X", "-Y") => 5,
        ("-X", "-Y") => 6,
        ("-X", "+Y") => 7,
        ("+X", "+Y") => 8,
        _ => return Err(unsupported("HDR orientation")),
    };
    let rows = rows.parse::<u32>().map_err(error)?;
    let cols = cols.parse::<u32>().map_err(error)?;
    let scan = Scan::new(cols, rows, orientation)?;
    let (cols, rows) = (cols as usize, rows as usize);
    let mut pixels = vec![[0, 0, 0, Float32.one()]; rows * cols];
    let mut line = vec![[0u8; 4]; cols];
    for y in 0..rows {
        let marker = slice(b, i, 4)?;
        if (8..=32767).contains(&cols) && marker[..2] == [2, 2] && marker[2] < 128 {
            if u16::from_be_bytes([marker[2], marker[3]]) as usize != cols {
                return Err(error("HDR scanline width"));
            }
            i += 4;
            for c in 0..4 {
                let mut x = 0;
                while x < cols {
                    let code = slice(b, i, 1)?[0] as usize;
                    i += 1;
                    let count = if code > 128 { code - 128 } else { code };
                    if count == 0 || x + count > cols {
                        return Err(error("HDR RLE span"));
                    }
                    let data = slice(b, i, if code > 128 { 1 } else { count })?;
                    i += data.len();
                    for (p, &v) in line[x..x + count].iter_mut().zip(data.iter().cycle()) {
                        p[c] = v;
                    }
                    x += count;
                }
            }
        } else {
            let (mut x, mut shift) = (0, 0);
            while x < cols {
                let p = slice(b, i, 4)?;
                i += 4;
                if p[..3] == [1, 1, 1] {
                    let count = (p[3] as usize) << shift;
                    if x == 0 || shift >= 24 || count > cols - x {
                        return Err(error("HDR legacy run"));
                    }
                    let prev = line[x - 1];
                    line[x..x + count].fill(prev);
                    x += count;
                    shift += 8;
                } else {
                    line[x] = p.try_into().unwrap();
                    x += 1;
                    shift = 0;
                }
            }
        }
        for (x, v) in line.iter().enumerate() {
            let p = &mut pixels[scan.at(x, y)];
            if v[3] != 0 {
                for c in 0..3 {
                    let x = u32::from(v[c]);
                    if x > 0 {
                        let top = x.ilog2();
                        let power = i32::from(v[3]) - 136 + top as i32;
                        p[c] = if power < -126 {
                            x << (i32::from(v[3]) + 13)
                        } else {
                            ((power + 127) as u32) << 23 | ((x << (23 - top)) & 0x7fffff)
                        }
                    }
                }
            }
        }
    }
    if i != b.len() {
        return Err(error("trailing HDR data"));
    }
    Ok(Image {
        w: scan.w,
        h: scan.h,
        n: 3,
        kind: Float32,
        origin: [0; 2],
        pixels,
    })
}

pub(super) fn write_image(f: &str, img: &Image) -> Result<Vec<u8>> {
    match f {
        "hdr" => hdr(img),
        "tif" | "tiff" => Ok(tiff::encode(img)),
        "bmp" => bmp::encode(img),
        "tga" => tga::encode(img),
        _ => Err(unsupported(format!("raster output .{f}"))),
    }
}

pub(super) fn read_image(f: &str, b: &[u8]) -> Result<Image> {
    match f {
        "hdr" => read_hdr(b),
        "tif" | "tiff" => tiff::decode(b),
        "bmp" => bmp::decode(b),
        "tga" => tga::decode(b),
        _ => Err(unsupported(format!("raster input .{f}"))),
    }
}
