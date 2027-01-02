use super::*;

#[test]
fn tga_mixed_packets_right_origin_and_bounds() {
    // Bottom-right scan order; the literal starts on one row and ends on the next.
    let mut b = vec![2, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 2, 0, 32, 24];
    b.extend(b"ID");
    b.extend([
        129, 3, 2, 1, 4, 1, 7, 6, 5, 8, 11, 10, 9, 12, 129, 15, 14, 13, 16,
    ]);
    let a = [1, 2, 3, 4];
    let d = [13, 14, 15, 16];
    let img = read_image("tga", &b).unwrap();
    assert_eq!(img.pixels, [d, d, [9, 10, 11, 12], [5, 6, 7, 8], a, a]);
    let encoded = write_image("tga", &img).unwrap();
    assert_eq!(&encoded[18..23], &[129, 15, 14, 13, 16]);
    assert_eq!(read_image("tga", &encoded).unwrap().pixels, img.pixels);
    assert!(read_image("tga", &b[..b.len() - 1]).is_err());
    b[20] = 134;
    assert!(read_image("tga", &b).is_err());
}

#[test]
fn tga_index_base_and_grayscale_packet_limit() {
    let mut b = vec![0, 1, 9, 4, 0, 2, 0, 24, 0, 0, 0, 0, 2, 0, 1, 0, 8, 48];
    b.extend([30, 20, 10, 3, 2, 1, 1, 4, 5]);
    assert_eq!(
        read_image("tga", &b).unwrap().pixels,
        [[1, 2, 3, 255], [10, 20, 30, 255]]
    );
    *b.last_mut().unwrap() = 3;
    assert!(read_image("tga", &b).is_err());
    let img = Image {
        w: 130,
        h: 1,
        n: 1,
        kind: Unorm8,
        origin: [0; 2],
        pixels: vec![[17, 0, 0, 255]; 130],
    };
    let tga = write_image("tga", &img).unwrap();
    assert_eq!(&tga[18..], &[255, 17, 129, 17]);
    for f in ["tga", "bmp"] {
        let dst = read_image(f, &write_image(f, &img).unwrap()).unwrap();
        assert_eq!(dst.n, 1);
        assert_eq!(dst.pixels, img.pixels);
    }
}

#[test]
fn bmp_v4_alpha_masks_and_top_down_bgra() {
    let img = Image {
        w: 1,
        h: 2,
        n: 4,
        kind: Unorm8,
        origin: [0; 2],
        pixels: vec![[1, 2, 3, 0], [4, 5, 6, 127]],
    };
    let mut b = write_image("bmp", &img).unwrap();
    assert_eq!(&b[122..], &[6, 5, 4, 127, 3, 2, 1, 0]);
    assert_eq!(&b[66..70], &[0, 0, 0, 255]);
    assert_eq!(read_image("bmp", &b).unwrap().pixels, img.pixels);
    b[22..26].copy_from_slice(&(-2i32).to_le_bytes());
    b[122..].copy_from_slice(&[1, 2, 3, 0, 4, 5, 6, 127]);
    b[54..58].copy_from_slice(&255u32.to_le_bytes());
    b[62..66].copy_from_slice(&0xff0000u32.to_le_bytes());
    assert_eq!(read_image("bmp", &b).unwrap().pixels, img.pixels);
    b[58..62].copy_from_slice(&255u32.to_le_bytes());
    assert!(read_image("bmp", &b).is_err());
    b[30] = 0;
    b[14] = 40;
    b[122..].copy_from_slice(&[3, 2, 1, 0, 6, 5, 4, 127]);
    assert_eq!(read_image("bmp", &b).unwrap().pixels, img.pixels);
    b[10] = 50;
    assert!(read_image("bmp", &b).is_err());
}

