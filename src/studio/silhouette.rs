//! Clip projected feature edges against the *entire* evaluated draw list.
//! Orthographic depth and perspective reciprocal depth are both affine on
//! the image plane. Each covering triangle can hide at most one subinterval.
use super::*;
use crate::fixed::{q as num, *};
use bnum::{
    cast::As,
    types::{I256, I1024},
};

#[derive(Clone, Copy)]
struct Vertex {
    p: V2,
    order: Q,
}
struct Triangle {
    key: Key,
    face: usize,
    ids: [usize; 3],
    v: [Vertex; 3],
    min: V2,
    max: V2,
}
// Contiguous leaves retain the canonical draw order even at equal depths.
// Bounds only exclude boxes strictly disjoint from the complete source edge.
struct ScreenTree {
    lo: V2,
    hi: V2,
    range: std::ops::Range<usize>,
    children: Option<Box<[ScreenTree; 2]>>,
}
impl ScreenTree {
    fn build(tris: &[Triangle], start: usize) -> Self {
        let range = start..start + tris.len();
        if tris.len() <= 16 {
            let mut lo = V2::splat(Q::MAX);
            let mut hi = -lo;
            for t in tris {
                lo = lo.min(t.min);
                hi = hi.max(t.max);
            }
            return Self {
                lo,
                hi,
                range,
                children: None,
            };
        }
        let mid = tris.len() / 2;
        let a = Self::build(&tris[..mid], start);
        let b = Self::build(&tris[mid..], start + mid);
        Self {
            lo: a.lo.min(b.lo),
            hi: a.hi.max(b.hi),
            range,
            children: Some(Box::new([a, b])),
        }
    }
    fn query<'a>(&self, tris: &'a [Triangle], lo: V2, hi: V2, out: &mut Vec<&'a Triangle>) {
        if self.lo.max(hi) != hi || self.hi.min(lo) != lo {
            return;
        }
        if let Some(children) = &self.children {
            for child in children.iter() {
                child.query(tris, lo, hi, out);
            }
        } else {
            out.extend(
                tris[self.range.clone()]
                    .iter()
                    .filter(|tri| tri.min.max(hi) == hi && tri.max.min(lo) == lo),
            );
        }
    }
}
#[derive(Default, Serialize)]
pub(super) struct Visibility {
    #[serde(skip)]
    pub projection_px: Q,
    pub visible: Vec<Value>,
    pub hidden: Vec<Value>,
    pub ambiguous: Vec<Value>,
    pub clipped: Vec<Value>,
}
fn half_plane(lo: &mut Q, hi: &mut Q, a: Q, b: Q) -> bool {
    if a < ZERO && b < ZERO {
        return false;
    }
    if a < ZERO {
        *lo = (*lo).max(a / (a - b))
    }
    if b < ZERO {
        *hi = (*hi).min(a / (a - b))
    }
    *hi > *lo
}
// Determinants retain 256 fractional bits. Divide only after the
// orientation and coverage tests, preserving exact edge coincidences.
fn ratio(a: I1024, b: I1024) -> Result<Q> {
    let rounded = ((a.abs() << 128u32) + (b.abs() >> 1u32)) / b.abs();
    let x = rounded.as_::<I256>();
    if x.as_::<I1024>() != rounded || (x == I256::default() && a != I1024::default()) {
        return Err(Error::new(
            "precision_unverified",
            "unrepresentable visibility parameter",
        ));
    }
    Ok(Q(if a.is_negative() != b.is_negative() {
        -x
    } else {
        x
    }))
}
fn cover(tri: &Triangle, a: V2, b: V2) -> Result<Option<(Q, Q, Q, Q)>> {
    if tri.min.max(a.max(b)) != a.max(b) || tri.max.min(a.min(b)) != a.min(b) {
        return Ok(None);
    }
    let [p, q, r] = tri.v;
    let det = determinant(p.p, q.p, r.p);
    let sides = |v| {
        [(q.p, r.p), (r.p, p.p), (p.p, q.p)].map(|(l, h)| {
            let k = determinant(l, h, v);
            if det.is_negative() { -k } else { k }
        })
    };
    let u = sides(a);
    let v = sides(b);
    let (mut lo, mut hi) = (ZERO, ONE);
    for i in 0..3 {
        let (s, t) = (u[i], v[i]);
        if s.is_negative() && t.is_negative() {
            return Ok(None);
        }
        if s.is_negative() {
            lo = lo.max(ratio(s, s - t)?);
        }
        if t.is_negative() {
            hi = hi.min(ratio(s, s - t)?);
        }
        if lo >= hi {
            return Ok(None);
        }
    }
    let bary = |[l, m, n]: [I1024; 3]| -> Result<[Q; 3]> {
        Ok([
            ratio(l, det.abs())?,
            ratio(m, det.abs())?,
            ratio(n, det.abs())?,
        ])
    };
    let depth = |[l, m, n]: [Q; 3]| l * p.order + m * q.order + n * r.order;
    let (s, t) = (depth(bary(u)?), depth(bary(v)?));
    if !s.is_finite() || !t.is_finite() {
        return Err(Error::new(
            "precision_unverified",
            "visibility depth overflow",
        ));
    }
    Ok(Some((lo, hi, s, t)))
}
pub(super) fn extract(rev: &Revision, pose: Option<&glb::Pose>) -> Result<Visibility> {
    extract_impl(rev, pose, None)
}
pub(super) fn independent(
    rev: &Revision,
    pose: Option<&glb::Pose>,
    crease: Q,
) -> Result<Visibility> {
    extract_impl(rev, pose, Some(crease.to_radians().cos()))
}
fn extract_impl(rev: &Revision, pose: Option<&glb::Pose>, crease: Option<Q>) -> Result<Visibility> {
    let mut provenance = BTreeMap::new();
    let src = rev.src()?;
    let camera = rev.view.camera()?.projection()?;
    let size = rev.view.reference()?.size;
    let mut triangles = vec![];
    let mut candidates = vec![];
    let mut projection_px = ZERO;
    for key in blockout::keys(src)? {
        let geom = if let Some(pose) = pose {
            pose.evaluate(src, &rev.changes, key)?
        } else {
            src.geometry(key, &rev.changes)?
        };
        let w = if pose.is_some() {
            Affine::IDENTITY
        } else {
            src.world(key.node)?
        };
        let mut points = vec![];
        for &q in &geom.points {
            let world = w.transform_point3(q);
            let z = camera.back.dot(camera.origin - world);
            let p = camera.project(world)?.0;
            if crease.is_some() {
                projection_px = projection_px.max(subpixel::projection_error(&camera, w, q, p)?);
            }
            points.push(Vertex {
                p,
                order: if camera.perspective { ONE / z } else { -z },
            });
        }
        // Attribute seams often duplicate vertex slots on import. Use
        // positional incidence for the independent dihedral test, leaving
        // stored triangle and binding indices untouched.
        let mut shared = BTreeMap::new();
        let welded: Vec<_> = geom
            .points
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                if crease.is_some() {
                    *shared.entry(p).or_insert(i)
                } else {
                    i
                }
            })
            .collect();
        let mut adj = BTreeMap::<_, Vec<(usize, bool, V3)>>::new();
        let mut rim = BTreeSet::new();
        let mut incident = BTreeMap::new();
        for (face, &ids) in geom.faces.iter().enumerate() {
            let original = ids;
            let ids = ids.map(|i| welded[i]);
            let v = ids.map(|i| points[i]);
            let [a, b, c] = v.map(|p| p.p);
            let det = determinant(a, b, c);
            for (i, j) in edges(ids) {
                if crease.is_some() {
                    let [a, b, c] = original.map(|k| w.transform_point3(geom.points[k]));
                    adj.entry((i.min(j), i.max(j))).or_default().push((
                        face,
                        det.is_negative(),
                        (b - a).cross(c - a).normalize_or_zero(),
                    ));
                }
                *incident.entry((i.min(j), i.max(j))).or_insert(0) += 1;
            }
            if det == I1024::default() {
                continue;
            }
            triangles.push(Triangle {
                key,
                face,
                ids,
                v,
                min: a.min(b).min(c),
                max: a.max(b).max(c),
            });
            if det.is_negative() {
                for (i, j) in edges(ids) {
                    if !rim.remove(&(j, i)) {
                        rim.insert((i, j));
                    }
                }
            }
        }
        for ((a, b), count) in incident {
            if count == 1 && !rim.contains(&(b, a)) {
                rim.insert((a, b));
            }
        }
        if let Some(cos) = crease {
            for ((i, j), faces) in adj {
                let mut role = "outer";
                if !rim.contains(&(i, j)) && !rim.contains(&(j, i)) {
                    if faces.len() != 2
                        || !faces.iter().all(|f| f.1)
                        || faces[0].2.dot(faces[1].2) >= cos
                    {
                        continue;
                    }
                    role = "crease";
                    rim.insert((i, j));
                }
                provenance.insert(
                    (key, i, j),
                    (role, faces.iter().map(|f| f.0).collect::<Vec<_>>()),
                );
            }
        }
        for (i, j) in rim {
            candidates.push((key, [i, j], points[i], points[j], None))
        }
        if crease.is_some() {
            continue;
        }
        for (id, b) in &rev.view.bindings {
            if b.key != key || rev.view.line(id)?.closed {
                continue;
            }
            blockout::connected(&geom, b, false)?;
            for pair in b.vertices.windows(2) {
                candidates.push((
                    key,
                    [pair[0], pair[1]],
                    points[pair[0]],
                    points[pair[1]],
                    Some(id),
                ))
            }
        }
    }
    triangles.sort_by_key(|a| a.min.x);
    let tree = ScreenTree::build(&triangles, 0);
    let mut nearby = vec![];
    let mut report = Visibility {
        projection_px,
        ..Visibility::default()
    };
    for (key, edge, a, b, feature) in candidates {
        let p = a.p;
        let q = b.p;
        let mut lo = ZERO;
        let mut hi = ONE;
        if p == q {
            report
                .ambiguous
                .push(json!({"key":key,"edge":edge,"reason":"collapsed projection"}));
            continue;
        }
        for k in 0..2 {
            if !half_plane(&mut lo, &mut hi, p[k], q[k])
                || !half_plane(&mut lo, &mut hi, num(size[k]) - p[k], num(size[k]) - q[k])
            {
                hi = lo;
                break;
            }
        }
        if lo > ZERO || hi < ONE {
            report
                .clipped
                .push(json!({"key":key,"edge":edge,"interval":[lo,hi]}))
        }
        if lo >= hi {
            continue;
        }
        let mut cuts = vec![lo, hi];
        let mut spans = vec![];
        nearby.clear();
        tree.query(&triangles, p.min(q), p.max(q), &mut nearby);
        for &tri in &nearby {
            if tri.key == key && edge.iter().all(|x| tri.ids.contains(x)) {
                continue;
            }
            let Some((l, h, s, t)) = cover(tri, p, q)? else {
                continue;
            };
            let x = l.max(lo);
            let y = h.min(hi);
            if x >= y {
                continue;
            }
            let ds = s - a.order;
            let dt = t - b.order;
            let uncertainty = num(64)
                * (ONE / num(1u64 << 52))
                * (s.abs() + t.abs() + a.order.abs() + b.order.abs() + ONE);
            let slope = dt - ds;
            if slope != ZERO {
                let root = -ds / slope;
                if root > x && root < y {
                    cuts.push(root)
                }
            }
            cuts.extend([x, y]);
            spans.push((x, y, ds, slope, uncertainty, tri));
        }
        // The closest occluder may change inside an interval even if both
        // faces stay in front of the feature for the entire interval.
        for (i, &(l, h, d, s, eps, _)) in spans.iter().enumerate() {
            for &(u, v, e, t, other_eps, _) in &spans[..i] {
                if l >= v || u >= h || s == t {
                    continue;
                }
                let root = (e - d) / (s - t);
                if root > l.max(u) && root < h.min(v) && d + root * s > eps.min(other_eps) {
                    cuts.push(root);
                }
            }
            for offset in [-eps, eps] {
                if s != ZERO {
                    let root = (offset - d) / s;
                    if l < root && root < h {
                        cuts.push(root);
                    }
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let m = (pair[0] + pair[1]) * MID;
            let mut nearest = None;
            let mut tied = false;
            let mut is_outer = true;
            for &(l, h, d, s, eps, tri) in &spans {
                if m < l || m > h {
                    continue;
                }
                let diff = d + s * m;
                if diff.abs() <= eps && tri.key != key {
                    tied = true
                }
                if diff > eps && nearest.is_none_or(|(best, _): (Q, &Triangle)| diff > best) {
                    nearest = Some((diff, tri))
                }
                // The triangle interior can cover the far side of a candidate rim.
                if tri
                    .v
                    .iter()
                    .any(|v| determinant(p, q, v.p) > I1024::default())
                {
                    is_outer = false
                }
            }
            let mut piece = json!({"key":key,"edge":edge,"feature":feature,"interval":pair,"points_px":[p.lerp(q,pair[0]),p.lerp(q,pair[1])],"scene_boundary":is_outer});
            if crease.is_some() {
                let [i, j] = edge;
                let (role, faces) = &provenance[&(key, i.min(j), i.max(j))];
                piece["role"] = json!(role);
                piece["faces"] = json!(faces);
                piece["interface"] = json!(
                    spans
                        .iter()
                        .any(|&(l, h, _, _, _, tri)| tri.key != key && l <= m && m <= h)
                );
            }
            if let Some((_, tri)) = nearest {
                piece["occluder"] = json!({"key":tri.key,"face":tri.face});
                report.hidden.push(piece)
            } else if tied {
                report.ambiguous.push(piece)
            } else {
                report.visible.push(piece)
            }
        }
    }
    Ok(report)
}

// Segment/ray intersection intervals in original pixels. All depth order
// crossings become cuts before the frontmost face is selected.
pub(super) fn cast(
    rev: &Revision,
    pose: Option<&glb::Pose>,
    key: Key,
    points: &[V2],
    closed: bool,
) -> Result<(Vec<Vec<surface_path::Input>>, Vec<Value>)> {
    let src = rev.src()?;
    let cam = rev.view.camera()?.projection()?;
    let mut tris = vec![];
    let keys = blockout::keys(src)?;
    if !keys.contains(&key) {
        return Err(bad("unknown projection key"));
    }
    for k in keys {
        let (g, world) = if let Some(p) = pose {
            (p.evaluate(src, &rev.changes, k)?, Affine::IDENTITY)
        } else {
            (src.geometry(k, &rev.changes)?, src.world(k.node)?)
        };
        let verts = g
            .points
            .iter()
            .map(|&p| {
                let pt = world.transform_point3(p);
                let z = cam.back.dot(cam.origin - pt);
                Ok(Vertex {
                    p: cam.project(pt)?.0,
                    order: if cam.perspective { ONE / z } else { -z },
                })
            })
            .collect::<Result<Vec<_>>>()?;
        for (face, ids) in g.faces.into_iter().enumerate() {
            let v = ids.map(|i| verts[i]);
            let [a, b, c] = v.map(|t| t.p);
            if determinant(a, b, c) != I1024::default() {
                tris.push(Triangle {
                    key: k,
                    ids,
                    face,
                    v,
                    min: a.min(b).min(c),
                    max: a.max(b).max(c),
                })
            }
        }
    }
    let tree = ScreenTree::build(&tris, 0);
    let mut runs = vec![];
    let mut active = vec![];
    let mut gaps = vec![];
    let mut last: Option<&Triangle> = None;
    for (segment, (p, r)) in subpixel::segments(points, closed).enumerate() {
        let mut near = vec![];
        tree.query(&tris, p.min(r), p.max(r), &mut near);
        let mut cuts = vec![ZERO, ONE];
        let mut spans = vec![];
        for t in near {
            if let Some((l, h, a, b)) = cover(t, p, r)? {
                cuts.extend([l, h]);
                for &(u, v, c, d, _) in &spans {
                    if b - a != d - c {
                        let x = (c - a) / (b - a - (d - c));
                        if x > l.max(u) && x < h.min(v) {
                            cuts.push(x)
                        }
                    }
                }
                spans.push((l, h, a, b, t));
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for win in cuts.windows(2) {
            let mid = (win[0] + win[1]) * MID;
            let mut hits = spans
                .iter()
                .filter(|&&(l, h, ..)| l <= mid && mid <= h)
                .map(|&(_, _, a, b, t)| (a + (b - a) * mid, t))
                .collect::<Vec<_>>();
            hits.sort_by_key(|v| -v.0);
            let reason = if hits.is_empty() {
                Some("miss")
            } else if hits[0].1.key != key {
                Some(if hits.iter().any(|x| x.1.key == key) {
                    "occluded"
                } else {
                    "other_part"
                })
            } else if hits.len() > 1 && (hits[0].0 - hits[1].0).abs() < ONE / num(1_000_000_000u64)
            {
                Some("ambiguous")
            } else {
                None
            };
            if let Some(reason) = reason {
                gaps.push(json!({"segment":segment,"interval":win,"reason":reason,"front":hits.first().map(|x|x.1.key)}));
                if !active.is_empty() {
                    runs.push(std::mem::take(&mut active))
                }
                last = None;
                continue;
            }
            let t = hits[0].1;
            if last.is_some_and(|old| old.ids.iter().filter(|i| t.ids.contains(i)).count() < 2) {
                gaps.push(json!({"segment":segment,"at":win[0],"reason":"disconnected"}));
                runs.push(std::mem::take(&mut active));
            }
            last = Some(t);
            let [a, b, c] = t.v.map(|v| v.p);
            let det = determinant(a, b, c);
            for &u in win {
                let at = p.lerp(r, u);
                let mut w = V3::ZERO;
                for (i, (s, e)) in [(b, c), (c, a), (a, b)].into_iter().enumerate() {
                    // If this station came from this edge's cut, its opposite
                    // coordinate is exactly zero. Reprojecting the rounded
                    // parameter can introduce a sub-ulp nonzero ratio.
                    let l = determinant(s, e, p);
                    let h = determinant(s, e, r);
                    let cut = l != h
                        && (l.is_negative() != h.is_negative()
                            || l == I1024::default()
                            || h == I1024::default())
                        && ratio(l, l - h)? == u;
                    let x = if cut {
                        ZERO
                    } else {
                        ratio(determinant(s, e, at), det)?
                    };
                    // Rounded intersection parameters can lie a few ulps
                    // outside the exact closed triangle.
                    if x < -ONE / num(1_000_000_000_000u64) {
                        return Err(bad("ray outside intersected triangle"));
                    }
                    w[i] = x.max(ZERO) * if cam.perspective { t.v[i].order } else { ONE };
                }
                active.push(surface_path::Input::Face {
                    key,
                    face: t.face,
                    barycentric: w / w.element_sum(),
                });
            }
        }
    }
    if !active.is_empty() {
        runs.push(active)
    }
    Ok((runs, gaps))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crossing_order_is_invariant_under_translation_and_winding() {
        for shift in [ZERO, num(1i128 << 87)] {
            for scale in [ONE / num(1_000_000), ONE, num(1_000_000)] {
                let p = |x, y| V2::new(shift + num(x) * scale, -shift + num(y) * scale);
                let v = |x, y| Vertex {
                    p: p(x, y),
                    order: num(x + 2 * y),
                };
                for vs in [[v(0, 0), v(4, 0), v(0, 4)], [v(0, 0), v(0, 4), v(4, 0)]] {
                    let tri = Triangle {
                        key: Key {
                            node: 0,
                            primitive: 1,
                        },
                        face: 0,
                        ids: [0, 1, 2],
                        min: p(0, 0),
                        max: p(4, 4),
                        v: vs,
                    };
                    let (lo, hi, a, b) = cover(&tri, p(-1, 1), p(7, 1)).unwrap().unwrap();
                    assert_eq!((lo, hi), (ONE / num(8), MID));
                    assert_eq!((a, b), (ONE, num(9)));
                    assert!(cover(&tri, p(-1, 4), p(7, 4)).unwrap().is_none());
                    assert!(cover(&tri, p(2, 3), p(4, 4)).unwrap().is_none());
                    let span = cover(&tri, p(4, 0), p(0, 0)).unwrap().unwrap();
                    assert_eq!(span, (ZERO, ONE, num(4), ZERO));
                }
            }
        }
    }
}
