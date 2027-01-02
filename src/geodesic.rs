//! Bounded continuous propagation on a polyhedral surface. A shortest path
//! between vertices is straight in its unfolded face strip. A segment emits
//! parallel rays from its interior and radial rays from its endpoints.
//! Keep the illuminated interval of each crossed edge, not just the face ID.
use super::*;
use crate::gpu_fixed::Wide;
type Face = [usize; 3];
type Window = [V4; 2];
fn plane(axis: V3, anchor: V3) -> V4 {
    axis.extend(axis.dot(anchor))
}
fn side(h: V4, p: V3) -> Q {
    h.truncate().dot(p) - h.w
}
fn eps() -> Q {
    ONE / q(1_000_000_000_000u64)
}
fn clip([p, r]: [V3; 2], planes: &[V4]) -> Option<[V3; 2]> {
    let (mut lo, mut hi) = (ZERO, ONE);
    for &h in planes {
        let (x, y) = (side(h, p), side(h, r));
        if x < ZERO && y < ZERO {
            return None;
        }
        if x < ZERO {
            lo = lo.max(x / (x - y))
        }
        if y < ZERO {
            hi = hi.min(x / (x - y))
        }
        if hi <= lo {
            return None;
        }
    }
    let (a, b) = (p.lerp(r, lo), p.lerp(r, hi));
    (a.distance_squared(b) > eps() * eps()).then_some([a, b])
}
fn point_distance(p: V3, [a, b]: [V3; 2]) -> Q {
    let e = b - a;
    p.distance(a + e * ((p - a).dot(e) / e.length_squared()).clamp(ZERO, ONE))
}
#[derive(Clone, Copy)]
enum Source {
    Point { origin: V3, cost: Q },
    Parallel { origin: V3, direction: V3 },
}
#[derive(Clone, Copy)]
struct Patch {
    source: Source,
    window: Window,
}
impl Patch {
    fn distance(self, p: V3) -> Option<Q> {
        if self.window.iter().any(|&h| side(h, p) < -eps()) {
            return None;
        }
        match self.source {
            Source::Point { origin, cost } => Some(cost + origin.distance(p)),
            Source::Parallel { origin, direction } => {
                let d = (p - origin).dot(direction);
                (d >= -eps()).then_some(d.max(ZERO))
            }
        }
    }
    // Rebuild the two limiting rays in the receiving plane. The opposite
    // half-space of the hinge is implicit in the receiving triangle.
    fn cross(self, edge: [V3; 2], n: V3, m: V3, reach: Q) -> Option<Self> {
        let [p, r] = edge;
        let axis = (r - p).normalize();
        let inward = n.cross(axis);
        let next = m.cross(axis);
        let rotate = |v: V3| axis * v.dot(axis) + next * v.dot(inward);
        let unfold = |v: V3| p + rotate(v - p);
        match self.source {
            Source::Point { origin, cost } => {
                let height = inward.dot(origin - p);
                if height < -eps() {
                    return None;
                }
                let [a, b] = clip(edge, &self.window)?;
                if cost + point_distance(origin, [a, b]) >= reach {
                    return None;
                }
                let origin = unfold(origin);
                let window = if height.abs() <= eps() {
                    if point_distance(origin, [a, b]) > eps() {
                        return None;
                    }
                    [V4::ZERO; 2]
                } else {
                    let ray = |a: V3, b: V3| {
                        let v = m.cross(a - origin).normalize();
                        plane(if v.dot(b - origin) < ZERO { -v } else { v }, origin)
                    };
                    [ray(a, b), ray(b, a)]
                };
                Some(Self {
                    source: Source::Point { origin, cost },
                    window,
                })
            }
            Source::Parallel { origin, direction } => {
                if direction.dot(inward) >= -eps() {
                    return None;
                }
                let [a, b] = clip(
                    edge,
                    &[self.window[0], self.window[1], plane(direction, origin)],
                )?;
                if (a - origin).dot(direction).min((b - origin).dot(direction)) >= reach {
                    return None;
                }
                let direction = rotate(direction).normalize();
                let u = m.cross(direction);
                let u = if u.dot(b - a) > ZERO { u } else { -u };
                Some(Self {
                    source: Source::Parallel {
                        origin: unfold(origin),
                        direction,
                    },
                    window: [plane(u, a), plane(-u, b)],
                })
            }
        }
    }
    fn packed(self, next: u32) -> Result<[Wide; 4]> {
        let (a, b) = match self.source {
            Source::Point { origin, cost } => (origin.extend(ONE), V3::ZERO.extend(cost)),
            Source::Parallel { origin, direction } => (origin.extend(TWO), direction.extend(ZERO)),
        };
        record([a, b, self.window[0], self.window[1]], next)
    }
}

