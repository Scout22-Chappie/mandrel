//! Straight damaged blends. The two *retained* planar patches, not the
//! triangulation of the debris between them, define the parameterization.
use super::*;

use protocol::Recovery as Hints;

struct Plane {
    faces: BTreeSet<usize>,
    origin: V3,
    normal: V3,
    exposed: Vec<V3>,
}

type Edge = (usize, usize);
fn edge(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}

// Use source slots for connectivity. If a required rail is split across
// attribute charts, it cannot safely serve as a single interpolation edge.
fn planes(
    g: &Geometry,
    selected: &BTreeSet<usize>,
    hints: &Hints,
    excluded: &BTreeSet<usize>,
    tol: Q,
) -> Result<Vec<Plane>> {
    // Store two incident faces inline. A nonmanifold edge is not a valid
    // way to extend a planar support into a neighboring fragment.
    let mut adjacency = BTreeMap::<Edge, [usize; 2]>::new();
    let mut pending = BTreeSet::new();
    for (i, &f) in g.faces.iter().enumerate() {
        if !selected.is_empty() && !f.iter().any(|v| selected.contains(v)) {
            continue;
        }
        if !excluded.contains(&i) {
            pending.insert(i);
        }
        for (a, b) in edges(f) {
            adjacency
                .entry(edge(a, b))
                .and_modify(|pair| {
                    if pair[1] == usize::MAX {
                        pair[1] = i;
                    } else {
                        *pair = [usize::MAX; 2];
                    }
                })
                .or_insert([i, usize::MAX]);
        }
    }
    let mut out = vec![];
    while !pending.is_empty() {
        let seed = if let Some(seeds) = hints.support_faces {
            if out.len() == 2 {
                break;
            }
            seeds[out.len()]
        } else {
            *pending.first().unwrap()
        };
        if !pending.remove(&seed) {
            return Err(Error::new(
                "fillet_support_missing",
                "support seeds must lie on distinct selected planar patches",
            )
            .details(json!({"face":seed})));
        }
        let Some(n) = normal(&g.points, g.faces[seed]).try_normalize() else {
            if hints.support_faces.is_some() {
                return Err(
                    Error::new("fillet_support_missing", "degenerate support seed")
                        .details(json!({"face":seed})),
                );
            }
            continue;
        };
        let origin = g.points[g.faces[seed][0]];
        let mut plane = Plane {
            faces: BTreeSet::new(),
            origin,
            normal: n,
            exposed: vec![],
        };
        let mut stack = vec![seed];
        while let Some(id) = stack.pop() {
            plane.faces.insert(id);
            for (a, b) in edges(g.faces[id]) {
                let neighbors = &adjacency[&edge(a, b)];
                if neighbors[0] == usize::MAX {
                    continue;
                }
                if neighbors[1] == usize::MAX {
                    plane.exposed.push(g.points[b] - g.points[a]);
                    continue;
                }
                let j = neighbors[usize::from(neighbors[0] == id)];
                if !pending.contains(&j) {
                    continue;
                }
                let f = g.faces[j];
                let cross = normal(&g.points, f);
                if cross.dot(n) > ZERO
                    && cross.cross(n).length() * num(100_000) <= cross.length()
                    && f.iter()
                        .all(|&v| (g.points[v] - origin).dot(n).abs() <= tol)
                {
                    pending.remove(&j);
                    stack.push(j);
                }
            }
        }
        // A single triangle or a completely internal chord facet is not
        // independent evidence of an original plane. Seeds can identify it.
        if hints.support_faces.is_some() || plane.faces.len() >= 2 && !plane.exposed.is_empty() {
            out.push(plane);
            // Unseeded discovery must not run a quadratic search over an
            // arbitrarily fragmented selection, or pick an arbitrary subset.
            if out.len() > 64 {
                return Err(Error::new(
                    "fillet_ambiguous",
                    "narrow the selection or supply recovery.support_faces",
                )
                .details(json!({"planar_candidates_at_least":out.len()})));
            }
        }
    }
    Ok(out)
}

// Extract the single advancing boundary chain. Projected backtracking,
// multiple disjoint rims and holes must not be sorted into invented edges.
fn rail(g: &Geometry, faces: &BTreeSet<usize>, axis: V3, forward: bool) -> Option<Vec<usize>> {
    let mut rim = BTreeSet::new();
    for &i in faces {
        for (a, b) in edges(g.faces[i]) {
            if !rim.remove(&(b, a)) && !rim.insert((a, b)) {
                return None;
            }
        }
    }
    let mut next = BTreeMap::new();
    let mut start: Option<(Q, usize)> = None;
    for (a, b) in rim {
        let (x, y) = if forward { (a, b) } else { (b, a) };
        let d = g.points[y] - g.points[x];
        if d.dot(axis) * num(1_000_000) <= d.length() {
            continue;
        }
        if next.insert(x, y).is_some() {
            return None;
        }
        let point = (g.points[x].dot(axis), x);
        if start.is_none_or(|old| point < old) {
            start = Some(point);
        }
    }
    let mut v = start?.1;
    let mut ids = vec![v];
    while let Some(w) = next.remove(&v) {
        ids.push(w);
        v = w;
    }
    next.is_empty().then_some(ids)
}

