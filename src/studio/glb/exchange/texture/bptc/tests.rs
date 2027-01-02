use super::*;

#[test]
fn invalid_headers_and_out_of_domain_texels() {
    for mode in [19, 23, 27, 31] {
        assert!(decode(&[mode; 16], 6).is_err());
        assert!(decode(&[mode; 16], 8).is_err());
    }
    assert!(decode(&[0; 16], 7).is_err());
    assert!(decode(&[3; 15], 6).is_err());
    assert!(decode(&[3; 17], 7).is_err());
    assert!(decode(&(15u128 | 1 << 39).to_le_bytes(), 8).is_err());
    let mut hdr = [[0, 0, 0, 0x3c00]; 16];
    for invalid in [0x7c00, 0xfc00, 0x7e01, 0x10001] {
        hdr[15][1] = invalid;
        assert!(encode(&hdr, 8).is_err());
    }
    hdr[15][1] = 0x8001;
    assert!(encode(&hdr, 6).is_err());
    hdr[7][3] = 0;
    assert!(encode(&hdr, 8).is_err());
    assert!(encode(&[[0, 0, 256, 0]; 16], 7).is_err());
}

#[test]
fn bc6h_two_region_blue_sign_and_unsigned_wrap() {
    // Partition 0, all endpoints zero except the top bit of B3. Select
    // endpoint 3 at texel 2. Mode 30 is absolute rather than differential.
    for (mode, bit, signed, unsigned) in [
        (0u128, 4, 1023, 31263),
        (1, 33, 16120, 23932),
        (2, 76, 263, 31627),
        (6, 76, 263, 31627),
        (10, 75, 511, 31503),
        (14, 34, 2046, 30783),
        (18, 34, 4092, 29822),
        (22, 34, 4092, 29822),
        (26, 33, 8060, 27838),
        (30, 33, 31743, 16120),
    ] {
        let block = (mode | 1u128 << bit | 7u128 << 87).to_le_bytes();
        for (bc, blue) in [(6, unsigned), (8, 0x8000 | signed)] {
            let mut expected = [[0, 0, 0, 0x3c00]; 16];
            expected[2][2] = blue;
            assert_eq!(
                decode(&block, bc).unwrap(),
                expected,
                "mode {mode}, BC {bc}"
            );
        }
    }
}

#[test]
fn bc6h_single_region_reverse_bits_and_interpolation() {
    // The high bits of R0 run backwards from bit 44. R1 is a delta of -1.
    for (mode, mask, a, b) in [
        (7u128, 511, 15879, 15864),
        (11, 255, 7939, 7932),
        (15, 15, 496, 495),
    ] {
        let word = mode | 1 << 44 | (mask as u128) << 35 | 15 << 68;
        let decoded = decode(&word.to_le_bytes(), 6).unwrap();
        assert_eq!(decoded[0], [a, 0, 0, 0x3c00]);
        assert_eq!(decoded[1], [b, 0, 0, 0x3c00]);
    }
    let word = 3u128 | 1023 << 5 | 1 << 35 | 15 << 68 | 8 << 72;
    let decoded = decode(&word.to_le_bytes(), 8).unwrap();
    assert_eq!(decoded[0][0], 0x805d);
    assert_eq!(decoded[1][0], 93);
    assert_eq!(decoded[2][0], 5);
}

#[test]
fn bc7_partitions_anchors_and_shared_parity() {
    let read = |word: u128| decode(&word.to_le_bytes(), 7).unwrap();
    let black = [0, 0, 0, 255];
    let mode0 = read(1 | 15 << 5 | 15 << 69 | 1 << 77 | 1 << 81 | 7 << 93);
    assert_eq!(mode0[1], [255, 8, 8, 255]);
    assert_eq!(mode0[4], black);
    assert_eq!(mode0[9], [8, 8, 255, 255]);
    let mode1 = read(2 | 17 << 2 | 63 << 20 | 1 << 81 | 7 << 89);
    assert_eq!(mode1[1], [255, 2, 2, 255]);
    assert_eq!(mode1[3], [2, 2, 2, 255]);
    let mode2 = read(4 | 63 << 3 | 31 << 89 | 3 << 114);
    assert_eq!(mode2[8], [0, 0, 255, 255]);
    assert_eq!(mode2[9], black);
    let mode3 = read(8 | 13 << 4 | 127 << 52 | 1 << 96 | 3 << 117);
    assert_eq!(mode3[8], [1, 255, 1, 255]);
    assert_eq!(mode3[10], black);
    let mode7 = read(128 | 63 << 8 | 31 << 84 | 1 << 96 | 3 << 107);
    assert_eq!(mode7[1], [4, 4, 4, 255]);
    assert_eq!(mode7[5], [0; 4]);
}

#[test]
fn bc7_rotation_selection_and_rgba_weights() {
    let read = |word: u128| decode(&word.to_le_bytes(), 7).unwrap();
    let mode4 =
        read(16 | 1 << 5 | 1 << 7 | 31 << 13 | 31 << 23 | 31 << 28 | 63 << 44 | 3 << 51 | 7 << 86);
    assert_eq!(mode4[1], [255, 0, 255, 0]);
    assert_eq!(mode4[2], [0, 255, 0, 255]);
    let mode5 = read(32 | 3 << 6 | 127 << 15 | 255 << 58 | 1 << 67 | 2 << 98);
    assert_eq!(mode5[1], [84, 0, 171, 0]);
    let mode6 = read(64 | 127 << 14 | 127 << 56 | 1 << 64 | 15 << 68 | 8 << 72);
    assert_eq!(mode6[1], [255, 1, 1, 255]);
    assert_eq!(mode6[2], [135, 1, 1, 135]);
}

#[test]
fn bc6h_preserves_hdr_extremes_and_fits_gradients() {
    for (bc, sign) in [(6, 0), (8, 0x8000)] {
        let constant = [[1, sign | 0x7bff, sign | 0x3c00, 0x3c00]; 16];
        assert_eq!(
            decode(&encode(&constant, bc).unwrap(), bc).unwrap(),
            constant
        );
        let px = std::array::from_fn(|i| {
            let v = ((i as u32 + 14) % 16) * 64;
            [0x3800 + v, sign | (0x4200 - v), 0x4400, 0x3c00]
        });
        let block = encode(&px, bc).unwrap();
        for (actual, expected) in decode(&block, bc).unwrap().iter().zip(px) {
            assert_eq!(actual[3], 0x3c00);
            for c in 0..3 {
                assert!(actual[c].abs_diff(expected[c]) <= 64);
            }
        }
    }
}

#[test]
fn bc7_fits_correlated_and_independent_planes() {
    let px = std::array::from_fn(|i| {
        let x = (i as u32 + 14) % 16 * 17;
        [255 - x, x, 255 - x, 255]
    });
    for (actual, expected) in decode(&encode(&px, 7).unwrap(), 7).unwrap().iter().zip(px) {
        assert_eq!(actual[3], 255);
        for c in 0..3 {
            assert!(actual[c].abs_diff(expected[c]) <= 4);
        }
    }
    let ramp = [0, 84, 171, 255];
    let grid = std::array::from_fn(|i| {
        let x = ramp[i % 4];
        [x, x, x, ramp[i / 4]]
    });
    assert_eq!(decode(&encode(&grid, 7).unwrap(), 7).unwrap(), grid);
}
