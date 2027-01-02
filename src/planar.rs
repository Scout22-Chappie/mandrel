//! Constrained triangulation of planar sections, including nested contours.
//! Build a lexicographic hull, recover constraints by edge flips, then
//! legalize free diagonals. All orientation and circle predicates use the
//! integer coordinates before division by the fixed-point scale.
use crate::fixed::{V2, determinant};
use bnum::{
    cast::As,
    types::{I1024, I2048},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Edge = [usize; 2];
type Tri = [usize; 3];
fn key(a: usize, b: usize) -> Edge {
    [a.min(b), a.max(b)]
}
fn edges([a, b, c]: Tri) -> [Edge; 3] {
    [[a, b], [b, c], [c, a]]
}
fn canonical([a, b, c]: Tri) -> Tri {
    if a < b && a < c {
        [a, b, c]
    } else if b < c {
        [b, c, a]
    } else {
        [c, a, b]
    }
}
// A translated incircle determinant has degree four in 257-bit
// differences. A positive sign is inside the circumcircle of CCW abc.
fn incircle(a: V2, b: V2, c: V2, d: V2) -> bool {
    let square = |p: V2| {
        let x = p.x.0.as_::<I1024>() - d.x.0.as_::<I1024>();
        let y = p.y.0.as_::<I1024>() - d.y.0.as_::<I1024>();
        (x * x + y * y).as_::<I2048>()
    };
    let term = |x, y, z| square(x) * determinant(d, y, z).as_::<I2048>();
    term(a, b, c) + term(b, c, a) + term(c, a, b) > I2048::default()
}
struct Net<'a> {
    p: &'a [V2],
    // Each directed edge has at most one triangle on its left.
    left: BTreeMap<Edge, usize>,
    fixed: BTreeSet<Edge>,
}
impl Net<'_> {
    fn add(&mut self, [a, b, c]: Tri) {
        debug_assert!(determinant(self.p[a], self.p[b], self.p[c]) > I1024::default());
        for (e, k) in [([a, b], c), ([b, c], a), ([c, a], b)] {
            let old = self.left.insert(e, k);
            debug_assert!(old.is_none());
        }
    }
    fn hull(&mut self) -> Result<Vec<usize>, String> {
        let mut order = (0..self.p.len()).collect::<Vec<_>>();
        order.sort_unstable_by_key(|&i| (self.p[i].x, self.p[i].y));
        if order.windows(2).any(|w| self.p[w[0]] == self.p[w[1]]) {
            return Err("coincident contour vertices".into());
        }
        for lower in [true, false] {
            let mut chain = Vec::new();
            for &k in &order {
                while chain.len() >= 2 {
                    let (a, b) = (chain[chain.len() - 2], chain[chain.len() - 1]);
                    let turn = determinant(self.p[a], self.p[b], self.p[k]);
                    if turn == I1024::default() || turn.is_negative() != lower {
                        break;
                    }
                    self.add(if lower { [b, a, k] } else { [a, b, k] });
                    chain.pop();
                }
                chain.push(k);
            }
        }
        Ok(order)
    }
    fn crosses(&self, [a, b]: Edge, [c, d]: Edge) -> bool {
        // Strict crossings require overlap on both axes. Keep touching
        // intervals for the exact orientation predicates below.
        let lo = self.p[a].min(self.p[b]);
        let hi = self.p[a].max(self.p[b]);
        let other_lo = self.p[c].min(self.p[d]);
        let other_hi = self.p[c].max(self.p[d]);
        if hi.x < other_lo.x || hi.y < other_lo.y || other_hi.x < lo.x || other_hi.y < lo.y {
            return false;
        }
        let opposite = |a: usize, b: usize, c: usize, d: usize| {
            let side = |k: usize| determinant(self.p[a], self.p[b], self.p[k]);
            let (x, y) = (side(c), side(d));
            x != I1024::default() && y != I1024::default() && x.is_negative() != y.is_negative()
        };
        opposite(a, b, c, d) && opposite(c, d, a, b)
    }
    fn flip(&mut self, [a, b]: Edge, c: usize, d: usize) {
        for t in [[a, b, c], [b, a, d]] {
            for e in edges(t) {
                self.left.remove(&e);
            }
        }
        self.add([a, d, c]);
        self.add([b, c, d]);
    }
    fn recover(&mut self, e: Edge) -> Result<(), String> {
        let [u, v] = e;
        let exists = |s: &Self| s.left.contains_key(&e) || s.left.contains_key(&[v, u]);
        if !exists(self) {
            let mut queue = self
                .left
                .keys()
                .copied()
                .filter(|&[a, b]| a < b && self.crosses(e, [a, b]))
                .collect::<VecDeque<_>>();
            let mut remaining = queue.len().saturating_add(1).saturating_pow(2);
            while let Some([a, b]) = queue.pop_front() {
                if remaining == 0 {
                    return Err(format!("unresolved constraint {e:?}"));
                }
                remaining -= 1;
                if self.fixed.contains(&[a, b]) {
                    return Err(format!("crossing constraints {e:?} and {a}-{b}"));
                }
                let (c, d) = (self.left[&[a, b]], self.left[&[b, a]]);
                if !self.crosses([a, b], [c, d]) {
                    queue.push_back([a, b]);
                    continue;
                }
                self.flip([a, b], c, d);
                if self.crosses(e, [c, d]) {
                    queue.push_back(key(c, d));
                }
            }
        }
        if !exists(self) {
            return Err(format!("missing contour constraint {e:?}"));
        }
        if !self.fixed.insert(e) {
            return Err(format!("overlapping contour constraint {e:?}"));
        }
        Ok(())
    }
    fn legalize(&mut self) {
        let mut queue = self
            .left
            .keys()
            .copied()
            .filter(|[a, b]| a < b)
            .collect::<VecDeque<_>>();
        while let Some([a, b]) = queue.pop_front() {
            if self.fixed.contains(&[a, b]) {
                continue;
            }
            let (Some(&c), Some(&d)) = (self.left.get(&[a, b]), self.left.get(&[b, a])) else {
                continue;
            };
            if self.crosses([a, b], [c, d]) && incircle(self.p[a], self.p[b], self.p[c], self.p[d])
            {
                self.flip([a, b], c, d);
                queue.extend([key(a, c), key(a, d), key(b, c), key(b, d)]);
            }
        }
    }
    fn interior(&self) -> Result<Vec<(Tri, u32)>, String> {
        let mut stack = Vec::new();
        for (&[a, b], &c) in &self.left {
            if !self.left.contains_key(&[b, a]) {
                stack.push((canonical([a, b, c]), self.fixed.contains(&key(a, b))));
            }
        }
        let mut parity = BTreeMap::new();
        while let Some((t, inside)) = stack.pop() {
            if let Some(&known) = parity.get(&t) {
                if inside != known {
                    return Err(format!("inconsistent contour parity at {t:?}"));
                }
                continue;
            }
            parity.insert(t, inside);
            for [a, b] in edges(t) {
                if let Some(&c) = self.left.get(&[b, a]) {
                    stack.push((
                        canonical([b, a, c]),
                        inside ^ self.fixed.contains(&key(a, b)),
                    ));
                }
            }
        }
        Ok(parity
            .into_iter()
            .filter(|(_, inside)| *inside)
            .map(|(t, _)| {
                let mut mask = 0;
                for (i, [a, b]) in edges(t).into_iter().enumerate() {
                    if self.fixed.contains(&key(a, b)) {
                        mask |= 1 << ((i + 2) % 3);
                    }
                }
                (t, mask)
            })
            .collect())
    }
}
pub fn triangulate(points: &[V2], lines: &BTreeSet<Edge>) -> Result<Vec<(Tri, u32)>, String> {
    let _perf = crate::perf::span("cdt_ns");
    let mut net = Net {
        p: points,
        left: BTreeMap::new(),
        fixed: BTreeSet::new(),
    };
    let order = net.hull()?;
    // Split constraints at collinear vertices before recovering them.
    for &[a, b] in lines {
        let (u, v) = (points[a], points[b]);
        let (lo, hi) = (u.min(v), u.max(v));
        // hull() already rejected duplicate points and established the
        // exact lexicographic order used to recover collinear sub-edges.
        let first = order.partition_point(|&i| points[i].x < lo.x);
        let end = order.partition_point(|&i| points[i].x <= hi.x);
        let mut previous = None;
        for &i in &order[first..end] {
            let p = points[i];
            if lo.y <= p.y && p.y <= hi.y && determinant(u, v, p) == I1024::default() {
                if let Some(j) = previous {
                    net.recover(key(j, i))?
                }
                previous = Some(i)
            }
        }
    }
    net.legalize();
    net.interior()
}