// Exactly the sign and rounding of readMetricCore, performed once per
// window instead of at every texel. The integral kind needs only one word.
// Its unused fractional word links to the preceding window of this face.
fn record(rows: [V4; 4], next: u32) -> Result<[Wide; 4]> {
    let mut out = [Wide::default(); 4];
    for (row, v) in out.iter_mut().zip(rows) {
        for (pair, x) in row.0.as_chunks_mut::<2>().0.iter_mut().zip(v.to_array()) {
            let raw = (x * q(1u64 << 32)).round();
            if !raw.is_finite() || raw <= q(i64::MIN) || raw > q(i64::MAX) {
                return Err(invalid(format!("window component {x} outside Q31.32")));
            }
            let bits = raw.int() as u64;
            pair.copy_from_slice(&[bits as u32, (bits >> 32) as u32]);
        }
    }
    out[0].0[6] = next;
    Ok(out)
}
struct Surface<'a> {
    pts: &'a [V3],
    faces: &'a [Face],
    adjacent: Vec<[Option<usize>; 3]>,
    incident: Vec<Vec<usize>>,
    normals: Vec<V3>,
    turn: Vec<bool>,
}
fn invalid(msg: impl Into<String>) -> Error {
    Error::new("invalid_surface_stroke", msg)
}
impl<'a> Surface<'a> {
    fn new(pts: &'a [V3], faces: &'a [Face]) -> Result<Self> {
        let mut edges = BTreeMap::new();
        let mut incident = vec![vec![]; pts.len()];
        let mut normals = vec![];
        let mut turn = vec![false; pts.len()];
        let mut angles = vec![ZERO; pts.len()];
        for (i, &f) in faces.iter().enumerate() {
            let [a, b, c] = f.map(|k| pts[k]);
            normals.push(
                (b - a)
                    .cross(c - a)
                    .try_normalize()
                    .ok_or_else(|| invalid(format!("degenerate face {i}")))?,
            );
            for j in 0..3 {
                let (u, v, w) = (f[j], f[(j + 1) % 3], f[(j + 2) % 3]);
                if edges.insert((u, v), i).is_some() {
                    return Err(invalid(format!("nonmanifold edge {u},{v}")));
                }
                incident[u].push(i);
                let (x, y) = (pts[v] - pts[u], pts[w] - pts[u]);
                angles[u] += x.cross(y).length().atan2(x.dot(y));
            }
        }
        let adjacent = faces
            .iter()
            .map(|f| {
                std::array::from_fn(|j| {
                    let (u, v) = (f[j], f[(j + 1) % 3]);
                    let opposite = edges.get(&(v, u)).copied();
                    if opposite.is_none() {
                        turn[u] = true;
                        turn[v] = true
                    }
                    opposite
                })
            })
            .collect();
        for (v, sum) in angles.into_iter().enumerate() {
            turn[v] |= sum > TAU + eps();
        }
        Ok(Self {
            pts,
            faces,
            adjacent,
            incident,
            normals,
            turn,
        })
    }
    #[cfg(test)]
    fn propagate(&self, segments: &[SurfaceSegment], reach: Q) -> Result<Vec<Vec<Patch>>> {
        let mut atlas = vec![vec![]; self.faces.len()];
        self.visit(segments, reach, |i, patch| {
            atlas[i].push(patch);
            Ok(())
        })?;
        Ok(atlas)
    }
    fn visit(
        &self,
        segments: &[SurfaceSegment],
        reach: Q,
        mut emit: impl FnMut(usize, Patch) -> Result<()>,
    ) -> Result<()> {
        let ids: BTreeMap<_, _> = self
            .faces
            .iter()
            .copied()
            .enumerate()
            .map(|(i, f)| (f, i))
            .collect();
        let mut best = vec![reach; self.pts.len()];
        let mut events = BTreeSet::<(Q, usize)>::new();
        let mut work = vec![];
        let mut strip = vec![false; self.faces.len()];
        let mut sources = segments.iter();
        // A reachable corner plus the longer incident edge bounds distance
        // everywhere in its triangle. No ray entering above that bound can
        // shorten a path through this face.
        let mut upper = vec![reach; self.faces.len()];
        loop {
            if let Some(s) = sources.next() {
                let &first = ids
                    .get(&s.vertices)
                    .ok_or_else(|| invalid("expected ordered face vertex indices"))?;
                if s.barycentric.iter().any(|p| {
                    p.min_element() < ZERO
                        || p.max_element() > ONE
                        || (p.element_sum() - ONE).abs() > eps()
                }) {
                    return Err(invalid("expected nonnegative barycentrics summing to one"));
                }
                let [x, y, z] = s.vertices.map(|i| self.pts[i]);
                let [a, b] = s.barycentric.map(|v| x * v.x + y * v.y + z * v.z);
                if a.distance_squared(b) < ONE / q(1_000_000_000) {
                    return Err(invalid("segment too short for Q31.32 distance"));
                }
                for origin in [a, b] {
                    let source = Source::Point { origin, cost: ZERO };
                    work.push((
                        first,
                        Patch {
                            source,
                            window: [V4::ZERO; 2],
                        },
                        false,
                    ));
                }
                let tangent = (b - a).normalize();
                let axis = self.normals[first].cross(tangent);
                for direction in [axis, -axis] {
                    let source = Source::Parallel {
                        origin: a,
                        direction,
                    };
                    work.push((
                        first,
                        Patch {
                            source,
                            window: [plane(tangent, a), plane(-tangent, b)],
                        },
                        false,
                    ));
                }
            } else if let Some((cost, u)) = events.pop_first() {
                let source = Source::Point {
                    origin: self.pts[u],
                    cost,
                };
                for &face in &self.incident[u] {
                    work.push((
                        face,
                        Patch {
                            source,
                            window: [V4::ZERO; 2],
                        },
                        false,
                    ));
                }
            } else {
                break;
            }
            while let Some((i, patch, leave)) = work.pop() {
                if leave {
                    strip[i] = false;
                    continue;
                }
                let f = self.faces[i];
                emit(i, patch)?;
                strip[i] = true;
                work.push((i, patch, true));
                for j in 0..3 {
                    let (u, v) = (f[j], f[(j + 1) % 3]);
                    if let Some(cost) = patch.distance(self.pts[u]) {
                        if cost < upper[i] {
                            let r = self.pts[u]
                                .distance(self.pts[v])
                                .max(self.pts[u].distance(self.pts[f[(j + 2) % 3]]));
                            upper[i] = upper[i].min(cost + r + eps());
                        }
                        if (self.turn[u] || cost <= eps()) && cost < best[u] {
                            events.remove(&(best[u], u));
                            best[u] = cost;
                            events.insert((cost, u));
                        }
                    }
                    let Some(k) = self.adjacent[i][j] else {
                        continue;
                    };
                    if strip[k] {
                        continue;
                    }
                    if let Some(next) = patch.cross(
                        [self.pts[u], self.pts[v]],
                        self.normals[i],
                        self.normals[k],
                        upper[k],
                    ) {
                        work.push((k, next, false));
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super) fn compile(
    pts: &[V3],
    faces: &[Face],
    segments: &[SurfaceSegment],
    reach: Q,
    data: &mut Vec<[Wide; 4]>,
) -> Result<()> {
    let surface = Surface::new(pts, faces)?;

    // Only use the compact segment evaluator when every source has a
    // straight surface path to every point of the destination triangle.
    // This requires a single triangle or a convex, coplanar pair.
    let mut direct = vec![vec![]; faces.len()];
    let face_ids: BTreeMap<_, _> = faces
        .iter()
        .copied()
        .enumerate()
        .map(|(i, f)| (f, i))
        .collect();
    for s in segments {
        let &first = face_ids
            .get(&s.vertices)
            .ok_or_else(|| invalid("expected ordered face vertex indices"))?;
        let [x, y, z] = s.vertices.map(|j| pts[j]);
        let ab = s.barycentric.map(|v| x * v.x + y * v.y + z * v.z);
        direct[first].push(ab);
        for j in 0..3 {
            let Some(k) = surface.adjacent[first][j] else {
                continue;
            };
            let [p, r, v] = std::array::from_fn(|l| pts[s.vertices[(j + l) % 3]]);
            let other = pts[*faces[k].iter().find(|t| !s.vertices.contains(t)).unwrap()];
            let n = surface.normals[first];
            let left = |u: V3| (other - v).cross(u - v).dot(n);
            if n.dot(other - p).abs() <= eps() && left(p) * left(r) <= ZERO {
                direct[k].push(ab);
            }
        }
    }
    // 32 face heads per row. Absolute record offsets, zero terminates.
    // Emit directly into the D3D12 SRV, without a second full CPU atlas.
    let base = data.len();
    data.resize(base + faces.len().div_ceil(32), [Wide::default(); 4]);
    enum Entry<'a> {
        Ray(&'a Patch),
        Segment([V3; 2]),
    }
    let mut push = |i: usize, entry: Entry| -> Result<()> {
        let at = u32::try_from(data.len())
            .map_err(|_| invalid("D3D12 surface record address overflow"))?;
        let head = &mut data[base + i / 32][i / 8 % 4].0[i % 8];
        let next = *head;
        *head = at;
        let row = match entry {
            Entry::Ray(p) => p.packed(next)?,
            Entry::Segment([a, b]) => {
                record([a.extend(ZERO), b.extend(ZERO), V4::ZERO, V4::ZERO], next)?
            }
        };
        data.push(row);
        Ok(())
    };
    surface.visit(segments, reach, |i, p| {
        if direct[i].len() != segments.len() {
            push(i, Entry::Ray(&p))?;
        }
        Ok(())
    })?;
    for (i, pairs) in direct.into_iter().enumerate() {
        if pairs.len() == segments.len() {
            for pair in pairs {
                push(i, Entry::Segment(pair))?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn p(x: i32, y: i32, z: i32) -> V3 {
        V3::new(q(x), q(y), q(z))
    }
    fn distance(patches: &[Patch], x: V3) -> Q {
        patches
            .iter()
            .filter_map(|p| p.distance(x))
            .min()
            .expect("no valid surface ray")
    }
    #[test]
    fn around_hole_requires_two_boundary_turns() {
        let mut pts = vec![];
        for y in [0, 1, 3, 4] {
            for x in [0, 1, 3, 4] {
                pts.push(p(x, y, 0))
            }
        }
        let mut faces = vec![];
        for i in [0, 1, 2, 4, 6, 8, 9, 10] {
            faces.extend([[i, i + 1, i + 5], [i, i + 5, i + 4]])
        }
        let src = SurfaceSegment {
            vertices: [4, 5, 9],
            barycentric: [p(2, 1, 1) / q(4), p(2, 0, 2) / q(4)],
        };
        let at = p(7, 4, 0) / TWO;
        let surface = Surface::new(&pts, &faces).unwrap();
        let a = surface.propagate(&[src], q(5)).unwrap();
        let want = (q(2).sqrt() + q(5).sqrt()) / TWO + TWO;
        for i in [8, 9] {
            assert!((distance(&a[i], at) - want).abs() < eps())
        }
    }
    #[test]
    fn competing_strips_on_square_tube() {
        let mut pts = vec![];
        for z in [0, 4] {
            for (x, y) in [(0, 0), (1, 0), (1, 1), (0, 1)] {
                pts.push(p(x, y, z))
            }
        }
        let mut faces = vec![];
        for i in 0..4 {
            let j = (i + 1) % 4;
            faces.extend([[i, j, j + 4], [i, j + 4, i + 4]])
        }
        // Segment on the first panel at z=1, x=1/4..3/4.
        let src = SurfaceSegment {
            vertices: faces[0],
            barycentric: [p(3, 0, 1) / q(4), p(1, 2, 1) / q(4)],
        };
        let a = Surface::new(&pts, &faces)
            .unwrap()
            .propagate(&[src], q(3))
            .unwrap();
        for i in 1..10 {
            let x = q(i) / q(10);
            let at = V3::new(x, ONE, ONE);
            let d = distance(&a[if x <= q(3) / q(4) { 4 } else { 5 }], at);
            let want = q(5) / q(4) + x.min(ONE - x);
            assert!((d - want).abs() < eps(), "x={x} d={d} expected={want}");
        }
        let hinge = distance(&a[2], V3::new(ONE, MID, ONE));
        assert!((hinge - q(3) / q(4)).abs() < eps());
    }
    #[test]
    fn disconnected_layers_have_no_windows() {
        let mut pts = vec![p(0, 0, 0), p(4, 0, 0), p(0, 4, 0)];
        for i in 0..3 {
            pts.push(pts[i] + V3::Z / q(100))
        }
        let faces = [[0, 1, 2], [3, 4, 5]];
        let source = SurfaceSegment {
            vertices: faces[0],
            barycentric: [p(1, 2, 1) / q(4), p(1, 1, 2) / q(4)],
        };
        let a = Surface::new(&pts, &faces)
            .unwrap()
            .propagate(&[source], TWO)
            .unwrap();
        assert!(a[1].is_empty());
    }

    #[test]
    fn corrugated_high_poly_exceeds_old_window_budget() {
        let n = 184;
        let mut pts = vec![];
        let mut faces = vec![];
        for y in 0..=n {
            for x in 0..=n {
                pts.push(p(x as i32, y as i32, ((x % 5) * (y % 3)) as i32));
                if x < n && y < n {
                    let i = y * (n + 1) + x;
                    faces.extend([[i, i + 1, i + n + 2], [i, i + n + 2, i + n + 1]]);
                }
            }
        }
        let segments: Vec<_> = faces
            .iter()
            .map(|&vertices| SurfaceSegment {
                vertices,
                barycentric: [p(2, 1, 1) / q(4), p(1, 2, 1) / q(4)],
            })
            .collect();
        let mut data = vec![[Wide::default(); 4]; 3];
        compile(&pts, &faces, &segments, ONE / q(100), &mut data).unwrap();
        let mut count = 0;
        for i in 0..faces.len() {
            let mut j = data[3 + i / 32][i / 8 % 4].0[i % 8];
            let mut kinds = vec![];
            while j != 0 {
                let a = data[j as usize][0].0;
                kinds.push(a[7]);
                assert!(a[6] < j);
                j = a[6];
                count += 1;
            }
            assert_eq!(kinds, [1, 1, 2, 2]);
        }
        let old = (faces.len() + count * 4) * 128;
        let bytes = (data.len() - 3) * 128;
        println!(
            "faces={} windows={count} old_bytes={old} packed_bytes={bytes}",
            faces.len()
        );
        assert!(old > 128 * 1024 * 1024 && bytes < 36 * 1024 * 1024);
    }
}
