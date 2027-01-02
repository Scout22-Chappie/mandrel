//! Bounds for continuous polygonal curves. Every target segment is convex:
//! distance to it on a source interval is bounded by its endpoint maximum.
//! Taking the minimum of these maxima is safe even at a Voronoi transition.
use super::*;
use crate::fixed::{q as num, *};

#[derive(Clone, Copy)]
struct I(Q, Q);
fn scalar(x: Q) -> I {
    I(x, x)
}
impl I {
    fn add(self, b: I) -> I {
        // Fixed-point addition is exact in range.
        I(self.0 + b.0, self.1 + b.1)
    }
    fn sub(self, b: I) -> I {
        self.add(I(-b.1, -b.0))
    }
    fn abs(self) -> I {
        I(self.0.max(-self.1).max(ZERO), self.1.max(-self.0))
    }
    fn mul(self, b: I) -> I {
        if self.0 == ZERO && self.1 == ZERO || b.0 == ZERO && b.1 == ZERO {
            return scalar(ZERO);
        }
        let p = [self.0 * b.0, self.0 * b.1, self.1 * b.0, self.1 * b.1];
        I(
            p.into_iter().fold(Q::MAX, Q::min).next_down(),
            p.into_iter().fold(-Q::MAX, Q::max).next_up(),
        )
    }
    fn length(self, b: I) -> I {
        if self.abs().1 == ZERO {
            return b.abs();
        }
        if b.abs().1 == ZERO {
            return self.abs();
        }
        let s = self.mul(self).add(b.mul(b));
        I(
            s.0.max(ZERO).sqrt().next_down().max(ZERO),
            s.1.sqrt().next_up(),
        )
    }
}
type P = [I; 2];
fn point(p: V2) -> P {
    [scalar(p.x), scalar(p.y)]
}
fn minus(a: P, b: P) -> P {
    [a[0].sub(b[0]), a[1].sub(b[1])]
}
fn length([x, y]: P) -> I {
    x.length(y)
}
fn dot(a: P, b: P) -> I {
    a[0].mul(b[0]).add(a[1].mul(b[1]))
}
fn distance(p: P, a: V2, b: V2) -> I {
    let u = minus(p, point(a));
    let v = minus(p, point(b));
    let edge = minus(point(b), point(a));
    let t = dot(u, edge);
    let s = dot(v, edge);
    if t.1 <= ZERO {
        return length(u);
    }
    if s.0 >= ZERO {
        return length(v);
    }
    let len = length(edge);
    let perpendicular = if a.x == b.x {
        u[0].abs()
    } else if a.y == b.y {
        u[1].abs()
    } else {
        let cross = u[0].mul(edge[1]).sub(u[1].mul(edge[0])).abs();
        I(
            (cross.0 / len.1).next_down().max(ZERO),
            (cross.1 / len.0).next_up(),
        )
    };
    if t.0 >= ZERO && s.1 <= ZERO {
        return perpendicular;
    }
    I(perpendicular.0, length(u).1.min(length(v).1))
}
pub(super) fn nearest(p: impl Into<V2>, a: impl Into<V2>, b: impl Into<V2>) -> (V2, Q) {
    let (p, a, b) = (p.into(), a.into(), b.into());
    let e = b - a;
    let t = ((p - a).dot(e) / e.length_squared()).clamp(ZERO, ONE);
    (a + t * e, t)
}
pub(super) fn segments<T: Copy>(points: &[T], closed: bool) -> impl Iterator<Item = (T, T)> + '_ {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
        .take(points.len() - usize::from(!closed))
}