pub(super) fn rails(g: &Geometry, b: &Band) -> Option<[Vec<usize>; 2]> {
    let first = &b.sections[0];
    let f = g.faces[*b.supports[0].first()?];
    let forward = normal(&g.points, f).dot(first.normals[0]) > ZERO;
    Some([
        rail(g, &b.supports[0], first.axis, forward)?,
        rail(g, &b.supports[1], first.axis, !forward)?,
    ])
}

struct Frame {
    origin: V3,
    axis: V3,
    normals: [V3; 2],
    bisector: V3,
    setback: Q,
}
impl Frame {
    fn height(&self, p: V3) -> Q {
        (p - self.origin).dot(self.axis)
    }
    fn transverse(&self, p: V3) -> V3 {
        (p - self.origin).reject_from_normalized(self.axis)
    }
    fn tangent(&self, side: usize) -> V3 {
        if side == 0 {
            self.normals[0].cross(self.axis)
        } else {
            self.axis.cross(self.normals[1])
        }
    }
    // Offset centre O-uR. A surviving sample at X relative to the sharp
    // intersection gives |X+uR|²=R². Only the large root lies on the minor
    // arc. Its numerator is a sum, even for shallow blends.
    fn sample(&self, x: V3, tol: Q) -> Option<(Q, Q)> {
        let a = self.bisector.length_squared() - ONE;
        let h = -x.dot(self.bisector);
        let d = h * h - a * x.length_squared();
        if d <= ZERO || h <= ZERO || a <= ZERO {
            return None;
        }
        let radius = (h + d.sqrt()) / a;
        let v = x + self.bisector * radius;
        if !radius.is_finite()
            || radius <= tol
            || (v.length() - radius).abs() > tol
            || (0..2).any(|i| v.dot(self.tangent(i)) >= -tol)
        {
            return None;
        }
        Some((radius, v.dot(self.normals[0] - self.normals[1])))
    }
}

fn consensus(samples: &mut [(Q, Q)], tol: Q) -> Option<Q> {
    samples.sort_unstable();
    let median = samples.get(samples.len() / 2)?.0;
    let mut lo = Q::MAX;
    let mut hi = -Q::MAX;
    let mut count = 0;
    for &(r, t) in samples.iter() {
        if (r - median).abs() <= tol {
            lo = lo.min(t);
            hi = hi.max(t);
            count += 1;
        }
    }
    // Many axial copies of the same chord or ridge don't prove curvature.
    (count * 2 > samples.len() && hi - lo > tol * num(4)).then_some(median)
}

