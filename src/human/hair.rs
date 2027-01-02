use super::*;
// Nested surfaces use the same angular coordinates. The crown is sealed
// under the directional locks, including the space between tapered tips.
fn shell(p: &Pattern, a: Q, t: Q, d: Q) -> V {
    let r = t.sin();
    let top = t.cos();
    let lift = num(9)
        * gauss(t - (num(52) / num(100)), num(39) / num(100))
        * (ONE + (num(67) / num(100)) * a.cos())
        + num(5) * gauss(t, num(55) / num(100));
    let fore = a.cos().max(ZERO);
    let fall = gauss(t - (num(121) / num(100)), num(23) / num(100)) * fore;
    let trim = gauss(t - (num(192) / num(100)), num(38) / num(100)) * (-a.cos()).max(ZERO);
    let d = d + lift - (num(42) / num(10)) * trim - (num(37) / num(10)) * fall;
    v(
        (p.head.width_mm * MID + num(5) + d) * a.sin() * r - num(12) * top.powi(3),
        num(1644) + (num(117) + d) * top,
        -num(5) + (p.head.occiput_depth_mm + num(6) + d) * a.cos() * r,
    )
}
fn hairline(a: Q) -> Q {
    (num(151) / num(100))
        - (num(433) / num(1000)) * a.cos()
        - (num(19) / num(100)) * a.sin().powi(4)
        + (num(22) / num(100)) * (-a.cos()).max(ZERO)
}
fn sweep(p: &Pattern, az: Q, t: Q) -> Q {
    az + p.hair.sweep
        * ((num(7) / num(10)) - t * (num(64) / num(100))
            + (num(18) / num(100)) * (t * num(3)).sin())
}
pub(super) fn build(p: &Pattern, out: &mut Output) {
    let mut cap = Surface::default();
    let mut last = vec![];
    for k in 0..=17 {
        let t = ONE - num(k) / num(18);
        let next = cap.ring(48, |a, _| {
            shell(
                p,
                a,
                hairline(a) * t,
                (num(225) / num(100))
                    + (num(86) / num(10)) * gauss(t * hairline(a), num(215) / num(1000)),
            )
        });
        if k > 0 {
            if k % 5 == 1 {
                cap.key();
            }
            cap.join(&last, &next, cap.last, 12);
        }
        last = next;
    }
    cap.cap(last, false, ZERO);
    cap.thicken(num(21) / num(10));
    out.landmarks.locks.insert("undercut".into());
    out.piece("undercut", "umber", cap, 1, Some("portrait"));
    for (layer, name) in ["base", "flow", "wisps"].into_iter().enumerate() {
        let count = p.hair.counts[layer];
        let mut cards = Surface::default();
        for k in 0..count {
            let phase = num(k) * (num(7337) / num(100))
                + (num(194) / num(10)) * num(layer)
                + num(p.hair.seed);
            let q = phase.sin();
            let az = TAU * (num(k) + (num(41) / num(100)) * num(layer)) / num(count);
            let end_phi = sweep(p, az, hairline(az));
            let front = end_phi.cos().max(ZERO);
            let end = hairline(end_phi)
                + ((num(38) / num(1000))
                    + (num(109) / num(1000)) * q
                    + (num(95) / num(1000))
                        * (end_phi * num(3) + (num(4) / num(10))).sin()
                        * front)
                + front
                    * (p.hair.fringe_mm * (num(8) / num(1000))
                        + (num(9) / num(100)) * end_phi.sin())
                - (num(64) / num(1000)) * num(layer);
            let mut last = vec![];
            let key = cards.key();
            for step in 0..=20 {
                let u = match step {
                    0 => ZERO,
                    20 => ONE,
                    _ => (num(6) / num(1000)) + num(step - 1) * (num(988) / num(1000)) / num(18),
                };
                let t = (ONE - u) * end
                    + u * ((num(275) / num(1000))
                        + (num(25) / num(1000)) * num(layer)
                        + (num(3) / num(100)) * q);
                let width = PI / num(count)
                    * [
                        (num(742) / num(1000)),
                        (num(717) / num(1000)),
                        (num(49) / num(100)),
                    ][layer]
                    * ((num(18) / num(100))
                        + (num(82) / num(100))
                            * positive_power((PI * u).sin().abs(), num(51) / num(100)));
                let a = sweep(p, az, t)
                    + (num(9) / num(1000)) * (num(4) * t + q).sin()
                    + (num(10) / num(100))
                        * (az * TWO + t * num(3)).sin()
                        * (ONE - (num(3) / num(10)) * num(layer));
                let ring = cards.ring(10, |b, _| {
                    let x = power(b.sin(), num(74) / num(100));
                    let arch = (num(75) / num(100)) * (ONE - x * x) * (PI * u).sin() * t.sin();
                    let h = power(b.cos(), num(65) / num(100))
                        * [
                            (num(11) / num(10)),
                            (num(96) / num(100)),
                            (num(58) / num(100)),
                        ][layer]
                        * ((num(68) / num(100)) + (num(32) / num(100)) * (PI * u).sin());
                    let flow = (num(42) / num(100)) * (num(5) * t + phase).sin();
                    shell(
                        p,
                        a + x * width,
                        t,
                        (num(61) / num(10))
                            + num(layer) * (num(345) / num(100))
                            + arch
                            + h
                            + flow
                            + (num(86) / num(10)) * gauss(t, num(215) / num(1000)),
                    )
                });
                if step == 0 {
                    cards.cap(ring.clone(), true, ZERO);
                } else {
                    cards.join(&last, &ring, key, 2);
                }
                last = ring;
            }
            cards.cap(last, false, ZERO);
        }
        let id = format!("locks_{name}");
        out.landmarks.locks.insert(id.clone());
        out.piece(
            &id,
            if layer == 1 { "auburn" } else { "umber" },
            cards,
            1,
            Some("portrait"),
        );
    }
}