#[derive(Serialize, Debug)]
pub(super) struct Bound {
    pub lower_px: Q,
    pub upper_px: Q,
    pub worst_px: V2,
    pub nearest_px: V2,
    pub source_segment: usize,
    pub target_segment: usize,
    pub correction_px: V2,
    pub leaves: Vec<Value>,
}
// Two endpoint minima and one common-segment minimax are distinct queries.
// Keep a node until all three are strictly dominated. Indices break ties
// independently of the tree's spatial traversal order.
type Segment = (usize, (V2, V2));
struct Index {
    lo: V2,
    hi: V2,
    children: Option<Box<[Index; 2]>>,
    range: std::ops::Range<usize>,
}
impl Index {
    fn build(data: &mut [Segment], start: usize, leaf: usize) -> Self {
        let mut lo = V2::splat(Q::MAX);
        let mut hi = -lo;
        for &(_, (a, b)) in data.iter() {
            lo = lo.min(a).min(b);
            hi = hi.max(a).max(b);
        }
        let range = start..start + data.len();
        let children = if data.len() > leaf {
            let axis = usize::from(hi.y - lo.y > hi.x - lo.x);
            let mid = data.len() / 2;
            data.select_nth_unstable_by(mid, |(i, (a, b)), (j, (c, d))| {
                (a[axis] + b[axis]).cmp(&(c[axis] + d[axis])).then(i.cmp(j))
            });
            let (left, right) = data.split_at_mut(mid);
            Some(Box::new([
                Self::build(left, start, leaf),
                Self::build(right, start + mid, leaf),
            ]))
        } else {
            None
        };
        Self {
            lo,
            hi,
            range,
            children,
        }
    }
    fn bounds(&self, p: [P; 2]) -> [Q; 2] {
        p.map(|v| {
            let d: [Q; 2] = std::array::from_fn(|k| {
                (self.lo[k] - v[k].1)
                    .next_down()
                    .max((v[k].0 - self.hi[k]).next_down())
                    .max(ZERO)
            });
            // L-infinity distance is a conservative lower bound on L2.
            d[0].max(d[1])
        })
    }
    fn search(
        &self,
        segments: &[Segment],
        p: [P; 2],
        near: &mut [(Q, usize); 2],
        upper: &mut (Q, usize),
    ) {
        if let Some(children) = &self.children {
            let bounds = children.each_ref().map(|n| n.bounds(p));
            let first =
                usize::from(bounds[0][0].max(bounds[0][1]) > bounds[1][0].max(bounds[1][1]));
            for i in [first, 1 - first] {
                let [a, b] = bounds[i];
                if a > near[0].0 && b > near[1].0 && a.max(b) > upper.0 {
                    continue;
                }
                children[i].search(segments, p, near, upper);
            }
        } else {
            for &(j, (s, t)) in &segments[self.range.clone()] {
                let d = p.map(|x| distance(x, s, t));
                for k in 0..2 {
                    if (d[k].0, j) < near[k] {
                        near[k] = (d[k].0, j);
                    }
                }
                let high = (d[0].1.max(d[1].1), j);
                if high < *upper {
                    *upper = high;
                }
            }
        }
    }
}
pub(super) fn directed<T: Copy + Into<V2>>(
    a: &[T],
    b: &[T],
    closed: bool,
    limit: impl Into<Q>,
    budget: usize,
) -> Result<Bound> {
    let convert = |p: &[T]| p.iter().copied().map(Into::into).collect::<Vec<V2>>();
    indexed(&convert(a), &convert(b), closed, limit.into(), budget, 8)
}
fn indexed(
    a: &[V2],
    b: &[V2],
    closed: bool,
    limit: Q,
    budget: usize,
    leaf: usize,
) -> Result<Bound> {
    for line in [a, b] {
        if line.len() < 2
            || line
                .iter()
                .any(|p| !p.is_finite() || p.abs().max_element() > num(1_000_000_000))
            || segments(line, closed).any(|(p, q)| p.distance(q) < (num(1) / num(10000000000u128)))
        {
            return Err(bad("invalid continuous segment"));
        }
    }
    sets(
        &segments(a, closed).collect::<Vec<_>>(),
        &segments(b, closed).collect::<Vec<_>>(),
        limit,
        budget,
        leaf,
    )
}
pub(super) fn sets(
    a: &[(V2, V2)],
    b: &[(V2, V2)],
    limit: Q,
    mut budget: usize,
    leaf: usize,
) -> Result<Bound> {
    if a.is_empty() || b.is_empty() || a.iter().chain(b).any(|(p, r)| p == r) {
        return Err(bad("expected nonempty segment sets"));
    }
    let mut targets = b.iter().copied().enumerate().collect::<Vec<_>>();
    let index = Index::build(&mut targets, 0, leaf);
    let mut out = Bound {
        lower_px: ZERO,
        upper_px: ZERO,
        worst_px: a[0].0,
        nearest_px: b[0].0,
        source_segment: 0,
        target_segment: 0,
        correction_px: V2::ZERO,
        leaves: vec![],
    };
    for (i, (p, q)) in a.iter().copied().enumerate() {
        let mut stack = vec![(ZERO, ONE, point(p), point(q))];
        while let Some((l, r, x, y)) = stack.pop() {
            let mut near = [(Q::MAX, 0); 2];
            let mut upper = (Q::MAX, 0);
            index.search(&targets, [x, y], &mut near, &mut upper);
            let k = usize::from(near[1].0 > near[0].0);
            let (low, j) = near[k];
            let m = (l + r) * MID;
            if upper.0 > limit
                && (low <= limit || upper.0 - low.max(out.lower_px) > (num(1) / num(100000u128)))
                && budget > 0
                && m > l
                && m < r
                && upper.0 - low > (num(1) / num(1000000000000u128))
            {
                budget -= 1;
                let mid = std::array::from_fn(|n| x[n].add(y[n]).mul(scalar(MID)));
                stack.push((m, r, mid, y));
                stack.push((l, m, x, mid));
                continue;
            }
            if !upper.0.is_finite() || low > upper.0 || low < ZERO {
                return Err(bad("unbounded segment distance"));
            }
            if out.leaves.is_empty() || low > out.lower_px {
                out.worst_px = p.lerp(q, [l, r][k]);
                out.source_segment = i;
                out.target_segment = j;
                out.nearest_px = nearest(out.worst_px, b[j].0, b[j].1).0;
                out.correction_px = out.nearest_px - out.worst_px;
                out.lower_px = low;
            }
            out.upper_px = out.upper_px.max(upper.0);
            out.leaves.push(json!({"segment":i,"t":[l,r],"nearest":near,"upper_segment":upper.1,"bounds_px":[low,upper.0]}));
        }
    }
    Ok(out)
}
pub(super) fn anchor(a: impl Into<V2>, b: impl Into<V2>) -> [Q; 2] {
    let d = length(minus(point(a.into()), point(b.into())));
    [d.0, d.1]
}
// The knots define a particular traversal. They need only be strictly
// increasing. Enclose evaluation on each affine span, including division.
pub(super) fn ordered_error<V: Copy + Into<V2>, T: Copy + Into<Q>>(
    a: &[V],
    x: &[T],
    b: &[V],
    y: &[T],
    t: T,
) -> Result<Q> {
    let t = t.into();
    let sample = |p: &[V], u: &[T]| -> Result<P> {
        let j = u.partition_point(|&v| v.into() < t);
        if u[j].into() == t {
            return Ok(point(p[j].into()));
        }
        let n = scalar(t).sub(scalar(u[j - 1].into()));
        let d = scalar(u[j].into()).sub(scalar(u[j - 1].into()));
        if d.0 <= ZERO {
            return Err(bad("ordered interval division by zero"));
        }
        let ratio = I((n.0 / d.1).next_down(), (n.1 / d.0).next_up());
        let start = point(p[j - 1].into());
        let delta = minus(point(p[j].into()), start);
        Ok(std::array::from_fn(|i| start[i].add(delta[i].mul(ratio))))
    };
    Ok(length(minus(sample(a, x)?, sample(b, y)?)).1)
}
// Re-evaluate the arithmetic expression that produced each projected point.
// The camera is fixed-point. Convert stored transform coefficients once.
pub(super) fn projection_error(
    c: &crate::fit::Projection,
    world: Affine,
    local: impl Into<V3>,
    px: impl Into<V2>,
) -> Result<Q> {
    let [a, b, d] = world.basis.0;
    let cols = [a, b, d, world.origin];
    let px = px.into();
    let xyz = local.into().extend(ONE).to_array();
    let q: [I; 3] = std::array::from_fn(|k| {
        (0..4)
            .fold(scalar(ZERO), |s, j| {
                s.add(scalar(cols[j][k]).mul(scalar(xyz[j])))
            })
            .sub(scalar(c.origin[k]))
    });
    let axis = |v: V3| (0..3).fold(scalar(ZERO), |s, j| s.add(scalar(v[j]).mul(q[j])));
    let mut scale = scalar(c.focal);
    if c.perspective {
        let z = axis(-c.back);
        if z.0 <= ZERO {
            return Err(bad("unbounded camera depth"));
        }
        scale = I((c.focal / z.1).next_down(), (c.focal / z.0).next_up())
    }
    let delta = [c.right, c.down].map(axis);
    let d = length(std::array::from_fn(|i| {
        delta[i]
            .mul(scale)
            .add(scalar(c.principal[i]))
            .sub(scalar(px[i]))
    }));
    if !d.1.is_finite() {
        return Err(bad("projection overflow"));
    }
    Ok(d.1)
}
#[cfg(test)]
mod alignment {
    use super::*;
    #[test]
    fn bvh_matches_scan_under_transform_and_repartition() {
        let mut seed = 930591u64;
        for n in [9, 17, 41, 128] {
            for scale in [(num(1) / num(1000)), ONE, num(1000)] {
                let mut random = || {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    num(seed >> 32) / num(u32::MAX)
                };
                let b = (0..n)
                    .map(|i| V2::new(num(i), random()) * scale)
                    .collect::<Vec<_>>();
                let a = b
                    .iter()
                    .map(|p| *p + V2::new(ZERO, random() * scale))
                    .collect::<Vec<_>>();
                for (x, y) in [(&a, &b), (&b, &a)] {
                    let reference = indexed(x, y, false, MID, 32, usize::MAX).unwrap();
                    assert_eq!(
                        json!(directed(x, y, false, MID, 32).unwrap()),
                        json!(reference)
                    );
                }
            }
        }
    }
    #[test]
    fn diagonal_and_equivalent_partitions() {
        for sign in [-ONE, ONE] {
            for gap in [
                ZERO,
                num(49) / num(100),
                num(49999) / num(100000),
                num(50001) / num(100000),
                (num(51) / num(100)),
            ] {
                let a = [V2::ZERO, V2::new(num(3), num(4))];
                let b = a.map(|p| p + V2::new(-(num(8) / num(10)), num(6) / num(10)) * sign * gap);
                for (x, y) in [(&a, &b), (&b, &a)] {
                    let h = directed(x, y, false, MID, 100).unwrap();
                    assert!(
                        (h.lower_px - gap).abs() < (num(1) / num(1000000000000u128))
                            && (h.upper_px - gap).abs() < (num(1) / num(1000000000000u128))
                    );
                    assert_eq!(h.upper_px <= MID, gap <= MID);
                }
            }
        }
        let p = |x| V2::new(x, ZERO);
        for a in [[p(ZERO), p(num(8))], [p(num(8)), p(ZERO)]] {
            for b in [
                [p(ZERO), p(TWO), p(num(7)), p(num(10))],
                [p(num(10)), p(num(5)), p(TWO), p(ZERO)],
            ] {
                assert!(directed(&a, &b, false, MID, 64).unwrap().upper_px <= MID);
                assert_eq!(directed(&b, &a, false, MID, 64).unwrap().lower_px, TWO);
            }
        }
        assert!(directed(&[p(ZERO), p(INVALID)], &[p(ZERO), p(ONE)], false, MID, 1).is_err());
    }
    #[test]
    fn exact_threshold() {
        for u in [V2::X, V2::Y] {
            for sign in [-ONE, ONE] {
                for d in [
                    ZERO,
                    num(49) / num(100),
                    num(49999) / num(100000),
                    MID - ONE / num(1u64 << 54),
                    MID.next_down(),
                    MID,
                    MID + ONE / num(1u64 << 53),
                    MID.next_up(),
                    num(50001) / num(100000),
                    num(5001) / num(10000),
                    num(51) / num(100),
                ] {
                    let a = [V2::ZERO, u * num(9)];
                    let b = a.map(|p| p + u.perp() * sign * d);
                    for (x, y) in [(&a, &b), (&b, &a)] {
                        let h = directed(x, y, false, MID, 10).unwrap();
                        assert_eq!((h.lower_px, h.upper_px), (d, d));
                    }
                }
            }
        }
        assert!(anchor(V2::ZERO, V2::splat(num(4) / num(10)))[0] > MID);
    }
    #[test]
    fn direction_and_budget() {
        let p = |x| V2::new(x, ZERO);
        let a = [p(ZERO), p(num(8))];
        let b = [p(ZERO), p(num(10))];
        assert_eq!(directed(&a, &b, false, MID, 0).unwrap().upper_px, ZERO);
        assert_eq!(directed(&b, &a, false, MID, 0).unwrap().lower_px, TWO);
        let c = [p(ZERO), p(num(5)), p(num(10))];
        let h = directed(&b, &c, false, MID, 0).unwrap();
        assert!(h.lower_px <= MID && h.upper_px > MID);
        assert!(directed(&b, &c, false, MID, 10).unwrap().upper_px <= MID);
        let spike = [
            p(ZERO),
            p(num(11) / num(100)),
            V2::new(num(12) / num(100), num(75) / num(100)),
            p(num(13) / num(100)),
            p(num(10)),
        ];
        assert_eq!(
            directed(&spike, &b, false, MID, 10).unwrap().lower_px,
            num(75) / num(100)
        );
    }
}