// Small, independent big-endian fixtures: strip payload first, then an IFD
// containing only SHORT tags, including both inline and external vectors.
fn big_tiff(payload: &[u8], tags: &[(u16, &[u16])]) -> Vec<u8> {
    let mut b = b"MM\0*\0\0\0\0".to_vec();
    b.extend(payload);
    b.resize(b.len().next_multiple_of(2), 0);
    let dir = b.len();
    b[4..8].copy_from_slice(&(dir as u32).to_be_bytes());
    b.extend((tags.len() as u16).to_be_bytes());
    b.resize(dir + 6 + tags.len() * 12, 0);
    for (i, &(tag, values)) in tags.iter().enumerate() {
        let at = dir + 2 + 12 * i;
        b[at..at + 2].copy_from_slice(&tag.to_be_bytes());
        b[at + 3] = 3;
        b[at + 4..at + 8].copy_from_slice(&(values.len() as u32).to_be_bytes());
        if values.len() > 2 {
            let offset = b.len() as u32;
            b[at + 8..at + 12].copy_from_slice(&offset.to_be_bytes());
            b.extend(values.iter().flat_map(|v| v.to_be_bytes()));
        } else {
            for (dest, v) in b[at + 8..at + 12]
                .as_chunks_mut::<2>()
                .0
                .iter_mut()
                .zip(values)
            {
                *dest = v.to_be_bytes();
            }
        }
    }
    b
}

#[test]
fn tiff_packbits_noncontiguous_strips_rotated_u16_differences() {
    // Rows [65530, 3], [0, 0], [258, 517] stored last strip first.
    let mut b = big_tiff(
        &[3, 1, 2, 1, 3, 0, 128, 3, 255, 250, 0, 9, 253, 0],
        &[
            (256, &[2]),
            (257, &[3]),
            (258, &[16]),
            (259, &[32773]),
            (262, &[1]),
            (273, &[14, 8]),
            (274, &[6]),
            (278, &[2]),
            (279, &[8, 5]),
            (317, &[2]),
        ],
    );
    let img = read_image("tif", &b).unwrap();
    assert_eq!((img.w, img.h, img.kind), (3, 2, Unorm16));
    let red: Vec<_> = img.pixels.iter().map(|p| p[0]).collect();
    assert_eq!(red, [258, 0, 65530, 517, 0, 3]);
    b[20] = 252;
    assert!(read_image("tiff", &b).is_err());
    b[20] = 254;
    assert!(read_image("tiff", &b).is_err());
}

#[test]
fn tiff_independent_deflate_streams_and_checksum() {
    // Two complete zlib streams with stored blocks and Adler-32 trailers.
    let payload = [
        120, 1, 1, 2, 0, 253, 255, 1, 2, 0, 6, 0, 4, 120, 1, 1, 2, 0, 253, 255, 3, 4, 0, 12, 0, 8,
    ];
    for compression in [8, 32946] {
        let mut b = big_tiff(
            &payload,
            &[
                (256, &[2]),
                (257, &[2]),
                (258, &[8]),
                (259, &[compression]),
                (262, &[1]),
                (273, &[8, 21]),
                (278, &[1]),
                (279, &[13, 13]),
            ],
        );
        let img = read_image("tiff", &b).unwrap();
        assert_eq!(img.pixels, [1, 2, 3, 4].map(|x| [x, 0, 0, 255]));
        b[33] ^= 1;
        assert!(read_image("tiff", &b).is_err());
    }
}