struct Search<'a> {
    g: &'a Geometry,
    tol: Q,
    hints: Hints,
    fragments: BTreeSet<usize>,
    radius: Option<Q>,
    requested: bool,
}
impl Search<'_> {
    fn candidate(&self, planes: [&Plane; 2]) -> Option<Band> {
        let [a, b] = planes;
        let g = self.g;
        let tol = self.tol;
        let axis = a.normal.cross(b.normal).try_normalize()?;
        let cos = a.normal.dot(b.normal);
        let sin = a.normal.cross(b.normal).length();
        if sin <= ONE / num(1000) || ONE + cos <= ZERO {
            return None;
        }
        let origin = a.origin
            + (b.normal - a.normal * cos) * ((b.origin - a.origin).dot(b.normal) / (sin * sin));
        if !origin.is_finite() {
            return None;
        }
        // Choose convex/concave from the side occupied by both supports,
        // independently of the direction in which they were triangulated.
        let side = |p: &Plane, n: V3| {
            p.faces
                .iter()
                .flat_map(|&i| g.faces[i])
                .map(|v| (origin - g.points[v]).dot(n))
                .max_by_key(|x| x.abs())
        };
        let sign = side(a, b.normal)?.signum();
        if sign == ZERO || side(b, a.normal)?.signum() != sign {
            return None;
        }
        let frame = Frame {
            origin,
            axis,
            normals: [a.normal * sign, b.normal * sign],
            bisector: (a.normal + b.normal) * (sign / (ONE + cos)),
            setback: sin / (ONE + cos),
        };
        let forward = sign > ZERO;
        if self.hints.support_faces.is_none()
            && planes.iter().enumerate().any(|(i, p)| {
                !p.exposed.iter().any(|d| {
                    (d.dot(axis) > ZERO) != (forward == (i == 0))
                        && d.cross(axis).length() * num(100_000) <= d.length()
                })
            })
        {
            return None;
        }
        let rails = [
            rail(g, &a.faces, axis, forward)?,
            rail(g, &b.faces, axis, !forward)?,
        ];
        let z = |id: usize| frame.height(g.points[id]);
        let [low, high] = [z(rails[0][0]), z(*rails[0].last()?)];
        if high - low <= tol
            || (low - z(rails[1][0])).abs() > tol
            || (high - z(*rails[1].last()?)).abs() > tol
        {
            return None;
        }
        let mut pairs = Vec::new();
        let mut j = 0;
        for &v in &rails[0] {
            while j < rails[1].len() && z(rails[1][j]) < z(v) - tol {
                j += 1
            }
            if j < rails[1].len() && (z(rails[1][j]) - z(v)).abs() <= tol {
                let w = rails[1][j];
                if g.points[v].distance(g.points[w]) <= tol {
                    return None;
                }
                pairs.push([v, w]);
                j += 1;
            }
        }
        if pairs.len() < 2 || pairs.last()? != &[*rails[0].last()?, *rails[1].last()?] {
            return None;
        }
        let trim = |v: usize, i: usize| frame.transverse(g.points[v]).dot(frame.tangent(i));
        let mut limits = [ZERO; 2];
        for i in 0..2 {
            for &id in &rails[i] {
                let t = trim(id, i);
                if t < -tol {
                    return None;
                }
                limits[i] = limits[i].max(t);
            }
            if let Some(r) = self.radius {
                limits[i] = limits[i].max(r * frame.setback);
            }
        }
        let rim: BTreeSet<_> = rails.iter().flatten().copied().collect();
        let mut faces = BTreeSet::new();
        let mut interior = BTreeSet::new();
        let mut attached = BTreeSet::new();
        let mut links = BTreeMap::<usize, Vec<usize>>::new();
        for (id, &f) in g.faces.iter().enumerate() {
            if a.faces.contains(&id) || b.faces.contains(&id) {
                continue;
            }
            let inside = f.iter().all(|&v| {
                let p = g.points[v];
                let h = frame.height(p);
                if h < low - tol || h > high + tol {
                    return false;
                }
                let x = frame.transverse(p);
                (0..2).all(|i| {
                    x.dot(frame.normals[i]) <= tol && x.dot(frame.tangent(i)) <= limits[i] + tol
                })
            });
            if !inside {
                if f.iter().any(|v| rim.contains(v)) {
                    return None;
                }
                continue;
            }
            faces.insert(id);
            for v in f {
                if rim.contains(&v) {
                    attached.insert(v);
                } else {
                    interior.insert(v);
                }
                links.entry(v).or_default().extend(f);
            }
        }
        if self.hints.fragment_faces.is_some() && faces != self.fragments {
            return None;
        }
        // Protect chart boundaries and any retained topology attached to a
        // scrap. Inferred deletion also requires connectivity to a trim.
        let mut slots = BTreeMap::new();
        for &v in rim.iter().chain(&interior) {
            if slots.insert(g.points[v], v).is_some() {
                return None;
            }
        }
        for (i, &f) in g.faces.iter().enumerate() {
            if !faces.contains(&i)
                && f.iter().any(|&v| {
                    interior.contains(&v) || slots.get(&g.points[v]).is_some_and(|&w| w != v)
                })
            {
                return None;
            }
        }
        let mut stack: Vec<_> = attached.into_iter().collect();
        while let Some(v) = stack.pop() {
            if let Some(neighbors) = links.remove(&v) {
                stack.extend(neighbors);
            }
        }
        let mut samples: Vec<_> = interior
            .iter()
            .filter_map(|&id| frame.sample(frame.transverse(g.points[id]), tol))
            .collect();
        let observed = consensus(&mut samples, tol);
        let mut healthy: Vec<_> = pairs
            .iter()
            .filter_map(|&[v, w]| {
                let [x, y] = [trim(v, 0) / frame.setback, trim(w, 1) / frame.setback];
                ((x - y).abs() <= tol && x > tol && y > tol).then_some((x + y) * MID)
            })
            .collect();
        healthy.sort_unstable();
        let boundary = healthy.get(healthy.len() / 2).copied();
        let pair_count = pairs.len();
        let agrees =
            |r: Q| healthy.iter().filter(|&&x| (x - r).abs() <= tol).count() * 2 > pair_count;
        let explicit = self.hints.support_faces.is_some();
        let mut ambiguity = vec![];
        if !links.is_empty() && self.hints.fragment_faces.is_none() {
            ambiguity.push("detached fragments require recovery.fragment_faces".into());
        }
        if !explicit {
            if faces.is_empty() {
                if !self.requested && !boundary.is_some_and(agrees) {
                    return None;
                }
            } else {
                // If only one angular position survived, independent healthy
                // station pairs must establish both the setback and radius.
                let corroborated = boundary.is_some_and(|r| {
                    healthy.len() >= 2
                        && agrees(r)
                        && samples.iter().any(|&(x, _)| (x - r).abs() <= tol)
                });
                if (observed.is_none() && !corroborated) || samples.len() * 2 < interior.len() {
                    return None;
                }
            }
        }
        if explicit
            && !faces.is_empty()
            && self.hints.fragment_faces.is_none()
            && samples.is_empty()
        {
            ambiguity.push(
                "no surviving arc samples; identify the excision with recovery.fragment_faces"
                    .into(),
            );
        }
        if self.radius.is_none() && observed.is_none() && !boundary.is_some_and(agrees) {
            ambiguity.push("no unique constant radius; supply radius_mm".into());
        }
        if self.radius.is_none()
            && observed.is_some_and(|r| boundary.is_some_and(|t| agrees(t) && (t - r).abs() > tol))
        {
            ambiguity.push("surviving arc and contact setbacks disagree; supply radius_mm".into());
        }
        if faces.is_empty() && !explicit && (!self.requested || self.radius.is_none()) {
            ambiguity.push("absent bridge; identify support_faces or specify radius_mm".into());
        }
        if self.radius.is_none()
            && healthy
                .iter()
                .filter(|&&r| observed.or(boundary).is_some_and(|x| (x - r).abs() > tol))
                .count()
                >= 2
        {
            ambiguity.push(
                "multiple healthy setbacks; a constant-radius design is not uniquely supported"
                    .into(),
            );
        }
        let radius = self.radius.or(observed).or(boundary)?;
        if !radius.is_finite() || radius <= ZERO {
            return None;
        }
        let sections = pairs
            .into_iter()
            .map(|[v, w]| Section {
                ids: vec![v, w],
                center: origin + axis * ((z(v) + z(w)) * MID) - frame.bisector * radius,
                axis,
                radius,
                normals: frame.normals,
            })
            .collect();
        Some(Band {
            sections,
            faces,
            supports: [a.faces.clone(), b.faces.clone()],
            kind: "recovered_plane_plane".into(),
            confidence: if !ambiguity.is_empty() {
                MID
            } else if observed.is_some() && agrees(radius) {
                num(9) / num(10)
            } else {
                num(3) / num(4)
            },
            ambiguity,
        })
    }
}

