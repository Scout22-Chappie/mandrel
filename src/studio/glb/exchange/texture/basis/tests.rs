use super::*;

#[test]
fn uastc_low_endpoints_across_mode_layouts() {
    // Prefix, ETC2 alpha hints, and first endpoint bit positions from the
    // mode layout diagrams. All weights are zero; the low endpoint is full
    // red, or white for LA. Mixed-radix modes mirror code 1 to 255.
    let rgb = [255, 0, 0, 255];
    let rgba = [255, 0, 0, 0];
    let la = [255, 255, 255, 0];
    for (prefix, code, offset, color) in [
        (1u128, 1u128, 29, rgb),
        (53, 255, 21, rgb),
        (29, 15, 25, rgb),
        (19, 1, 53, rgb),
        (11, 255, 20, rgb),
        (27, 1, 36, rgb),
        (15 | (0x1d << 20), 15, 33, rgba),
        (2 | (0x1d << 12), 1, 33, rgba),
        (0x1d << 11, 1, 34, rgba),
        (6 | (0x1d << 12), 1, 33, rgba),
        (13 | (0x1d << 20), 255, 28, rgba),
        (5 | (0x1d << 22), 255, 30, la),
        (21 | (0x1d << 21), 255, 34, la),
        (37 | (0x1d << 21), 255, 29, la),
    ] {
        let block = prefix | (code << offset);
        assert_eq!(
            decode(&block.to_le_bytes()).unwrap()[0],
            color,
            "block {block:x}"
        );
    }
    let solid = (23u128 | (0x664c_92e1 << 5)).to_le_bytes();
    assert_eq!(decode(&solid).unwrap(), [[225, 146, 76, 102]; 16]);
}

#[test]
fn uastc_partitions_and_endpoint_digits() {
    // Mode 3 pattern 0: top half / lower left / lower right. ET values
    // 4,6,9,0 give RL0=23, RH0=232, RL1=46, RL2=23. Texel 1 uses RH0.
    let three = 3u128 | (4 << 24) | (6 << 32) | (9 << 40) | (1 << 55) | (3 << 90);
    let p = decode(&three.to_le_bytes()).unwrap();
    assert_eq!(p[0], [23, 0, 0, 255]);
    assert_eq!(p[1], [232, 0, 0, 255]);
    assert_eq!(p[8], [46, 0, 0, 255]);
    assert_eq!(p[10], [23, 0, 0, 255]);

    // Mode 7 pattern 0 isolates the second row. RL0 is quint 4 + bits
    // 010 (quantized index 34); RL1 is quint 3 + bits 000.
    let seven = 7u128 | (4 << 25) | (3 << 39) | (2 << 53);
    let p = decode(&seven.to_le_bytes()).unwrap();
    for (i, color) in p.iter().enumerate() {
        assert_eq!(color[0], if i / 4 == 1 { 19 } else { 58 });
    }
    assert!(decode(&(7u128 | (19 << 20)).to_le_bytes()).is_err());
    assert!(decode(&[0x45; 16]).is_err());
    assert!(decode(&[0; 15]).is_err());
}

#[test]
fn uastc_separate_alpha_anchor_and_srgb_rounding() {
    // Independent binary weights. Both weights at the first texel are implicit.
    let endpoints = u64::from_le_bytes([10, 240, 20, 200, 30, 190, 15, 220]);
    let dual =
        31u128 | (0x1d << 20) | (3 << 28) | (u128::from(endpoints) << 30) | (1 << 94) | (1 << 97);
    let p = decode(&dual.to_le_bytes()).unwrap();
    assert_eq!(p[0], [10, 20, 30, 15]);
    assert_eq!(p[1], [240, 200, 190, 15]);
    assert_eq!(p[2], [10, 20, 30, 220]);
    assert!(decode(&(dual & !(15 << 24)).to_le_bytes()).is_err());

    // Mode 18, red endpoints 0 and 8. Weight 4/64 is halfway between
    // code values 0 and 1; the sRGB expansion differs from linear UNORM.
    let block = (9u128 | (1 << 24) | (2 << 53) | (31 << 123)).to_le_bytes();
    assert_eq!(decode(&block).unwrap()[1][0], 0);
    assert_eq!(decode_srgb(&block).unwrap()[1][0], 1);
    assert_eq!(decode(&block).unwrap()[15], [8, 0, 0, 255]);
}