#[test]
fn tiff_separate_planes_and_half_byte_predictor() {
    let b = big_tiff(
        &[1, 2, 3, 4, 5, 6, 7, 8],
        &[
            (256, &[2]),
            (257, &[1]),
            (258, &[8, 8, 8, 8]),
            (262, &[2]),
            (273, &[8, 10, 12, 14]),
            (277, &[4]),
            (279, &[2, 2, 2, 2]),
            (284, &[2]),
            (338, &[2]),
        ],
    );
    assert_eq!(
        read_image("tiff", &b).unwrap().pixels,
        [[1, 3, 5, 7], [2, 4, 6, 8]]
    );
    let b = big_tiff(
        &[3, 0x3c, 0x84, 0x40, 0],
        &[
            (256, &[2]),
            (257, &[1]),
            (258, &[16]),
            (259, &[32773]),
            (262, &[1]),
            (273, &[8]),
            (279, &[5]),
            (317, &[3]),
            (339, &[3]),
        ],
    );
    let img = read_image("tiff", &b).unwrap();
    assert_eq!(img.kind, Float16);
    assert_eq!(img.pixels, [[0x3c00, 0, 0, 0x3c00], [0xc000, 0, 0, 0x3c00]]);
}

#[test]
fn tiff_lzw_self_reference_and_early_width_change() {
    for (codes, expected) in [
        (vec![256, 65, 66, 258, 260, 257], b"ABABABA".to_vec()),
        (
            std::iter::once(256).chain(0..256).chain([257]).collect(),
            (0..=255).collect(),
        ),
    ] {
        let mut stream = Vec::new();
        let mut bit = 0usize;
        for (i, code) in codes.into_iter().enumerate() {
            let width = if i < 255 { 9 } else { 10 };
            for pos in (0..width).rev() {
                if bit.is_multiple_of(8) {
                    stream.push(0);
                }
                stream[bit / 8] |= (((code >> pos) & 1) as u8) << (7 - bit % 8);
                bit += 1;
            }
        }
        let b = big_tiff(
            &stream,
            &[
                (256, &[expected.len() as u16]),
                (257, &[1]),
                (258, &[8]),
                (259, &[5]),
                (262, &[1]),
                (273, &[8]),
                (279, &[stream.len() as u16]),
            ],
        );
        let img = read_image("tiff", &b).unwrap();
        assert_eq!(
            img.pixels,
            expected
                .into_iter()
                .map(|x| [x as u32, 0, 0, 255])
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn tiff_multistrip_float_preserves_bits_and_partial_last_strip() {
    let img = Image {
        w: 257,
        h: 18,
        n: 4,
        kind: Float32,
        origin: [0; 2],
        pixels: (0..257 * 18)
            .map(|i| [0x3f000000 + i, 0x80000000, 0xc0000000, 0x3f800000])
            .collect(),
    };
    let b = write_image("tif", &img).unwrap();
    let tag = b[10..]
        .as_chunks::<12>()
        .0
        .iter()
        .find(|e| e[..2] == 273u16.to_le_bytes())
        .unwrap();
    assert_eq!(&tag[4..8], &2u32.to_le_bytes());
    let decoded = read_image("tiff", &b).unwrap();
    assert_eq!(decoded.kind, Float32);
    assert_eq!(decoded.pixels, img.pixels);
    assert!(read_image("tiff", &b[..b.len() - 1]).is_err());
}

#[test]
fn hdr_column_major_legacy_and_component_runs() {
    let mut b = b"#?RADIANCE\r\nFORMAT=32-bit_rle_rgbe\r\n\r\n-X 2 +Y 3\r\n".to_vec();
    b.extend([128, 0, 0, 129, 1, 1, 1, 2, 0, 128, 0, 129, 1, 1, 1, 2]);
    let img = read_image("hdr", &b).unwrap();
    let one = Float32.one();
    assert_eq!((img.w, img.h), (2, 3));
    assert_eq!(img.pixels, [[0, one, 0, one], [one, 0, 0, one]].repeat(3));
    let wide = Image {
        w: 128,
        h: 1,
        pixels: vec![[one, 0, 0, one]; 128],
        ..img
    };
    let encoded = write_image("hdr", &wide).unwrap();
    assert!(encoded.windows(6).any(|v| v == [2, 2, 0, 128, 255, 128]));
    assert_eq!(read_image("hdr", &encoded).unwrap().pixels, wide.pixels);
}