#[cfg(test)]
mod alignment_projection {
    use super::*;
    #[test]
    fn rotated_asymmetric_camera() {
        use crate::fixed::*;
        for lens in [
            json!({"kind":"ortho","px_per_mm":3}),
            json!({"kind":"perspective","focal_px":(q(5273)/q(10)),"distance_mm":100}),
        ] {
            let mut camera = json!({"calibrated":true,"target_mm":[0,0,0],"principal_px":[(q(12325)/q(100)),(q(87125)/q(1000))],"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"lens":lens});
            let c = serde_json::from_value::<Camera>(camera.clone())
                .unwrap()
                .projection()
                .unwrap();
            let a = c.unproject(V2::splat(MID), c.focal).unwrap();
            let scale = if c.perspective { ONE } else { q(3) };
            assert!(
                (a.x * scale + q(12275) / q(100)).abs() < (q(1) / q(1000000000u128))
                    && (a.y * scale - q(86625) / q(1000)).abs() < (q(1) / q(1000000000u128))
            );
            let hit = c.plane(c.principal, [ZERO, ZERO, ONE, q(8)]).unwrap();
            assert!(hit.distance(V3::Z * q(8)) < (q(1) / q(1000000000u128)));
            assert!(c.plane(c.principal, [ONE, ZERO, ZERO, q(8)]).is_err());
            camera["yaw_deg"] = json!(q(273) / q(10));
            camera["pitch_deg"] = json!((-q(215) / q(10)));
            camera["roll_deg"] = json!(q(12));
            let c = serde_json::from_value::<Camera>(camera)
                .unwrap()
                .projection()
                .unwrap();
            for z in [MID, q(1275) / q(10), q(452)] {
                for p in [V2::new(MID, MID), V2::new(q(3205) / q(10), q(2385) / q(10))] {
                    let world = c.unproject(p, z).unwrap();
                    assert!(c.project(world).unwrap().0.distance(p) < (q(1) / q(1000000u128)));
                    assert!((c.back.dot(c.origin - world) - z).abs() < (q(1) / q(100000000u128)))
                }
            }
        }
    }
    #[test]
    fn float_storage() {
        // Retain the original coarse storage counterexample at 8192 metres.
        let nm = 8_192_000_489_000i64;
        let original = num(nm) / num(1_000_000_000);
        let error = |v: Q| (v - num(8192)) * num(1000);
        assert!((error(original) - num(489) / num(1000)).abs() < (num(1) / num(100000000u128)));
        let stored = (original * num(1024)).round() / num(1024);
        assert_eq!(error(stored), num(125) / num(128));
        assert!(anchor(V2::new(error(stored), ZERO), V2::ZERO)[0] > MID);
        let bytes = serde_json::to_vec(&nm).unwrap();
        let loaded: i64 = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded, nm);
        assert!(
            anchor(
                V2::new(error(num(loaded) / num(1_000_000_000)), ZERO),
                V2::ZERO
            )[1] < MID
        );
    }
    #[test]
    fn separate_error_domains() {
        let x = |u| V2::new(u, ZERO);
        assert_eq!(
            anchor(x(num(100)), x(num(100375) / num(1000))),
            [(num(375) / num(1000)); 2]
        );
        assert_eq!(
            anchor(x(num(100375) / num(1000)), x(num(10075) / num(100))),
            [(num(375) / num(1000)); 2]
        );
        assert_eq!(
            anchor(x(num(100)), x(num(10075) / num(100))),
            [(num(75) / num(100)); 2]
        );
        let errors: Vec<_> = (0..1000)
            .map(|i| anchor(x(ZERO), x(if i < 990 { num(1) / num(10) } else { num(4) }))[0])
            .collect();
        assert!((errors.iter().map(|&x| x * x).sum::<Q>() / num(1000)).sqrt() < MID);
        assert_eq!(errors.into_iter().fold(ZERO, Q::max), num(4));
    }
}