// Constrained circumcentre refinement with immutable boundary segments.
// The shortest side is opposite the minimum angle. By the sine rule the
// triangle needs refinement iff shortest^2 < 4 R^2 sin^2(limit).
// Reject encroachment of a boundary's diametral disk. In each pass insert
// only mutually separated centres, so a co-circular fan adds just one.
pub fn refine(
    points: &mut Vec<V2>,
    lines: &BTreeSet<Edge>,
    degrees: i32,
) -> Result<Vec<Tri>, String> {
    use crate::fixed::{TWO, ZERO, q};
    let threshold = (TWO * q(degrees).to_radians().sin()).powi(2);
    let budget = points.len().saturating_mul(11);
    loop {
        let triangles = triangulate(points, lines)?;
        let mut candidates = Vec::new();
        for &(t, _) in &triangles {
            let [a, b, c] = t.map(|i| points[i]);
            let (u, v) = (b - a, c - a);
            let (x, y, z) = (
                u.length_squared(),
                v.length_squared(),
                (c - b).length_squared(),
            );
            let denom = TWO * u.perp_dot(v);
            let offset = (u.perp() * y - v.perp() * x) / denom;
            let radius = offset.length_squared();
            let shortest = x.min(y).min(z);
            if !radius.is_finite() || shortest <= ZERO {
                return Err(format!("unresolved circumcircle at {t:?}"));
            }
            if shortest >= threshold * radius {
                continue;
            }
            let p = a + offset;
            if !p.is_finite() {
                return Err("circumcentre overflow".into());
            }
            // Any segment crossed on the path to an exterior centre can
            // block visibility. Test parity separately for nested loops.
            let mut inside = false;
            let mut blocked = false;
            for &[i, j] in lines {
                let (l, r) = (points[i], points[j]);
                if (p - l).dot(p - r) <= ZERO {
                    blocked = true;
                    break;
                }
                if (l.y > p.y) != (r.y > p.y) && determinant(l, r, p).is_negative() == (r.y < l.y) {
                    inside = !inside;
                }
            }
            if !inside || blocked {
                continue;
            }
            if points.iter().any(|&x| x.distance_squared(p) < shortest) {
                continue;
            }
            candidates.push((shortest, p));
        }
        if candidates.is_empty() {
            return Ok(triangles.into_iter().map(|(t, _)| t).collect());
        }
        candidates.sort_unstable_by_key(|&(s, p)| (s, p.x, p.y));
        let begin = points.len();
        for (s, p) in candidates {
            if points[begin..].iter().all(|&x| x.distance_squared(p) >= s) {
                if points.len() >= budget {
                    return Err("constrained refinement exhausted Steiner point budget".into());
                }
                points.push(p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::{ONE, ZERO, q};
    #[test]
    fn constrained_refinement_retains_rims_and_area() {
        for k in [4, 9, 13] {
            let mut p = vec![];
            for i in 0..k {
                for (x, y) in [(i, 0), (k, i), (k - i, k), (0, k - i)] {
                    p.push(V2::new(q(x), q(y)))
                }
            }
            let n = p.len();
            let lines = (0..n)
                .map(|i| [i, if i + 4 < n { i + 4 } else { (i + 1) % 4 }])
                .collect();
            let faces = refine(&mut p, &lines, 20).unwrap();
            assert!(p.len() > n);
            assert_eq!(faces.len(), 2 * p.len() - n - 2);
            let mut area = I1024::default();
            let mut border = BTreeSet::new();
            for t in faces {
                let [a, b, c] = t.map(|i| p[i]);
                let d = determinant(a, b, c);
                assert!(d > I1024::default());
                area += d;
                for [u, v] in edges(t) {
                    if !border.remove(&[v, u]) {
                        assert!(border.insert([u, v]));
                    }
                }
            }
            assert_eq!(border, lines);
            assert_eq!(area, (2 * k * k).as_::<I1024>() << 256u32);
        }
    }
    #[test]
    fn nested_rings_preserve_area_edges_and_order_independence() {
        for s in [1i64, 71, 1_000_000_007] {
            let p = |x: i64, y: i64| V2::new(q(s * x) + q(1i128 << 85), q(s * y) - q(1i128 << 84));
            let points = [
                p(0, 0),
                p(12, 0),
                p(12, 12),
                p(0, 12),
                p(2, 2),
                p(10, 2),
                p(10, 10),
                p(2, 10),
                p(4, 4),
                p(8, 4),
                p(8, 8),
                p(4, 8),
                p(6, 0),
                p(3, 1),
                p(7, 7),
            ];
            for step in [1, 2, 7, 11, 14] {
                let mut permuted = points;
                let index = |i| i * step % points.len();
                for (i, &v) in points.iter().enumerate() {
                    permuted[index(i)] = v;
                }
                let lines = (0..12)
                    .map(|i| key(index(i), index(i / 4 * 4 + (i + 1) % 4)))
                    .collect();
                let tris = triangulate(&permuted, &lines).unwrap();
                let mut area = ZERO;
                let mut boundary = 0;
                for (t, mask) in tris {
                    let [a, b, c] = t.map(|j| permuted[j]);
                    let double_area = (b - a).perp_dot(c - a);
                    assert!(double_area > ZERO);
                    area += double_area;
                    boundary += mask.count_ones();
                }
                assert_eq!(boundary, 13);
                assert_eq!(area, q(2 * (144 - 64 + 16)) * q(s) * q(s));
            }
            let bow = [[0, 2], [1, 3], [0, 1], [2, 3]].into_iter().collect();
            assert!(triangulate(&points[..4], &bow).is_err());
            let repeated = [points[0], points[0], points[3]];
            assert!(triangulate(&repeated, &BTreeSet::new()).is_err());
            assert!(incircle(p(0, 0), p(12, 0), p(12, 12), p(6, 6)));
            assert!(!incircle(p(0, 0), p(12, 0), p(12, 12), p(0, 12)));
            assert!(incircle(
                p(0, 0),
                p(12, 0),
                p(12, 12),
                p(0, 12) - V2::Y * ONE
            ));
        }
    }
}
