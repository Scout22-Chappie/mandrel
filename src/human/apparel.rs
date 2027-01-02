use super::body::{arm, arms, lower, trunk, trunk_table};
use super::*;

fn band(c: &mut Surface, n: usize, rows: usize, shape: impl Fn(usize, Q) -> V, thickness: Q) {
    let mut prev = vec![];
    let key = c.key();
    for i in 0..rows {
        let r = c.ring(n, |a, _| shape(i, a));
        if i > 0 {
            c.join(&prev, &r, key, n / 4);
        }
        prev = r;
    }
    c.thicken(thickness);
}
fn jacket(p: &Pattern, out: &mut Output, o: Q, outer: bool) {
    let mut c = Surface::default();
    let mut rings = trunk(p, &mut c, 3, 14, o);
    for (s, _) in sides() {
        arms(p, &mut c, &rings, 3, s, o);
    }
    let key = c.key();
    for (y, r, d) in [
        (num(1477), num(64), num(59)),
        (num(1491), num(60), num(57)),
        (num(1502), num(58), num(56)),
    ] {
        let row = c.ring(32, |a, _| {
            let front = a.cos().max(ZERO);
            let fold = gauss(a.sin().abs() - (num(43) / num(100)), num(24) / num(100)) * front;
            let gap = front.powi(9);
            let lift = if outer {
                (y - num(1470)) * (num(83) / num(100))
            } else {
                (y - num(1470)) * (num(38) / num(100))
            };
            v(
                (r + o + fold * num(6)) * a.sin(),
                y - lift * gap - (if outer { ZERO } else { ONE }),
                -num(6) + (d + o + fold * num(9)) * a.cos(),
            )
        });
        c.join(rings.last().unwrap(), &row, key, 8);
        rings.push(row);
    }
    c.thicken(if outer { num(4) } else { num(24) / num(10) });
    out.piece(
        if outer { "windbreaker" } else { "liner" },
        if outer { "ripstop" } else { "thermal" },
        c,
        2,
        None,
    );
}
// Piecewise interpolation of the fabric meridian for the strap and pocket
// sewing lines in the front panel's coordinates.
fn chest(p: &Pattern, x: Q, y: Q) -> Q {
    let i = trunk_table().partition_point(|r| r[0] < y).clamp(4, 13);
    let meridian = |j: usize| {
        let [h, w, r, z] = trunk_table()[j];
        let o = p.uniform.ease_mm;
        let w = w * (ONE + (p.chest_scale - ONE) * gauss(h - num(1250), num(175)))
            + o
            + (p.shoulder_width_mm - num(424)) * MID * gauss(h - num(1387), num(55));
        let f = (ONE - (x / w).powi(2)).max(num(8) / num(100)).sqrt();
        let fold = p.uniform.fold_depth_mm
            * gauss(h - num(1070), num(88))
            * (h * (num(81) / num(1000)) + num(3) * (x / w).atan2(f)).sin();
        z + f
            * (o + r * (ONE + (p.chest_scale - ONE) * gauss(h - num(1250), num(175)))
                + fold
                + num(8) * gauss(x.abs() - num(74), num(48)) * gauss(h - num(1300), num(70)))
    };
    let t = (y - trunk_table()[i - 1][0]) / (trunk_table()[i][0] - trunk_table()[i - 1][0]);
    let a = meridian(i - 1);
    let b = meridian(i);
    a + (b - a) * t
}
fn panel(c: &mut Surface, n: usize, m: usize, f: impl Fn(Q, Q) -> V) {
    let key = c.key();
    let mut prev = vec![];
    for i in 0..=m {
        let row: Vec<_> = (0..=n)
            .map(|j| c.vertex(f(TWO * num(j) / num(n) - ONE, num(i) / num(m))))
            .collect();
        if i > 0 {
            for j in 0..n {
                c.f.push((key, vec![prev[j], prev[j + 1], row[j + 1], row[j]]));
            }
        }
        prev = row;
    }
}
fn patch(c: &mut Surface, n: usize, m: usize, f: impl Fn(Q, Q) -> V, depth: Q) {
    panel(c, n, m, f);
    let inner = c.p.iter().map(|q| *q - V::Z * depth).collect();
    c.lining(inner, num(67) / num(100));
}
fn pocket(p: &Pattern, out: &mut Output, id: &str, x: Q, y: Q, w: Q, h: Q) {
    let mut pouch = Surface::default();
    let map = |u: Q, t: Q, layer: Q| {
        let x = x + w * u * (ONE - (num(75) / num(1000)) * (TWO * t - ONE).powi(8));
        let y = y + h * t + num(5) * u * u;
        v(
            x,
            y,
            chest(p, x, y) + layer + num(4) * (ONE - u * u) * (PI * t).sin(),
        )
    };
    patch(&mut pouch, 10, 12, |u, t| map(u, t, num(18)), num(11));
    out.piece(id, "storm", pouch, 2, None);
    let mut flap = Surface::default();
    patch(
        &mut flap,
        10,
        5,
        |u, t| map(u, (num(71) / num(100)) + (num(32) / num(100)) * t, num(25)),
        num(5),
    );
    out.piece(&format!("{id}_flap"), "ripstop", flap, 2, None);
    let mut stud = Surface::default();
    for u in [-(num(65) / num(100)), (num(65) / num(100))] {
        let q = map(u, num(82) / num(100), num(29));
        stud.tube(
            &[
                (q, num(5), num(5)),
                (q + V::Z * (num(26) / num(10)), num(5), num(5)),
            ],
            V::X,
            12,
            ONE,
            num(65) / num(100),
        );
    }
    out.piece(&format!("{id}_snaps"), "titanium", stud, 1, None);
}
fn harness(p: &Pattern, out: &mut Output) {
    let mut zip = Surface::default();
    patch(
        &mut zip,
        4,
        32,
        |u, t| {
            let y = num(1006) + num(395) * t;
            v(num(9) * u, y, chest(p, num(9) * u, y) + num(6))
        },
        num(3),
    );
    out.piece("zipper", "rubber", zip, 2, None);
    let mut teeth = Surface::default();
    for j in 0..46 {
        let y = num(1012) + (num(85) / num(10)) * num(j);
        let q = v(ZERO, y, chest(p, ZERO, y) + num(8));
        teeth.tube(
            &[
                (q - V::X * num(4), (num(18) / num(10)), ONE),
                (q + V::X * num(4), (num(18) / num(10)), ONE),
            ],
            V::Y,
            8,
            num(55) / num(100),
            MID,
        );
    }
    out.piece("zip_teeth", "gunmetal", teeth, 1, None);
    let w = p.uniform.strap_width_mm * MID;
    let strap = |u: Q, t: Q, d: Q| {
        let x = p.uniform.strap_offset_mm - num(125) + num(258) * t + u * (num(118) / num(100));
        let y = num(1013) + num(406) * t;
        let lift = num(6) * gauss(y - num(1206), num(70)) + num(3) * gauss(y - num(1418), num(32));
        v(x, y, chest(p, x, y) + d + lift)
    };
    let mut belt = Surface::default();
    // Continuous leather yoke. The return rolls over the shoulder seam
    // and follows the back meridian down to the opposite belt attachment.
    belt.key();
    let mut prior = vec![];
    for step in 0..=92 {
        let row: Vec<_> = (0..=8)
            .map(|i| {
                let u = w * (num(i) / num(4) - ONE);
                let point = if step <= 42 {
                    strap(u, num(step) / num(42), num(13))
                } else if step <= 50 {
                    let (x, y, z) = [
                        (num(139), num(1433), num(88)),
                        (num(142), num(1449), num(68)),
                        (num(143), num(1463), num(43)),
                        (num(143), num(1467), num(6)),
                        (num(143), num(1465), -num(33)),
                        (num(142), num(1459), -num(64)),
                        (num(140), num(1446), -num(88)),
                        (num(133), num(1419), -num(114)),
                    ][step - 43];
                    v(
                        x + u + p.uniform.strap_offset_mm,
                        y - (num(18) / num(100)) * u,
                        z,
                    )
                } else {
                    let t = num(92 - step) / num(42);
                    let x = p.uniform.strap_offset_mm - num(125)
                        + num(258) * t
                        + u * (num(118) / num(100));
                    let y = num(1013) + num(406) * t;
                    v(
                        x,
                        y,
                        -chest(p, x, y) - num(21) + num(12) * gauss(y - num(1260), num(110))
                            - num(18) * gauss(y - num(1406), num(51)),
                    )
                };
                belt.vertex(point)
            })
            .collect();
        if step > 0 {
            if matches!(step, 43 | 51) {
                belt.key();
            }
            for k in 0..8 {
                belt.f
                    .push((belt.last, vec![prior[k], prior[k + 1], row[k + 1], row[k]]));
            }
        }
        prior = row;
    }
    belt.thicken(num(4));
    out.piece("sling", "saddle", belt, 2, None);
    let mut stitch = Surface::default();
    for side in [-ONE, ONE] {
        for j in 0..63 {
            let t = (num(j) + (num(15) / num(100))) / num(63);
            if ((num(38) / num(100))..=(num(56) / num(100))).contains(&t) {
                continue;
            }
            let pos = |t| strap(side * (w - num(3)), t, num(1465) / num(100));
            stitch.tube(
                &[
                    (pos(t), (num(63) / num(100)), (num(53) / num(100))),
                    (
                        pos(t + (num(9) / num(1000))),
                        (num(63) / num(100)),
                        (num(53) / num(100)),
                    ),
                ],
                V::X,
                6,
                num(85) / num(100),
                num(4) / num(10),
            );
        }
    }
    out.piece("sling_stitches", "ochre", stitch, 1, None);
    let mut clip = Surface::default();
    let center = num(47) / num(100);
    for u in [-w - num(3), w + num(3)] {
        let rows: Vec<_> = (0..6)
            .map(|j| {
                (
                    strap(
                        u,
                        center - (num(57) / num(1000)) + num(j) * (num(228) / num(10000)),
                        num(20),
                    ),
                    (num(33) / num(10)),
                    (num(31) / num(10)),
                )
            })
            .collect();
        clip.tube(&rows, V::X, 8, num(43) / num(100), num(62) / num(100));
    }
    for k in [-ONE, ZERO, ONE] {
        let rows: Vec<_> = (0..7)
            .map(|j| {
                (
                    strap(
                        (w - (num(18) / num(10))) * (num(j) / num(3) - ONE),
                        center + (num(68) / num(1000)) * k,
                        num(22),
                    ),
                    num(3),
                    num(3),
                )
            })
            .collect();
        clip.tube(&rows, V::Y, 8, num(38) / num(100), num(57) / num(100));
    }
    out.piece("buckle", "titanium", clip, 2, None);
}
fn gloves(p: &Pattern, out: &mut Output, s: Q, tag: &str) {
    for (id, mat, rows, w) in [
        (
            "cuff",
            "storm",
            [
                (num(496), num(47)),
                (num(503), num(48)),
                (num(516), num(43)),
                (num(527), num(42)),
            ],
            num(4),
        ),
        (
            "wrist",
            "saddle",
            [
                (num(500), num(52)),
                (num(503), num(53)),
                (num(512), num(51)),
                (num(518), num(49)),
            ],
            num(3),
        ),
        (
            "glove",
            "rubber",
            [
                (num(527), num(38)),
                (num(536), num(39)),
                (num(543), num(40)),
                (num(549), num(42)),
            ],
            num(4),
        ),
    ] {
        let mut c = Surface::default();
        band(
            &mut c,
            16,
            4,
            |i, t| {
                arm(
                    p,
                    s,
                    rows[i].0,
                    rows[i].1 * s * t.sin(),
                    rows[i].1 * t.cos(),
                )
            },
            w,
        );
        out.piece(&format!("{id}_{tag}"), mat, c, 2, None);
    }
    let mut back = Surface::default();
    patch(
        &mut back,
        8,
        10,
        |u, t| {
            arm(
                p,
                s,
                num(550) + num(67) * t,
                s * (num(36) + num(4) * t) * u,
                num(29) - num(11) * u * u - num(6) * t + TWO * (u * num(12)).cos() * t,
            )
        },
        num(4),
    );
    let guard = format!("knuckles_{tag}");
    out.landmarks
        .mounts
        .insert(guard.clone(), format!("wrist_{tag}"));
    out.piece(&guard, "saddle", back, 2, None);
    for (j, u) in [-num(30), -num(10), num(10), num(30)]
        .into_iter()
        .enumerate()
    {
        let mut c = Surface::default();
        band(
            &mut c,
            12,
            4,
            |i, a| {
                let d = num(622) + num(i) * num(5);
                arm(
                    p,
                    s,
                    d,
                    u * (ONE + (num(19) / num(100)) * p.hands.spread * (d - num(609)) / num(83))
                        + s * (num(104) / num(10)) * a.sin(),
                    -num(3) * (u / num(30)).powi(2) + (num(111) / num(10)) * a.cos(),
                )
            },
            num(11) / num(10),
        );
        out.piece(&format!("finger_guard_{tag}{j}"), "rubber", c, 1, None);
    }
}
fn boots(out: &mut Output, s: Q, tag: &str) {
    let x = s * num(153);
    let mut foot = Surface::default();
    let mut last = vec![];
    let mut k = foot.key();
    for (i, [y, w, r, z]) in [
        [num(16), num(58), num(142), num(57)],
        [num(22), num(60), num(143), num(57)],
        [num(46), num(59), num(140), num(58)],
        [num(67), num(58), num(132), num(57)],
        [num(86), num(56), num(107), num(40)],
        [num(114), num(54), num(72), num(4)],
        [num(150), num(54), num(63), -num(3)],
        [num(176), num(61), num(68), -num(4)],
        [num(209), num(65), num(70), -num(4)],
        [num(219), num(66), num(71), -num(4)],
    ]
    .into_iter()
    .enumerate()
    {
        if i == 4 || i == 6 {
            k = foot.key();
        }
        let ring = foot.ring(24, |a, _| {
            oval(
                v(x, y, z),
                V::X * w,
                V::Z * r,
                a,
                if i < 5 {
                    num(73) / num(100)
                } else {
                    num(92) / num(100)
                },
            )
        });
        if i == 0 {
            foot.cap(ring.clone(), true, num(65) / num(100));
        } else {
            foot.join(&last, &ring, k, 6);
        }
        last = ring;
    }
    foot.thicken(num(4));
    out.piece(&format!("boot_{tag}"), "saddle", foot, 2, None);
    let mut sole = Surface::default();
    sole.tube(
        &[
            (v(x, ZERO, num(57)), num(59), num(142)),
            (v(x, num(6), num(57)), num(63), num(146)),
            (v(x, num(15), num(57)), num(61), num(144)),
        ],
        V::X,
        24,
        num(72) / num(100),
        num(72) / num(100),
    );
    out.piece(&format!("sole_{tag}"), "rubber", sole, 2, None);
    let mut rim = Surface::default();
    band(
        &mut rim,
        24,
        3,
        |i, a| {
            oval(
                v(x, num(196) + num(10) * num(i), -num(4)),
                V::X * num(71),
                V::Z * num(76),
                a,
                num(9) / num(10),
            )
        },
        num(3),
    );
    out.piece(&format!("boot_rim_{tag}"), "storm", rim, 2, None);
    let mut lace = Surface::default();
    let mut hooks = Surface::default();
    for j in 0..6 {
        for sign in [-ONE, ONE] {
            let path: Vec<_> = (0..=6)
                .map(|i| {
                    let a = num(i) / num(3) - ONE;
                    let y = num(118) + (num(126) / num(10)) * num(j) + (num(36) / num(10)) * a;
                    let z = num(72) + num(24) * gauss(y - num(108), num(20)) - num(6) * a * a
                        + sign * (num(31) / num(10));
                    (
                        v(x + sign * a * num(29), y, z),
                        (num(188) / num(100)),
                        (num(178) / num(100)),
                    )
                })
                .collect();
            lace.tube(&path, V::Y, 8, ONE, num(34) / num(100));
            let y = num(118) + (num(126) / num(10)) * num(j);
            let b = v(
                x + sign * num(35),
                y,
                num(65) + num(23) * gauss(y - num(107), num(20)),
            );
            hooks.tube(
                &[
                    (b - V::Z * num(3), (num(42) / num(10)), (num(44) / num(10))),
                    (b, (num(44) / num(10)), (num(46) / num(10))),
                    (
                        b + V::Z * (num(16) / num(10)),
                        (num(33) / num(10)),
                        (num(34) / num(10)),
                    ),
                ],
                V::Y,
                12,
                ONE,
                num(44) / num(100),
            );
        }
    }
    out.piece(&format!("hooks_{tag}"), "titanium", hooks, 1, None);
    out.piece(&format!("laces_{tag}"), "thermal", lace, 1, None);
}
pub(super) fn build(p: &Pattern, out: &mut Output) {
    jacket(p, out, p.uniform.ease_mm, true);
    jacket(p, out, num(10), false);
    out.regions.insert(
        "garment".into(),
        Region {
            part_id: "windbreaker".into(),
            charts: vec![],
        },
    );
    let mut pants = Surface::default();
    let waist = trunk(p, &mut pants, 0, 3, num(17));
    lower(p, &mut pants, &waist[0], num(17));
    pants.thicken(num(4));
    out.piece("trousers", "fatigue", pants, 2, None);
    let mut belt = Surface::default();
    band(
        &mut belt,
        32,
        4,
        |i, a| {
            oval(
                v(ZERO, num(968) + num(10) * num(i), -num(5)),
                V::X * num(186),
                V::Z * num(139),
                a,
                ONE,
            )
        },
        num(6),
    );
    out.piece("waistband", "rubber", belt, 2, None);
    pocket(p, out, "chest_R", -num(108), num(1223), num(48), num(108));
    pocket(
        p,
        out,
        "chest_L",
        p.uniform.pocket_x_mm,
        num(1217),
        num(36),
        num(95),
    );
    pocket(p, out, "utility_L", num(108), num(1040), num(35), num(116));
    harness(p, out);
    for (s, tag) in sides() {
        gloves(p, out, s, tag);
        boots(out, s, tag);
        // Pattern a gusset around the anterolateral thigh, using the same
        // transverse sections as the trousers. The return is normal to the cloth.
        let thigh = |u: Q, t: Q, layer: Q| {
            let h = num(657) + num(133) * t + num(4) * u * u;
            let b = (h - num(660)) / num(73);
            let x = num(117) - num(8) * b;
            let z = num(9) - num(6) * b;
            let r = num(83) + num(8) * b - num(5) * (b - ONE).max(ZERO)
                + layer
                + num(3) * (ONE - u * u) * (PI * t).sin();
            let angle = s * (num(96) / num(100))
                + u * (num(58) / num(100)) * (ONE - (num(5) / num(100)) * (TWO * t - ONE).powi(4));
            v(s * x + r * angle.sin(), h, (r + TWO) * angle.cos() + z)
        };
        let mut cargo = Surface::default();
        panel(&mut cargo, 12, 12, |u, t| thigh(u, t, num(12)));
        cargo.thicken(num(9));
        out.piece(&format!("cargo_{tag}"), "storm", cargo, 2, None);
        let mut flap = Surface::default();
        panel(&mut flap, 12, 5, |u, t| {
            thigh(u, (num(74) / num(100)) + (num(28) / num(100)) * t, num(18))
        });
        flap.thicken(num(4));
        out.piece(&format!("cargo_flap_{tag}"), "ripstop", flap, 2, None);
        let mut knee = Surface::default();
        patch(
            &mut knee,
            12,
            16,
            |u, t| {
                let y = num(447) + num(122) * t;
                let z = num(95) + num(12) * (PI * t).sin() + num(6) * t - num(17) * u * u
                    + TWO * (t * PI * num(10)).sin();
                v(
                    s * (num(135) - num(10) * t) + u * (num(49) - num(3) * (TWO * t - ONE).powi(2)),
                    y + u * u * (TWO * t - ONE) * (-num(6)),
                    z,
                )
            },
            num(5),
        );
        out.piece(&format!("knee_{tag}"), "storm", knee, 2, None);
    }
}