pub(super) fn recover(
    g: &Geometry,
    selected: &BTreeSet<usize>,
    tolerance: Q,
    command: &Value,
) -> Result<Vec<Band>> {
    let requested = command.get("recovery").is_some();
    let hints: Hints = match command.get("recovery") {
        Some(v) => serde_json::from_value(v.clone()).map_err(bad)?,
        None => Hints::default(),
    };
    if let Some([a, b]) = hints.support_faces
        && (a == b || a >= g.faces.len() || b >= g.faces.len())
    {
        return Err(bad(
            "recovery.support_faces requires two distinct existing faces",
        ));
    }
    let mut fragments = BTreeSet::new();
    if let Some(ids) = &hints.fragment_faces {
        for &id in ids {
            if id >= g.faces.len()
                || !fragments.insert(id)
                || hints.support_faces.is_some_and(|s| s.contains(&id))
            {
                return Err(bad(
                    "invalid, overlapping or repeated recovery.fragment_faces index",
                ));
            }
        }
    }
    let radius = command.get("radius_mm").map(scalar).transpose()?;
    if radius.is_some_and(|r| r <= ZERO) {
        return Err(Error::new(
            "fillet_invalid_radius",
            "positive recovery radius required",
        ));
    }
    let planes = planes(g, selected, &hints, &fragments, tolerance)?;
    let search = Search {
        g,
        tol: tolerance,
        hints,
        fragments,
        radius,
        requested,
    };
    let mut bands = vec![];
    for (i, a) in planes.iter().enumerate() {
        for b in &planes[i + 1..] {
            if let Some(band) = search.candidate([a, b]) {
                bands.push(band);
            }
        }
    }
    if bands.is_empty() && requested {
        return Err(Error::new("fillet_ambiguous","need two consistently oriented planar supports, matching extents, an isolated fragment cut and a determined radius").details(json!({"support_faces":search.hints.support_faces,"fragment_faces":search.hints.fragment_faces,"planar_patches":planes.len(),"suggestion":"identify both support seeds and provide radius_mm for missing or asymmetric trims"})));
    }
    Ok(bands)
}
