use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Frame {
    span_mm: Q,
    height_mm: Q,
    bridge_mm: Q,
    depth_mm: Q,
    pad_mm: V,
    temple_mm: V,
}
impl Frame {
    pub(super) fn draw(&self, o: &mut Output) -> Result<()> {
        let (w, h, z) = (self.span_mm / TWO, self.height_mm / TWO, self.depth_mm);
        if w <= ZERO || h <= ZERO || self.bridge_mm <= ZERO {
            return Err(Error::new(
                "invalid_frame",
                "positive frame dimensions required",
            ));
        }
        let cx = w + self.bridge_mm / TWO;
        let mut metal = Surface::default();
        let mut joins = vec![];
        for (s, tag) in sides() {
            let center = v(cx * s, -num(6), z);
            let rim = |a: Q| {
                let (y, x) = a.sin_cos();
                let dx = power(x, num(88) / num(100)) * (ONE + (num(61) / num(1000)) * y);
                let dy = power(y, num(86) / num(100)) + (num(36) / num(1000)) * dx
                    - (num(65) / num(1000)) * (x * (num(28) / num(10))).cos() * y.max(ZERO);
                center
                    + v(
                        dx * w * s,
                        dy * h,
                        -(num(36) / num(10)) * dx - (num(11) / num(10)) * dy * dy,
                    )
            };
            joins.push(rim(PI - (num(43) / num(100))));
            let mut rings = vec![];
            for i in 0..48 {
                let a = TAU * num(i) / num(48);
                let pt = rim(a);
                let axis =
                    (rim(a + (num(1) / num(100))) - rim(a - (num(1) / num(100)))).normalize();
                let n = V::Z.cross(axis).normalize();
                rings.push(metal.ring(8, |t, _| {
                    oval(
                        pt,
                        n * (num(54) / num(100)),
                        n.cross(axis) * (num(81) / num(100)),
                        t,
                        num(78) / num(100),
                    )
                }));
            }
            // The titanium rim has no butt seam.
            for i in 0..48 {
                let k = metal.key();
                metal.join(&rings[i], &rings[(i + 1) % 48], k, 0)
            }
            let mut lens = Surface::default();
            let mut prev = vec![];
            for (j, (r, b)) in [
                ((num(2) / num(10)), -(num(6) / num(10))),
                ((num(72) / num(100)), -(num(6) / num(10))),
                ((num(97) / num(100)), -(num(6) / num(10))),
                ((num(986) / num(1000)), -(num(44) / num(100))),
                ((num(986) / num(1000)), (num(44) / num(100))),
                ((num(97) / num(100)), (num(6) / num(10))),
                ((num(72) / num(100)), (num(6) / num(10))),
                ((num(2) / num(10)), (num(6) / num(10))),
            ]
            .into_iter()
            .enumerate()
            {
                let row = lens.ring(48, |a, _| {
                    center.lerp(rim(s * a), r) + V::Z * (b + (num(23) / num(10)) * (ONE - r * r))
                });
                if j == 0 {
                    lens.cap(row.clone(), true, ZERO)
                } else {
                    let k = lens.key();
                    lens.join(&prev, &row, k, 0);
                }
                prev = row;
            }
            lens.cap(prev, false, ZERO);
            o.tissue(&format!("lens_{tag}"), "ar", lens, 1);
            let pad = self.pad_mm * v(s, ONE, ONE);
            let mut silicone = Surface::default();
            silicone.tube(
                &[
                    (-num(6), (num(7) / num(10))),
                    (-num(4), (num(25) / num(10))),
                    (ZERO, (num(335) / num(100))),
                    (num(4), (num(26) / num(10))),
                    (num(6), (num(7) / num(10))),
                ]
                .map(|(a, r)| {
                    (
                        pad + v(-s * (num(28) / num(100)) * a, a, (num(27) / num(100)) * a),
                        (num(55) / num(100)) * r,
                        r,
                    )
                }),
                v(s, ZERO, num(64) / num(100)),
                12,
                ONE,
                ZERO,
            );
            o.tissue(&format!("pad_{tag}"), "silicone", silicone, 2);
            metal.tube(
                &[
                    (
                        rim(PI - (num(8) / num(100))),
                        (num(59) / num(100)),
                        (num(59) / num(100)),
                    ),
                    (
                        pad + v((num(15) / num(10)) * s, num(3), num(6)),
                        (num(65) / num(100)),
                        (num(65) / num(100)),
                    ),
                    (
                        pad + v((num(15) / num(10)) * s, ZERO, ZERO),
                        (num(85) / num(100)),
                        (num(85) / num(100)),
                    ),
                ],
                V::X,
                8,
                ONE,
                ZERO,
            );
            let mut arm = Surface::default();
            let end = self.temple_mm * v(s, ONE, ONE);
            let edge = rim(num(32) / num(100));
            arm.tube(
                &[
                    (edge, (num(129) / num(100)), (num(11) / num(10))),
                    (
                        edge + v((num(36) / num(10)) * s, ZERO, ZERO),
                        (num(125) / num(100)),
                        ONE,
                    ),
                    (
                        edge + v(num(5) * s, ONE, -num(4)),
                        (num(12) / num(10)),
                        (num(92) / num(100)),
                    ),
                    (
                        v((num(756) / num(10)) * s, num(58) / num(10), num(62)),
                        (num(84) / num(100)),
                        (num(7) / num(10)),
                    ),
                    (
                        end + v(ZERO, -TWO, num(32)),
                        (num(81) / num(100)),
                        (num(71) / num(100)),
                    ),
                    (
                        end + v(ZERO, ZERO, num(5)),
                        (num(115) / num(100)),
                        (num(96) / num(100)),
                    ),
                    (end, (num(132) / num(100)), (num(114) / num(100))),
                    (
                        end + v(ZERO, -num(6), -num(17)),
                        (num(156) / num(100)),
                        (num(111) / num(100)),
                    ),
                    (
                        end + v(ZERO, -num(20), -num(30)),
                        (num(181) / num(100)),
                        (num(108) / num(100)),
                    ),
                ],
                V::Y,
                8,
                num(87) / num(100),
                num(8) / num(10),
            );
            o.tissue(&format!("arm_{tag}"), "silver", arm, 2);
        }
        let [a, b] = [joins[0], joins[1]];
        metal.tube(
            &[
                (-(num(3) / num(100)), -(num(3) / num(10))),
                (ZERO, ZERO),
                ((num(16) / num(100)), (num(22) / num(10))),
                (MID, num(3)),
                ((num(84) / num(100)), (num(22) / num(10))),
                (ONE, ZERO),
                ((num(103) / num(100)), -(num(3) / num(10))),
            ]
            .map(|(x, y)| {
                (
                    a.lerp(b, x) + v(ZERO, y, y * (num(35) / num(100))),
                    (num(77) / num(100)),
                    (num(86) / num(100)),
                )
            }),
            V::Y,
            10,
            num(87) / num(100),
            ZERO,
        );
        o.tissue("rims", "silver", metal, 2);
        Ok(())
    }
}