#[test]
fn uastc_fits_opposing_color_and_alpha_gradients() {
    let pixels = std::array::from_fn(|i| {
        let x = (i % 4) as u32;
        let y = (i / 4) as u32;
        [x * 85, 255 - x * 85, 64, 255 - y * 85]
    });
    let decoded = decode(&encode(&pixels)).unwrap();
    for (a, b) in decoded.iter().flatten().zip(pixels.iter().flatten()) {
        assert!(a.abs_diff(*b) <= 6, "{a} vs {b}");
    }
}

#[test]
fn basis_odd_edges_mips_and_checksums() {
    assert_eq!(crc16(b"123456789"), 0xd64e);
    let mut img = blank(5, 3, true).unwrap();
    for (i, pixel) in img.pixels.iter_mut().enumerate() {
        *pixel = if i % 5 == 4 {
            [99, 1, 227, 13]
        } else {
            [0, 64, 128, 255]
        };
    }
    let mut mip = blank(2, 1, true).unwrap();
    mip.pixels.fill([18, 88, 42, 105]);
    let images = [img, mip];
    let mut bytes = write_images(&images, true).unwrap();
    assert_eq!(&bytes[..6], b"sB\x13\0\x4d\0");
    let read = read_images(&bytes).unwrap();
    assert_eq!(read[0].pixels, images[0].pixels);
    assert_eq!(read[1].pixels, images[1].pixels);
    assert_eq!(read.len(), 2);
    bytes[21] ^= 16;
    assert!(read_images(&bytes).is_err());
    bytes[21] ^= 16;
    *bytes.last_mut().unwrap() ^= 1;
    assert!(read_images(&bytes).is_err());
}

#[test]
fn etc1s_basis_two_slices_per_mip() {
    let mut images = [blank(7, 5, true).unwrap(), blank(3, 2, true).unwrap()];
    for (mip, image) in images.iter_mut().enumerate() {
        for (i, p) in image.pixels.iter_mut().enumerate() {
            *p = if i % image.w as usize >= 4 || mip != 0 {
                [24, 87, 166, 225]
            } else {
                [160, 71, 32, 19]
            };
        }
    }
    let compressed = etc1s::encode(&images);
    let bytes = write_etc1s(&images, &compressed, false).unwrap();
    let decoded = read_images(&bytes).unwrap();
    assert_eq!(decoded.len(), 2);
    for (input, output) in images.iter().zip(decoded) {
        assert_eq!((input.w, input.h, input.n), (output.w, output.h, output.n));
        for (x, y) in input
            .pixels
            .iter()
            .flatten()
            .zip(output.pixels.iter().flatten())
        {
            assert!(x.abs_diff(*y) <= 8, "{x} vs {y}");
        }
    }
}

#[test]
fn basislz_predicts_blocks_and_decodes_alpha_history() {
    // Independently packed KTX2 BasisLZ stream. Two grayscale endpoints
    // (17 and 18), selector rows 0xe4 and 0xe4 XOR 0xff, predictor 0x93
    // (delta, left, above, upper-left). Each row repeats a single selector
    // from the one-entry history. The alpha slice reverses selector order.
    let mut sgd = Vec::new();
    for v in [0x0002_0002u32, 40, 17, 42, 0, 0, 0, 2, 2, 2] {
        sgd.extend_from_slice(&v.to_le_bytes());
    }
    sgd.extend_from_slice(&[
        1, 192, 4, 0, 0, 0, 0, 0, 0, 66, 0, 152, 0, 16, 0, 0, 0, 0, 64, 12, 0, 38, 0, 0, 0, 0, 0,
        0, 16, 1, 192, 4, 0, 0, 0, 0, 0, 0, 34, 0, 0, 8, 38, 2, 0, 0, 0, 0, 0, 144, 255, 106, 228,
        228, 228, 228, 0, 148, 192, 68, 0, 0, 0, 0, 0, 0, 178, 31, 64, 0, 152, 0, 16, 0, 0, 0, 0,
        64, 36, 0, 34, 0, 0, 0, 0, 0, 64, 32, 0, 152, 0, 0, 0, 0, 0, 0, 64, 4, 0,
    ]);
    let level = [56, 24, 48, 28];
    let images = read_lz(&sgd, &[&level], 15, 7).unwrap();
    let p = &images[0].pixels;
    assert_eq!(p[0], [156, 156, 156, 140]);
    assert_eq!(p[4], p[0]);
    assert_eq!(p[8], [148, 148, 148, 132]);
    assert_eq!(p[6 * 15 + 14], [142, 142, 142, 138]);
    assert!(read_lz(&sgd, &[&level[..3]], 15, 7).is_err());
    sgd[32] = 1;
    assert!(read_lz(&sgd, &[&level], 15, 7).is_err());
}
