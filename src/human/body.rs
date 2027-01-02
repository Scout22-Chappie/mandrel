use super::*;
pub(super) fn arm(p: &Pattern, s: Q, d: Q, u: Q, z: Q) -> V {
    v(
        s * (p.shoulder_width_mm * MID - num(22) + (num(5547) / num(10000)) * d
            - (num(83205) / num(100000)) * u),
        num(1384) - (num(83205) / num(100000)) * d - (num(5547) / num(10000)) * u,
        z + (d - num(302)).max(ZERO) * (num(115) / num(1000)),
    )
}
// Front/back pattern widths. The upper two rows meet the armhole, so the
// shoulder, axilla and sleeve have one shared boundary on every garment.
pub(super) fn trunk_table() -> [[Q; 4]; 16] {
    [
        [num(880), num(133), num(94), -num(6)],
        [num(920), num(155), num(107), -num(8)],
        [num(968), num(157), num(107), -num(7)],
        [num(1000), num(152), num(101), -num(4)],
        [num(1040), num(145), num(98), -TWO],
        [num(1085), num(142), num(97), ZERO],
        [num(1140), num(151), num(104), ZERO],
        [num(1200), num(162), num(111), num(3)],
        [num(1260), num(177), num(119), num(5)],
        [num(1310), num(180), num(117), num(4)],
        [num(1365), num(211), num(105), ONE],
        [num(1417), num(201), num(83), -num(4)],
        [num(1437), num(138), num(72), -num(7)],
        [num(1457), num(66), num(61), -num(7)],
        [num(1480), num(54), num(52), -num(6)],
        [num(1504), num(49), num(46), -num(4)],
    ]
}
fn arm_table() -> [[Q; 3]; 16] {
    [
        [num(84), num(51), num(57)],
        [num(118), num(54), num(60)],
        [num(164), num(50), num(54)],
        [num(221), num(47), num(48)],
        [num(255), num(43), num(45)],
        [num(277), num(40), num(43)],
        [num(301), num(39), num(40)],
        [num(320), num(39), num(42)],
        [num(341), num(42), num(45)],
        [num(380), num(40), num(42)],
        [num(430), num(34), num(35)],
        [num(465), num(30), num(30)],
        [num(495), num(27), num(26)],
        [num(533), num(26), num(22)],
        [num(553), num(32), num(20)],
        [num(578), num(39), num(19)],
    ]
}
pub(super) fn trunk(
    p: &Pattern,
    c: &mut Surface,
    first: usize,
    end: usize,
    offset: Q,
) -> Vec<Ring> {
    let mut rings: Vec<Ring> = vec![];
    let mut key = c.key();
    for (i, &[y, mut w, mut depth, z]) in trunk_table().iter().enumerate().take(end).skip(first) {
        let chest = gauss(y - num(1250), num(175));
        w *= ONE + (p.chest_scale - ONE) * chest;
        w += (p.shoulder_width_mm - num(424)) * MID * gauss(y - num(1387), num(55));
        depth *= ONE + (p.chest_scale - ONE) * chest;
        let row = c.ring(32, |t, _| {
            let x = (w + offset) * t.sin();
            let front = t.cos().max(ZERO);
            let folds = if offset > ZERO {
                p.uniform.fold_depth_mm
                    * gauss(y - num(1070), num(88))
                    * (y * (num(81) / num(1000)) + num(3) * t).sin()
            } else {
                ZERO
            };
            let pec = gauss(x.abs() - num(74), num(48)) * gauss(y - num(1300), num(70)) * num(8);
            let notch = -num(5) * gauss(x, num(24)) * gauss(y - num(1436), num(27));
            let tendon = gauss(
                x.abs() - num(24) - (y - num(1450)) * (num(18) / num(100)),
                num(10),
            ) * gauss(y - num(1495), num(62))
                * num(5);
            let dy = if i >= 12 {
                (ONE - t.cos()) * num(3) - num(8) * front.powi(3) * gauss(y - num(1445), num(26))
            } else {
                ZERO
            };
            let pit = gauss(t.cos(), num(46) / num(100)) * gauss(y - num(1310), num(48));
            v(
                x - (num(6) + (num(84) / num(100)) * offset) * t.sin() * pit,
                y - (num(12) + (num(125) / num(100)) * offset) * pit
                    + dy
                    + offset * gauss(y - num(1428), num(35)) * (num(62) / num(100)),
                z + (depth + offset + folds) * t.cos() + (pec + notch + tendon) * front,
            )
        });
        if i == 11 && offset == ZERO {
            c.mark("deltoid_l", row[8]);
            c.mark("deltoid_r", row[24]);
        }
        if i == 15 {
            c.mark("throat", row[0]);
            c.mark("cervical", row[16]);
        }
        if i != first {
            if [10, 12, 14].contains(&i) {
                key = c.key();
            }
            c.joint(&rings[i - first - 1], &row, key, 8, |j| {
                (10..=11).contains(&i) && matches!(j,6..=9|22..=25)
            });
        }
        rings.push(row);
    }
    rings
}
pub(super) fn arms(
    p: &Pattern,
    c: &mut Surface,
    r: &[Ring],
    first: usize,
    s: Q,
    o: Q,
) -> Vec<Ring> {
    let j = if s > ZERO { 6 } else { 22 };
    let mut hole = r[9 - first][j..=j + 4].to_vec();
    hole.push(r[10 - first][j + 4]);
    hole.extend(r[11 - first][j..=j + 4].iter().rev());
    hole.push(r[10 - first][j]);
    if s < ZERO {
        hole.rotate_left(6);
    }
    let mut sets: Vec<Ring> = vec![];
    let mut key = c.key();
    for (i, &[d, w, h]) in arm_table().iter().enumerate() {
        if o > ZERO && d > num(495) {
            break;
        }
        let ring = c.ring(12, |a, _| {
            let t = a + if d >= num(533) {
                PI / num(3)
            } else {
                PI / num(6)
            };
            let fold = if o > ZERO {
                p.uniform.fold_depth_mm
                    * gauss(d - num(310), num(57))
                    * (d * (num(157) / num(1000)) + t.sin() * (num(193) / num(100))).sin()
            } else {
                ZERO
            };
            let extra = o
                * ((num(68) / num(100)) + (num(26) / num(100)) * gauss(d - num(90), num(152)))
                + fold;
            arm(
                p,
                s,
                d + (num(19) + (num(127) / num(100)) * o) * gauss(d - num(84), num(126)),
                s * (w + extra) * t.sin(),
                (h + extra) * t.cos(),
            )
        });
        if i == 0 {
            c.join(&hole, &ring, key, 0);
        } else {
            if matches!(i, 1 | 8 | 13) {
                key = c.key();
            }
            c.join(&sets[i - 1], &ring, key, 10);
        }
        sets.push(ring);
    }
    sets
}
pub(super) fn lower(p: &Pattern, c: &mut Surface, r: &Ring, o: Q) {
    let y = c.p[r[0]].y;
    let web: Vec<_> = [num(50), ZERO, -num(50)]
        .map(|z| c.vertex(v(ZERO, y - num(28) - o, z)))
        .into();
    for (s, _) in sides() {
        let mut last = if s > ZERO {
            r[..17].iter().chain(web.iter().rev()).copied().collect()
        } else {
            r[16..]
                .iter()
                .chain(&r[..1])
                .chain(&web)
                .copied()
                .collect::<Ring>()
        };
        let mut k = c.key();
        for (i, [y, x, w, h, z]) in [
            [num(842), num(98), num(76), num(81), ZERO],
            [num(806), num(101), num(77), num(83), ZERO],
            [num(733), num(109), num(74), num(76), num(3)],
            [num(660), num(117), num(66), num(68), num(9)],
            [num(595), num(122), num(57), num(61), num(14)],
            [num(560), num(125), num(54), num(58), num(15)],
            [num(530), num(128), num(54), num(57), num(17)],
            [num(508), num(130), num(52), num(58), num(18)],
            [num(480), num(132), num(51), num(53), num(13)],
            [num(453), num(135), num(50), num(55), num(4)],
            [num(396), num(140), num(54), num(61), -num(7)],
            [num(350), num(143), num(51), num(59), -num(13)],
            [num(295), num(147), num(44), num(50), -num(13)],
            [num(283), num(148), num(43), num(48), -num(12)],
            [num(273), num(148), num(42), num(47), -num(11)],
            [num(263), num(149), num(40), num(46), -num(10)],
            [num(254), num(149), num(39), num(45), -num(10)],
            [num(246), num(149), num(38), num(43), -num(10)],
            [num(237), num(150), num(36), num(42), -num(9)],
            [num(229), num(151), num(35), num(41), -num(8)],
            [num(217), num(151), num(34), num(40), -num(8)],
            [num(193), num(152), num(33), num(38), -num(8)],
            [num(157), num(153), num(32), num(36), -num(7)],
            [num(106), num(153), num(32), num(37), -num(4)],
            [num(80), num(153), num(38), num(62), num(16)],
            [num(54), num(153), num(42), num(94), num(43)],
            [num(35), num(153), num(42), num(93), num(45)],
        ]
        .into_iter()
        .enumerate()
        {
            if o > ZERO && y < num(193) {
                break;
            }
            if matches!(i, 1 | 6 | 12 | 18 | 23 | 25) {
                k = c.key();
            }
            let ring = c.ring(20, |a, _| {
                let t = a + if s > ZERO { -num(3) } else { num(7) } * PI / num(10);
                let folds = if o > ZERO {
                    p.uniform.fold_depth_mm
                        * (gauss(y - num(512), num(69))
                            + (num(165) / num(100)) * gauss(y - num(264), num(30)))
                        * (y * (num(221) / num(1000)) + (num(27) / num(10)) * t.sin()).sin()
                } else {
                    ZERO
                };
                let extra = o * (ONE - (num(28) / num(100)) * gauss(y - num(202), num(25))) + folds;
                v(
                    s * x + (w + extra) * t.sin(),
                    y + (o * (num(33) / num(100))) * t.cos() * gauss(y - num(533), num(109)),
                    z + (h + extra) * t.cos(),
                )
            });
            c.join(&ring, &last, k, 3);
            last = ring;
        }
        if o == ZERO {
            c.cap(last, true, ZERO);
        }
    }
}
pub(super) struct Palm<'a> {
    pub hands: &'a Hands,
    pub flex: [Q; 3],
    pub thumb_drop: Q,
    pub project: &'a dyn Fn(Q, Q, Q) -> V,
    pub dorsal: V,
    pub axis: V,
    pub curl_axis: V,
}
pub(super) fn hand(shape: Palm, out: &mut Output, c: &mut Surface, s: Q, tag: &str, arms: &[Ring]) {
    let Palm {
        hands,
        flex,
        thumb_drop,
        project,
        dorsal,
        axis,
        curl_axis,
    } = shape;
    let start = c.f.len();
    let q = if s > ZERO { 6 } else { 0 };
    let lo = &arms[14];
    let hi = &arms[15];
    // Open a thenar branch in the proximal palm, keeping its dorsal web.
    c.f.retain(|(_, f)| {
        !(f[0] == lo[q] && f[1] == lo[q + 1] || f[0] == lo[q + 1] && f[1] == lo[q + 2])
    });
    let palm = c.ring(12, |a, _| {
        let t = a + PI / num(3);
        project(
            num(609) - (num(38) / num(10)) * t.sin().powi(2),
            s * num(41) * t.sin(),
            num(16) * t.cos() - num(4) * t.sin().powi(2),
        )
    });
    let k = c.key();
    c.join(hi, &palm, k, 10);
    let front = [8, 9, 10, 11, 0];
    let back = [6, 5, 4, 3, 2];
    let webs: Vec<_> = (0..5)
        .map(|k| match k {
            0 => palm[7],
            4 => palm[1],
            _ => c.vertex(project(num(609), s * (num(k) - TWO) * num(20), ZERO)),
        })
        .collect();
    let mut nails = Surface::default();
    for j in 0..5 {
        let digit = if j == 4 || s > ZERO { j } else { 3 - j };
        let name = ["index", "middle", "ring", "little", "thumb"][digit];
        let thumb = digit == 4;
        let mut root = if thumb {
            vec![lo[q], lo[q + 1], lo[q + 2], hi[q + 2], hi[q + 1], hi[q]]
        } else {
            vec![
                palm[front[j]],
                palm[front[j + 1]],
                webs[j + 1],
                palm[back[j + 1]],
                palm[back[j]],
                webs[j],
            ]
        };
        let len = [num(83), num(91), num(85), num(69), num(67)][digit] * hands.length_scale;
        let u = (num(digit) - (num(15) / num(10))) * num(20);
        let opp = hands.opposition_deg.to_radians();
        let point = |t: Q| {
            if thumb {
                // Rotate the ray towards the index while retaining the opposition plane.
                let angle = thumb_drop * t * (TWO - t);
                let (sn, cs) = angle.sin_cos();
                let reach = len * ((num(74) / num(100)) * cs - (num(72) / num(100)) * sn) * t;
                project(
                    num(562) + len * ((num(72) / num(100)) * cs + (num(74) / num(100)) * sn) * t,
                    -num(42) - reach * opp.cos(),
                    -num(5) - reach * opp.sin(),
                )
            } else {
                project(
                    num(609) + len * t,
                    u * (ONE + (num(19) / num(100)) * hands.spread * t),
                    -num(3) * (u / num(30)).powi(2) - num(5) * t * t,
                )
            }
        };
        let mut parent = format!("wrist_{tag}");
        for (i, t) in [ZERO, (num(44) / num(100)), (num(74) / num(100)), ONE]
            .into_iter()
            .enumerate()
        {
            let id = format!("{name}{i}_{tag}");
            let curl = if i == 3 {
                ZERO
            } else {
                flex[i]
                    * [
                        (num(86) / num(100)),
                        ONE,
                        (num(112) / num(100)),
                        (num(124) / num(100)),
                        (num(44) / num(100)),
                    ][digit]
            };
            out.bone(
                &id,
                Some(&parent),
                point(t),
                v(
                    curl_axis.x * curl,
                    curl_axis.y * curl,
                    curl_axis.z * curl + if thumb { s * TWO } else { ZERO },
                ),
                if thumb { num(14) } else { num(10) },
            );
            parent = id;
        }
        let key = c.key();
        let size = [
            ONE,
            (num(103) / num(100)),
            (num(94) / num(100)),
            (num(81) / num(100)),
            (num(126) / num(100)),
        ][digit];
        for (t, width) in [
            ((num(9) / num(100)), (num(101) / num(10))),
            ((num(21) / num(100)), (num(97) / num(10))),
            ((num(34) / num(100)), num(9)),
            ((num(407) / num(1000)), (num(1025) / num(100))),
            ((num(45) / num(100)), (num(104) / num(10))),
            (MID, (num(91) / num(10))),
            ((num(61) / num(100)), (num(865) / num(100))),
            ((num(7) / num(10)), (num(92) / num(10))),
            ((num(75) / num(100)), (num(93) / num(10))),
            ((num(81) / num(100)), (num(84) / num(10))),
            ((num(89) / num(100)), (num(825) / num(100))),
            ((num(955) / num(1000)), (num(71) / num(10))),
            (ONE, (num(31) / num(10))),
        ] {
            let w = width * size;
            let ring = c.ring(6, |a, _| {
                if thumb {
                    let b = a - PI / num(3);
                    point(t)
                        + project(
                            w * (-(num(71) / num(100)) * b.cos()
                                + s * (num(28) / num(100)) * b.sin()),
                            w * (-(num(69) / num(100)) * b.cos()
                                - s * (num(62) / num(100)) * b.sin()),
                            w * (-(num(31) / num(100)) * b.cos()
                                + s * (num(73) / num(100)) * b.sin()),
                        )
                        - project(ZERO, ZERO, ZERO)
                } else {
                    let b = a - PI / num(6);
                    let pad = (ONE
                        + (num(23) / num(100))
                            * gauss(t - (num(91) / num(100)), num(9) / num(100))
                            * (-b.cos()).max(ZERO))
                        * w;
                    point(t) + project(ZERO, s * w * b.sin(), pad * b.cos())
                        - project(ZERO, ZERO, ZERO)
                }
            });
            if t == (num(45) / num(100))
                || t == (num(75) / num(100))
                || t == (num(955) / num(1000))
                || t == (num(9) / num(100))
            {
                for (i, &pt) in ring.iter().enumerate() {
                    c.mark(
                        format!("{tag}_{digit}_{}_{i}", (t * num(1000)).round().int()),
                        pt,
                    );
                }
            }
            c.join(&root, &ring, key, 5);
            root = ring;
        }
        c.cap(root, false, num(1) / num(10));
        let path: Vec<_> = [
            ((num(8) / num(10)), (num(64) / num(100))),
            ((num(84) / num(100)), (num(92) / num(100))),
            ((num(91) / num(100)), ONE),
            ((num(963) / num(1000)), (num(81) / num(100))),
            ((num(975) / num(1000)), MID),
        ]
        .into_iter()
        .map(|(t, h)| {
            let z = (if thumb {
                num(109) / num(10)
            } else {
                (num(71) / num(10)) * size
            }) - gauss(t - (num(975) / num(1000)), num(42) / num(1000))
                * (num(17) / num(10));
            (
                point(t) + dorsal * z,
                h * (num(575) / num(100)) * size,
                if thumb {
                    num(145) / num(100)
                } else {
                    num(84) / num(100)
                },
            )
        })
        .collect();
        nails.tube(&path, axis, 10, num(69) / num(100), num(32) / num(100));
    }
    out.region(&format!("hand_{}", tag.to_lowercase()), c, start - 2);
    out.tissue(&format!("nails_{tag}"), "nail", nails, 2);
}
pub(super) fn build(p: &Pattern, out: &mut Output) {
    let mut c = Surface::default();
    out.bone(
        "pelvis",
        None,
        v(ZERO, num(925), ZERO),
        v(ZERO, ZERO, num(65) / num(100)),
        num(77),
    );
    out.bone(
        "spine",
        Some("pelvis"),
        v(ZERO, num(1070), ZERO),
        v(-(num(6) / num(10)), ONE, -(num(48) / num(100))),
        num(135),
    );
    out.bone(
        "chest",
        Some("spine"),
        v(ZERO, num(1240), ZERO),
        v(p.idle.chest_deg, num(15) / num(10), ZERO),
        num(154),
    );
    out.bone(
        "neck",
        Some("chest"),
        v(ZERO, num(1456), ZERO),
        v(-ONE, -num(3), num(6) / num(10)),
        num(67),
    );
    out.bone(
        "head",
        Some("neck"),
        v(ZERO, num(1540), ZERO),
        v(-TWO, p.idle.head_turn_deg, ONE),
        num(118),
    );
    out.bone(
        "crown",
        Some("head"),
        v(ZERO, num(1756), ZERO),
        V::ZERO,
        num(40),
    );
    let r = trunk(p, &mut c, 0, 16, ZERO);
    out.region("torso", &c, 0);
    let start = c.f.len();
    face::skull(&p.head, &mut c, r.last().unwrap());
    out.region("head", &c, start);
    for &key in &out.regions["head"].charts {
        c.uv.push((key, (num(36) / num(10))));
    }
    for (s, tag) in sides() {
        let mut parent = String::from("chest");
        for (id, point, rot, radius) in [
            (
                "clavicle",
                v(num(62) * s, num(1400), ZERO),
                V::ZERO,
                num(65),
            ),
            (
                "upper_arm",
                arm(p, s, ZERO, ZERO, ZERO),
                v(-ONE, ZERO, -s * num(3)),
                num(82),
            ),
            (
                "forearm",
                arm(p, s, num(302), ZERO, ZERO),
                v(
                    -(num(55) / num(10)) - (num(15) / num(10)) * s,
                    -s * (num(15) / num(10)),
                    ZERO,
                ),
                num(61),
            ),
            (
                "wrist",
                arm(p, s, num(535), ZERO, ZERO),
                v(ONE, ZERO, s * (num(12) / num(10))),
                num(36),
            ),
            (
                "thigh",
                v(s * num(86), num(913), ZERO),
                v(-(num(36) / num(100)) * s, ZERO, -(num(28) / num(100))),
                num(96),
            ),
            (
                "shin",
                v(s * num(130), num(513), num(18)),
                v((num(36) / num(100)) * s, ZERO, -(num(31) / num(100))),
                num(76),
            ),
            (
                "ankle",
                v(s * num(153), num(108), -num(6)),
                V::ZERO,
                num(59),
            ),
            ("foot", v(s * num(153), num(49), num(126)), V::ZERO, num(40)),
        ] {
            if id == "thigh" {
                parent = "pelvis".into();
            }
            let name = format!("{id}_{tag}");
            out.bone(&name, Some(&parent), point, rot, radius);
            parent = name;
        }
        let a = arms(p, &mut c, &r, 0, s, ZERO);
        hand(
            Palm {
                hands: &p.hands,
                flex: p.idle.flexion_deg,
                thumb_drop: ZERO,
                project: &|d, u, z| arm(p, s, d, u, z),
                dorsal: V::Z,
                axis: v(num(832) / num(1000), s * (num(555) / num(1000)), ZERO),
                curl_axis: v(num(83205) / num(100000), (num(5547) / num(10000)) * s, ZERO),
            },
            out,
            &mut c,
            s,
            tag,
            &a,
        );
        for &key in &out.regions[&format!("hand_{}", tag.to_lowercase())].charts {
            c.uv.push((key, (num(21) / num(10))));
        }
    }
    lower(p, &mut c, &r[0], ZERO);
    out.landmarks.tissue.insert("anatomy".into());
    out.piece("anatomy", "dermis", c, 2, None);
}
