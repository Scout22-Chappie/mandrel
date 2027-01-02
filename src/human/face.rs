use super::*;
fn azimuth() -> [Q; 9] {
    [
        ZERO,
        (num(10) / num(100)),
        (num(25) / num(100)),
        (num(415) / num(1000)),
        (num(59) / num(100)),
        (num(826) / num(1000)),
        (num(105) / num(100)),
        (num(131) / num(100)),
        HALF,
    ]
}
fn az(i: usize) -> Q {
    match i {
        0..=8 => azimuth()[i],
        24..=31 => -azimuth()[32 - i],
        _ => num(i) * TAU / num(32),
    }
}
fn rim(grid: &[Ring], x: i32, w: i32, y: usize, h: usize) -> (Ring, Vec<Q>) {
    let mut ring = Ring::new();
    let mut angles = vec![];
    let mut push = |i: i32, j: usize| {
        ring.push(grid[y + j][(32 + x + i) as usize % 32]);
        angles.push((TWO * num(j) / num(h) - ONE).atan2(TWO * num(i) / num(w) - ONE));
    };
    for i in 0..w {
        push(i, 0);
    }
    for j in 0..h {
        push(w, j);
    }
    for i in (1..=w).rev() {
        push(i, h);
    }
    for j in (1..=h).rev() {
        push(0, j);
    }
    (ring, angles)
}
fn inset(
    c: &mut Surface,
    mut border: Ring,
    a: Vec<Q>,
    layers: usize,
    shape: impl Fn(usize, Q) -> V,
) {
    for j in 0..layers {
        let inner = c.ring(a.len(), |_, i| shape(j, a[i]));
        let key = c.key();
        if layers == 8 && j >= 5 {
            c.last += 22;
            for i in 0..border.len() {
                let k = (i + 1) % border.len();
                c.f.push((
                    key + i as u32,
                    vec![border[i], border[k], inner[k], inner[i]],
                ));
            }
        } else {
            c.join(&border, &inner, key, 0);
        }
        border = inner;
    }
    if layers == 8 {
        let n = border.len();
        let key = c.key();
        // Cross the oral fissure transversely instead of fanning a nonplanar cap.
        let at = |j: usize| border[(10 + j) % n];
        for i in 0..n / 2 - 1 {
            c.f.push((key, vec![at(i), at(i + 1), at(n - 2 - i), at(n - 1 - i)]));
        }
    } else {
        c.cap(border, false, ZERO);
    }
}
fn globe(h: &Head) -> Q {
    num(86) - h.orbit_depth_mm
}
fn eye_pt(h: &Head, s: Q, x: Q, y: Q, r: Q) -> V {
    v(
        s * h.eye_spacing_mm * MID + x,
        num(1625) + y + (num(95) / num(1000)) * s * x,
        globe(h) + (r * r - x * x - y * y).max(num(1) / num(10)).sqrt()
            - (num(16) / num(100)) * x * s,
    )
}
fn eye_loop(h: &Head, s: Q, i: usize, a: Q) -> V {
    let (sin, cos) = a.sin_cos();
    let upper = sin > ZERO;
    let (width, lift, drop) = [
        (num(22), num(22), num(16)),
        (num(20), num(16), num(12)),
        (num(18), num(11), num(9)),
        (
            (num(167) / num(10)),
            (num(88) / num(10)),
            (num(76) / num(10)),
        ),
        (
            (num(161) / num(10)),
            (num(78) / num(10)),
            (num(66) / num(10)),
        ),
        (
            (num(157) / num(10)),
            (num(69) / num(10)),
            (num(605) / num(100)),
        ),
        ((num(152) / num(10)), (num(58) / num(10)), num(5)),
        (
            (num(149) / num(10)),
            (num(52) / num(10)),
            (num(445) / num(100)),
        ),
        (
            (num(144) / num(10)),
            (num(49) / num(10)),
            (num(42) / num(10)),
        ),
        (num(12), (num(36) / num(10)), num(3)),
    ][i];
    let x = width * cos;
    let y = (if upper { lift } else { drop }) * sin * (ONE - (num(36) / num(100)) * cos * cos);
    let mut p = eye_pt(h, s, x, y, num(1685) / num(100));
    let brow = num(107) - (num(84) / num(10000)) * p.x * p.x;
    let cheek = num(102) - (num(81) / num(10000)) * p.x * p.x;
    let rim = eye_pt(
        h,
        s,
        (num(149) / num(10)) * cos,
        (if upper {
            num(52) / num(10)
        } else {
            num(445) / num(100)
        }) * sin
            * (ONE - (num(36) / num(100)) * cos * cos),
        num(1685) / num(100),
    )
    .z;
    p.z = match i {
        0 => {
            if upper {
                brow + (num(14) / num(10))
            } else {
                cheek
            }
        }
        1 => {
            if upper {
                brow + (num(16) / num(10))
            } else {
                cheek + (num(16) / num(10))
            }
        }
        2 => {
            if upper {
                brow - (num(57) / num(10))
            } else {
                cheek - MID
            }
        }
        3 => rim + if upper { num(7) / num(10) } else { MID },
        4 => {
            rim + if upper {
                -(num(24) / num(100))
            } else {
                num(25) / num(100)
            }
        }
        5 => rim + (num(135) / num(100)),
        6 => rim + (num(215) / num(100)),
        7 => rim + (num(192) / num(100)),
        8 => rim - (num(65) / num(100)),
        _ => globe(h) - num(3) - x * s * (num(1) / num(10)),
    };
    p
}
fn oral(h: &Head, c: &mut Surface, grid: &[Ring], portrait: bool) {
    let (b, a) = rim(grid, -4, 8, 2, 4);
    if portrait {
        let n = c.p.len() + 3 * a.len();
        for (name, index) in [
            ("labiale_inf", 4),
            ("labiale_sup", 16),
            ("cheilion_l", 10),
            ("cheilion_r", 22),
        ] {
            c.mark(name, n + index);
        }
        c.mark("stomion", n + 4 * a.len() + 4);
    }
    inset(c, b, a, 8, |i, t| {
        let (u, w) = t.sin_cos();
        let (width, up, down) = [
            (num(36), num(14), num(16)),
            (num(32), num(11), num(12)),
            (num(28), num(8), num(8)),
            (num(25), num(6), num(6)),
            (num(24), num(4), (num(47) / num(10))),
            (num(23), (num(19) / num(10)), (num(21) / num(10))),
            (num(22), (num(7) / num(10)), (num(85) / num(100))),
            (num(20), (num(34) / num(100)), (num(36) / num(100))),
        ][i];
        let x = w * width * h.mouth_width_mm / num(49);

        let bow =
            gauss(x.abs() - num(5), num(4)) - (num(72) / num(100)) * gauss(x, num(38) / num(10));
        if portrait {
            let (rise, fall) = [
                ((num(139) / num(10)), (num(158) / num(10))),
                ((num(122) / num(10)), num(14)),
                ((num(101) / num(10)), (num(122) / num(10))),
                ((num(806) / num(100)), (num(1102) / num(100))),
                ((num(613) / num(100)), (num(74) / num(10))),
                ((num(31) / num(10)), (num(38) / num(10))),
                ((num(12) / num(10)), (num(126) / num(100))),
                ((num(42) / num(100)), (num(48) / num(100))),
            ][i];
            let y = (num(15595) / num(10))
                + u * (if u > ZERO {
                    rise + (num(74) / num(100)) * bow
                } else {
                    fall
                }) * (ONE - (num(35) / num(100)) * w * w)
                - (num(24) / num(100)) * w * w
                + (num(16) / num(100)) * bow;
            let z = (num(1006) / num(10)) - (num(105) / num(10000)) * x * x
                + [
                    (num(1) / num(10)),
                    (num(12) / num(10)),
                    (num(26) / num(10)),
                    (num(40) / num(10)),
                    (num(638) / num(100)),
                    (num(75) / num(10)),
                    (num(604) / num(100)),
                    (num(446) / num(100)),
                ][i] * u.abs()
                + (num(54) / num(100)) * bow * u.max(ZERO)
                + (num(92) / num(100))
                    * gauss(x, num(46) / num(10))
                    * gauss(y - num(1562), num(285) / num(100));
            return v(x, y, z);
        }
        let y = (num(15625) / num(10))
            + u * (if u > ZERO {
                up + bow * (num(135) / num(100))
            } else {
                down
            }) * (ONE - (num(48) / num(100)) * w * w)
            - (num(16) / num(10)) * w * w
            + (num(55) / num(100)) * bow;
        let z = num(102) - (num(8) / num(1000)) * x * x
            + [
                (num(1) / num(10)),
                (num(11) / num(10)),
                (num(14) / num(10)),
                num(3),
                (num(57) / num(10)),
                (num(61) / num(10)),
                num(4),
                (num(3) / num(10)),
            ][i] * u.abs()
            + if u > ZERO {
                (num(125) / num(100)) * bow
            } else {
                ZERO
            }
            - num(3) * gauss(x.abs() - num(24), num(4));
        v(x, y, z)
    });
    let (b, a) = rim(grid, -3, 6, 6, 3);
    if portrait {
        let n = c.p.len() + 2 * a.len();
        c.mark("ala_l", n + 7);
        c.mark("ala_r", n + 17);
    }
    inset(c, b, a, 6, |i, t| {
        let (u, w) = t.sin_cos();
        let x = [
            num(23),
            num(19),
            (num(166) / num(10)),
            num(14),
            num(10),
            num(6),
        ][i] * w;
        let y = num(1592)
            + [
                (num(116) / num(10)),
                (num(102) / num(10)),
                (num(88) / num(10)),
                (num(71) / num(10)),
                num(5),
                (num(26) / num(10)),
            ][i] * u
            - (num(15) / num(10)) * w * w;
        let wing = gauss(x.abs() - num(12), num(48) / num(10)) * gauss(y - num(1588), num(5));
        let nostril =
            gauss(x.abs() - num(8), num(34) / num(10)) * gauss(y - num(1585), num(28) / num(10));
        let tip = gauss(x, num(116) / num(10)) * gauss(y - num(1594), num(118) / num(10));
        let bridge = gauss(x, num(78) / num(10)) * gauss(y - num(1606), num(16));
        if portrait {
            let x = [
                (num(252) / num(10)),
                (num(2325) / num(100)),
                (num(2113) / num(100)),
                (num(164) / num(10)),
                (num(1035) / num(100)),
                (num(535) / num(100)),
            ][i] * w;
            let y = num(1592)
                + [
                    (num(1216) / num(100)),
                    (num(105) / num(10)),
                    (num(88) / num(10)),
                    (num(70) / num(10)),
                    (num(48) / num(10)),
                    (num(245) / num(100)),
                ][i] * u
                - (num(155) / num(100)) * w * w;
            let root = gauss(x, num(104) / num(10)) * gauss(y - num(1605), num(156) / num(10));
            let bulb = gauss(x, num(120) / num(10)) * gauss(y - num(1592), num(109) / num(10));
            let ala = gauss(x.abs() - (num(141) / num(10)), num(59) / num(10))
                * gauss(y - (num(15886) / num(10)), num(6));
            let naris = gauss(x.abs() - (num(104) / num(10)), num(45) / num(10))
                * gauss(y - (num(15858) / num(10)), num(24) / num(10));
            return v(
                x,
                y,
                num(101) - (num(64) / num(10000)) * x * x
                    + h.nose_projection_mm
                        * ((num(765) / num(1000)) * bulb
                            + (num(48) / num(100)) * root
                            + (num(52) / num(100)) * ala
                            - (num(29) / num(100)) * naris)
                    - (num(85) / num(100))
                        * gauss(x.abs() - (num(204) / num(10)), num(25) / num(10))
                        * gauss(y - num(1588), num(7)),
            );
        }
        v(
            x,
            y,
            num(101) - (num(7) / num(1000)) * x * x
                + h.nose_projection_mm
                    * ((num(83) / num(100)) * tip
                        + (num(53) / num(100)) * bridge
                        + (num(61) / num(100)) * wing
                        - (num(4) / num(10)) * nostril)
                - gauss(x.abs() - num(17), TWO) * num(3),
        )
    });
}
pub(super) fn skull(h: &Head, c: &mut Surface, neck: &Ring) {
    skull_base(h, c, neck, None)
}
pub(super) fn skull_base(h: &Head, c: &mut Surface, neck: &Ring, blink: Option<Q>) {
    // Angles are non-uniformly distributed around the zygoma and brow.
    // Separate front, gonial and nuchal trajectories make the jaw undersurface
    // climb toward the mastoid and blend into the rear cervical arc.
    let mut grid = Vec::<Ring>::new();
    let chin = h.chin_mm;
    for (i, [front, side, back, width, muzzle, nape]) in [
        [
            chin - num(8),
            num(1524),
            num(1530),
            num(51),
            num(71),
            num(57),
        ],
        [chin, num(1548), num(1552), num(57), num(97), num(72)],
        [num(1542), num(1559), num(1569), num(64), num(102), num(84)],
        [num(1552), num(1566), num(1578), num(67), num(99), num(90)],
        [num(1563), num(1573), num(1586), num(69), num(100), num(94)],
        [num(1571), num(1580), num(1594), num(70), num(100), num(97)],
        [num(1578), num(1586), num(1601), num(71), num(102), num(99)],
        [num(1586), num(1593), num(1608), num(74), num(102), num(101)],
        [num(1596), num(1601), num(1614), num(76), num(101), num(103)],
        [num(1606), num(1610), num(1621), num(78), num(101), num(104)],
        [num(1616), num(1619), num(1628), num(79), num(99), num(105)],
        [num(1626), num(1627), num(1636), num(79), num(102), num(106)],
        [num(1640), num(1639), num(1646), num(79), num(105), num(106)],
        [num(1653), num(1651), num(1657), num(80), num(101), num(105)],
        [num(1671), num(1671), num(1673), num(79), num(98), num(103)],
        [num(1691), num(1693), num(1694), num(74), num(91), num(96)],
        [num(1712), num(1714), num(1713), num(66), num(79), num(83)],
        [num(1731), num(1732), num(1731), num(53), num(61), num(67)],
        [num(1746), num(1746), num(1746), num(35), num(37), num(45)],
        [num(1754), num(1754), num(1754), num(17), num(16), num(26)],
    ]
    .into_iter()
    .enumerate()
    {
        let row = c.ring(32, |_, j| {
            let t = az(j);
            let f = t.cos();
            if blink.is_some() && i <= 5 {
                // Each gonial station travels up the mandibular border.
                // The chin turns underneath the body before the neck return.
                let (fw, fy, fz, sy) = [
                    (num(49), -num(104), num(72), -num(82)),
                    (num(57), -num(113), num(93), -num(68)),
                    (num(62), -num(84), num(103), -num(59)),
                    (num(65), -num(73), num(101), -num(54)),
                    (num(68), -num(62), num(101), -num(49)),
                    (num(70), -num(54), num(101), -num(44)),
                ][i];
                let x = fw * t.sin() * h.width_mm / num(154);
                let z = if f > ZERO {
                    -num(5) + (fz + num(5)) * f
                } else {
                    -num(5) + (nape * h.occiput_depth_mm / num(106) - num(5)) * f
                };
                let profile = if i < 2 {
                    positive_power(f.max(ZERO), num(119) / num(100))
                } else {
                    positive_power(f.max(ZERO), num(25) / num(10))
                };
                // The posterior station must rise from the nape into the skull.
                let posterior = [-num(81), -num(71), -num(57), -num(47), -num(39), -num(31)][i];
                let y = sy + (fy - sy) * profile + (posterior - sy) * (-f).max(ZERO);
                return v(x, num(1625) + y, z);
            }
            let x = width * t.sin() * h.width_mm / num(160);
            let jaw = if i < 3 {
                positive_power(f.max(ZERO), num(23) / num(10))
            } else {
                f.max(ZERO).powi(5)
            };
            let y = side + (front - side) * jaw + (back - side) * (-f).max(ZERO);
            let a = x.abs();
            let relief = gauss(x, num(9))
                * gauss(y - num(1607), num(23))
                * h.nose_projection_mm
                * (num(62) / num(100))
                + gauss(x, num(9)) * gauss(y - num(1621), num(21)) * num(4)
                + gauss(a - num(39), num(24)) * gauss(y - num(1603), num(18)) * num(7)
                + gauss(a - num(4), num(28) / num(10)) * gauss(y - num(1575), num(6)) * TWO
                - gauss(a - num(46), num(15)) * gauss(y - num(1561), num(21)) * num(3);
            let z = if f > ZERO {
                -num(5) + (muzzle + num(5)) * f + relief * f
            } else {
                -num(5) + (nape * h.occiput_depth_mm / num(106) - num(5)) * f
            };
            v(x, y, z)
        });
        if i == 1 {
            c.mark("chin", row[0]);
            c.mark("jaw", row[7]);
            if blink.is_some() {
                c.mark("gonion", row[8]);
            }
        }
        if i == 13 {
            c.mark("temple_l", row[8]);
            c.mark("temple_r", row[24]);
        }
        if i == 19 {
            c.mark("crown", row[0]);
        }
        c.mark(format!("nape{i}"), row[16]);
        if i == 0 {
            c.mark("submental", row[0]);
        }
        let prev = if i == 0 { neck } else { &grid[i - 1] };
        let key = c.key();
        let back_key = c.key();
        // Split strips at contour windows to keep every LSCM chart a disk.
        for j in 0..32 {
            let x = if j < 16 { j as i32 } else { j as i32 - 32 };
            if (3..=6).contains(&i) && (-4..4).contains(&x)
                || (7..=9).contains(&i) && (-3..3).contains(&x)
                || (10..=13).contains(&i) && ((-5..-1).contains(&x) || (1..5).contains(&x))
            {
                continue;
            }
            let k = if (10..=13).contains(&i) && (-1..1).contains(&x) {
                back_key + 1
            } else if !(-8..8).contains(&x) {
                back_key
            } else {
                key + u32::from(x >= 0)
            };
            let b = (j + 1) % 32;
            c.f.push((k, vec![prev[j], prev[b], row[b], row[j]]));
        }
        grid.push(row);
    }
    c.cap(grid.last().unwrap().clone(), false, ZERO);
    for (s, _) in sides() {
        let (b, a) = rim(&grid, if s < ZERO { -5 } else { 1 }, 4, 9, 4);
        if let Some(w) = blink {
            super::portrait::orbit(c, b, a, s, h.eye_spacing_mm * MID, w);
        } else {
            inset(c, b, a, 10, |i, t| eye_loop(h, s, i, t));
        }
    }
    oral(h, c, &grid, blink.is_some());
}
pub(super) fn features(h: &Head, out: &mut Output) {
    for (s, tag) in sides() {
        for (name, material, r) in [
            ("iris", "sclera", (num(163) / num(10))),
            ("cornea", "cornea", (num(1681) / num(100))),
        ] {
            let mut eye = Surface {
                last: 10,
                ..Default::default()
            };
            let mut a: Ring = vec![];
            for k in 1..=15 {
                let t = num(k) * PI / num(16);
                let b = eye.ring(24, |q, _| {
                    let x = r * t.sin() * q.sin();
                    let y = -r * t.cos();
                    v(
                        h.eye_spacing_mm * MID * s + x,
                        num(1625) + y + (num(95) / num(1000)) * s * x,
                        globe(h) + r * t.sin() * q.cos() - (num(16) / num(100)) * s * x,
                    )
                });
                if k == 1 {
                    eye.cap(b.clone(), true, ZERO);
                } else {
                    eye.join(&a, &b, 2 + 2 * ((k - 2) / 5), 6);
                }
                a = b;
            }
            eye.last = 12;
            eye.cap(a, false, ZERO);
            out.tissue(&format!("{name}_{tag}"), material, eye, 2);
        }
        let mut lashes = Surface::default();
        let mut crease = Surface::default();
        for upper in [true, false] {
            let mut path = vec![];
            for k in 0..=22 {
                let a = PI * num(k) / num(22);
                let b = if upper { a } else { -a };
                let lift = if upper {
                    num(33) / num(100)
                } else {
                    -(num(24) / num(100))
                };
                path.push((
                    eye_loop(h, s, 7, b) + v(ZERO, lift, -(num(14) / num(100))),
                    if upper {
                        num(55) / num(100)
                    } else {
                        num(3) / num(10)
                    },
                    (num(53) / num(100)),
                ));
            }
            lashes.tube(&path, V::Y, 8, num(82) / num(100), ZERO);
        }
        let fold: Vec<_> = (1..=19)
            .map(|k| {
                let a = PI * num(k) / num(20);
                (
                    eye_loop(h, s, 4, a) + v(ZERO, num(13) / num(100), num(75) / num(100)),
                    (num(18) / num(100)),
                    (num(35) / num(100)),
                )
            })
            .collect();
        crease.tube(&fold, V::Y, 6, num(9) / num(10), ZERO);
        out.tissue(&format!("fold_{tag}"), "rose", crease, 1);
        out.tissue(&format!("lash_{tag}"), "umber", lashes, 1);
        let mut tear = Surface::default();
        let at = eye_pt(
            h,
            s,
            -s * (num(1385) / num(100)),
            -(num(17) / num(100)),
            num(1725) / num(100),
        );
        tear.tube(
            &[
                (at - V::X * (num(14) / num(10)), (num(3) / num(10)), MID),
                (at, (num(148) / num(100)), (num(16) / num(10))),
                (
                    at + V::X * (num(14) / num(10)),
                    (num(6) / num(10)),
                    (num(8) / num(10)),
                ),
            ],
            V::Y,
            10,
            ONE,
            ZERO,
        );
        out.tissue(&format!("canthus_{tag}"), "rose", tear, 2);
        let mut brow = Surface::default();
        for line in 0..4 {
            let path: Vec<_> = (0..=17)
                .map(|i| {
                    let u = num(i) / num(17);
                    let x = num(13) + num(42) * u + (num(54) / num(100)) * num(line);
                    let y = (num(16397) / num(10)) + (num(51) / num(10)) * (PI * u).sin()
                        - (num(16) / num(10)) * u
                        + num(line) * ((num(148) / num(100)) - (num(88) / num(100)) * u);
                    (
                        v(
                            s * x,
                            y,
                            num(105)
                                - (num(87) / num(10000)) * x * x
                                - num(6) * u.powi(5)
                                - (num(41) / num(100)) * num(line),
                        ),
                        (num(134) / num(100)) - (num(68) / num(100)) * u,
                        (num(186) / num(100)) - (num(72) / num(100)) * u,
                    )
                })
                .collect();
            brow.tube(&path, V::Y, 6, ONE, ZERO);
        }
        out.tissue(&format!("brow_{tag}"), "umber", brow, 2);
        let mut ear = Surface::default();
        let x = h.width_mm * MID - TWO;
        for path in [
            vec![
                (ZERO, num(1581), -ONE, num(6), num(5)),
                (num(3), num(1590), ZERO, num(9), num(11)),
                (num(5), num(1613), -TWO, num(10), num(15)),
                (num(6), num(1630), -num(5), num(8), num(16)),
                (num(7), num(1642), -num(6), num(7), num(12)),
            ],
            vec![
                (num(9), num(1588), TWO, TWO, TWO),
                (num(15), num(1599), -num(12), num(4), num(4)),
                (
                    num(17),
                    num(1626),
                    -num(19),
                    (num(44) / num(10)),
                    (num(45) / num(10)),
                ),
                (num(16), num(1643), -num(15), (num(44) / num(10)), num(5)),
                (num(12), num(1649), -num(4), num(5), num(5)),
                (num(11), num(1645), num(10), num(4), num(4)),
                (num(10), num(1634), num(13), num(4), num(4)),
                (
                    num(12),
                    num(1621),
                    num(7),
                    (num(23) / num(10)),
                    (num(23) / num(10)),
                ),
            ],
            vec![
                (num(11), num(1595), num(3), num(3), num(3)),
                (num(16), num(1605), -num(5), num(4), num(3)),
                (num(16), num(1618), -num(9), (num(36) / num(10)), num(3)),
                (num(14), num(1633), ONE, TWO, TWO),
            ],
            vec![
                (num(12), num(1604), num(10), TWO, TWO),
                (num(17), num(1611), num(9), num(4), num(4)),
                (num(13), num(1617), num(10), num(3), num(3)),
            ],
        ] {
            ear.tube(
                &path
                    .into_iter()
                    .map(|(dx, y, z, w, r)| (v(s * (x + dx), y, z), w, r))
                    .collect::<Vec<_>>(),
                V::X,
                12,
                ONE,
                ZERO,
            );
        }
        out.tissue(&format!("ear_{tag}"), "dermis", ear, 2);
    }
}
