//! Recover contact rails, not vertex-number runs. A rail joins neighbouring
//! stations. Opposite edges of a triangulated cell carry the same station
//! assignment, independently of the diagonal, winding and attribute splits.
use super::*;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};

// Test coplanarity in the source integer lattice, never with a tolerance:
// even a very shallow arc must still go through the usual support test.
pub(super) fn coplanar(points: &[V3]) -> bool {
    use bnum::{cast::As, types::I1024};

    let Some(&a) = points.first() else {
        return true;
    };
    if (0..3).any(|i| points.iter().all(|p| p[i] == a[i])) {
        return true;
    }
    // Each difference needs at most 257 bits, the scalar triple product
    // at most 772. Do not round intermediate products to Q127.128.
    let delta =
        |p: V3| std::array::from_fn::<_, 3, _>(|i| p[i].0.as_::<I1024>() - a[i].0.as_::<I1024>());
    let b = delta(*points.iter().find(|&&p| p != a).unwrap());
    let mut remaining = points.iter();
    let Some(n) = remaining.find_map(|&p| {
        let c = delta(p);
        let n = [
            b[1] * c[2] - b[2] * c[1],
            b[2] * c[0] - b[0] * c[2],
            b[0] * c[1] - b[1] * c[0],
        ];
        (n != [I1024::default(); 3]).then_some(n)
    }) else {
        return true;
    };
    remaining.all(|&p| {
        let d = delta(p);
        n[0] * d[0] + n[1] * d[1] + n[2] * d[2] == I1024::default()
    })
}

// A translated grid repeats a small set of exact displacement vectors.
// Keep a bounded working set, not a wide vector per half edge. Q division
// and square root are much more expensive than an integer lookup.
#[derive(Default)]
struct Directions(RefCell<HashMap<[Q; 3], V3>>);

impl Directions {
    fn unit(&self, v: V3) -> V3 {
        let mut units = self.0.borrow_mut();
        let key = v.to_array();
        if let Some(&u) = units.get(&key) {
            return u;
        }
        let u = v.normalize();
        if units.len() == 4096 {
            units.clear();
        }
        units.insert(key, u);
        u
    }
}

type Rail = [usize; 2];

fn key([a, b]: Rail) -> Rail {
    [a.min(b), a.max(b)]
}

#[derive(Clone, Copy)]
struct Hop {
    next: Rail,
    cost: Q,
}

struct Candidate {
    len: usize,
    tips: Rail,
    bulge: [V3; 2],
}

#[derive(Default)]
struct Path {
    rails: Vec<Rail>,
    candidates: Vec<Candidate>,
}

impl Path {
    // Compare the complete fit inputs, not a few landmarks or a hash.
    // Offsets, projections and Q rounding are translation invariant.
    fn translation(&self, old: &Self, p: &[V3]) -> Option<V3> {
        if self.rails.len() != old.rails.len() || self.candidates.len() != old.candidates.len() {
            return None;
        }
        let delta = p[self.rails[0][0]] - p[old.rails[0][0]];
        let same = |a: Rail, b: Rail| p[a[0]] - p[b[0]] == delta && p[a[1]] - p[b[1]] == delta;
        (delta.is_finite()
            && self
                .candidates
                .iter()
                .zip(&old.candidates)
                .all(|(a, b)| a.len == b.len && same(a.tips, b.tips))
            && self.rails.iter().zip(&old.rails).all(|(&a, &b)| same(a, b)))
        .then_some(delta)
    }
}

#[derive(Default)]
struct Scratch {
    path: Path,
    seen: HashSet<Rail>,
    votes: Vec<Q>,
    // Only a handful of recent sweeps are needed for the two directions
    // and alternating triangulations. Indices refer to unsorted panels.
    recent: VecDeque<(Path, usize)>,
}

// A manifold edge has at most two distinct tips. Only exceptional edges
// need a heap allocation. Preserve source face order for support ties.
enum Tips {
    One([usize; 1]),
    Pair([usize; 2]),
    Fan(Vec<usize>),
}

impl Tips {
    fn insert(&mut self, v: usize) {
        if !self.contains(&v) {
            match self {
                Self::One([a]) => *self = Self::Pair([*a, v]),
                Self::Pair([a, b]) => *self = Self::Fan(vec![*a, *b, v]),
                Self::Fan(fan) => fan.push(v),
            }
        }
    }
}

impl std::ops::Deref for Tips {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        match self {
            Self::One(ids) => ids,
            Self::Pair(ids) => ids,
            Self::Fan(ids) => ids,
        }
    }
}

struct Incidence {
    offsets: Vec<usize>,
    faces: Vec<usize>,
}

impl std::ops::Index<usize> for Incidence {
    type Output = [usize];

    fn index(&self, v: usize) -> &[usize] {
        &self.faces[self.offsets[v]..self.offsets[v + 1]]
    }
}

struct Net<'a> {
    p: &'a [V3],
    // Only the analysis graph is quotiented. Faces and output vertex indices
    // remain in the source domain. In particular UV rows are never welded.
    rep: Vec<usize>,
    incident: Incidence,
    tips: HashMap<Rail, Tips>,
    hops: BTreeMap<Rail, Vec<Hop>>,
    directions: Directions,
}

impl<'a> Net<'a> {
    fn new(g: &'a Geometry, selected: &BTreeSet<usize>) -> Self {
        let p = &g.points;
        let mut positions = HashMap::new();
        let mut rep: Vec<_> = (0..p.len()).collect();
        let mut offsets = vec![0usize; p.len() + 1];
        for &id in g.faces.iter().flatten() {
            if offsets[rep[id]] == 0 {
                rep[id] = *positions.entry(p[id].to_array()).or_insert(id);
            }
            offsets[rep[id]] += 1;
        }
        drop(positions);
        // Count into end offsets, fill backwards, leaving start offsets.
        // No per-vertex allocations, including at split attribute rows.
        let mut end = 0;
        for offset in &mut offsets {
            end += *offset;
            *offset = end;
        }
        let mut faces = vec![0; 3 * g.faces.len()];
        for (f, face) in g.faces.iter().enumerate().rev() {
            for &id in face {
                let cursor = &mut offsets[rep[id]];
                *cursor -= 1;
                faces[*cursor] = f;
            }
        }
        let incident = Incidence { offsets, faces };

        // Every hop (even across a half-cell), support, competing panel
        // and linked station stays in the same welded component. Expand
        // to closure, not a fixed halo: a picked split row may be the only
        // selected point of a very long band.
        let mut active = Vec::new();
        if !selected.is_empty() && selected.len() < p.len() {
            active.resize(p.len(), false);
            let mut stack = Vec::new();
            for &id in selected {
                let v = rep[id];
                if !active[v] {
                    active[v] = true;
                    stack.push(v);
                }
            }
            while let Some(v) = stack.pop() {
                for &f in &incident[v] {
                    for w in g.faces[f].map(|i| rep[i]) {
                        if !active[w] {
                            active[w] = true;
                            stack.push(w);
                        }
                    }
                }
            }
        }
        let mut tips = HashMap::<Rail, Tips>::new();
        for face in &g.faces {
            let [a, b, c] = face.map(|v| rep[v]);
            if (!active.is_empty() && !active[a]) || a == b || b == c || a == c {
                continue;
            }
            for (i, j, k) in [(a, b, c), (b, c, a), (c, a, b)] {
                tips.entry(key([i, j]))
                    .and_modify(|t| t.insert(k))
                    .or_insert(Tips::One([k]));
            }
        }
        drop(active);
        let directions = Directions::default();
        let mut costs = BTreeMap::new();
        let mut hops = BTreeMap::new();
        let mut cell = |a: usize, b: usize, c: usize, d: usize, incomplete: bool| {
            // a--c is the diagonal. Bound the two opposite corner skews
            // (cosine <= 2/3), not the aspect ratio of the triangles.
            let shape = [p[b] - p[a], p[c] - p[b], p[d] - p[a]];
            if costs.len() == 2048 {
                costs.clear();
            }
            let Some(base) = *costs.entry(shape).or_insert_with(|| {
                let [ab, bc, ad] = shape.map(|v| directions.unit(v));
                let dc = directions.unit(p[c] - p[d]);
                if ![ab, bc, ad, dc].iter().all(|v| v.is_finite()) {
                    return None;
                }
                let skew = ab.dot(bc).abs().max(dc.dot(ad).abs());
                if skew * num(3) > TWO {
                    return None;
                }
                let alignment = ab.dot(dc).min(bc.dot(ad));
                (alignment >= MID).then(|| skew + ONE - alignment)
            }) else {
                return;
            };
            // A complete quadrilateral outranks any gap hypothesis.
            let cost = base + if incomplete { TWO } else { ZERO };
            for (mut rail, mut next) in [
                ([a, b], [d, c]),
                ([b, c], [a, d]),
                ([c, d], [b, a]),
                ([d, a], [c, b]),
            ] {
                if rail[0] > rail[1] {
                    rail.reverse();
                    next.reverse();
                }
                let list: &mut Vec<Hop> = hops.entry(rail).or_insert_with(|| Vec::with_capacity(2));
                list.push(Hop { next, cost });
            }
        };
        // Enumerate only open neighbours for half-cells, not every face
        // in a possibly high-valence cap fan.
        let mut open = HashMap::<usize, Vec<usize>>::new();
        for (&[a, c], pair) in &tips {
            if pair.len() == 1 {
                open.entry(a).or_default().push(c);
                open.entry(c).or_default().push(a);
            }
        }
        for (&[a, c], pair) in &tips {
            match **pair {
                [b, d] => cell(a, b, c, d, false),
                [b] => {
                    // A triangle cut from a strip leaves a half-cell and
                    // another open rail. Never bridge to a disconnected mesh.
                    for v in [a, c] {
                        for &d in &open[&v] {
                            if d != a
                                && d != b
                                && d != c
                                && [a, c]
                                    .iter()
                                    .all(|&w| tips.get(&key([w, d])).is_none_or(|t| t.len() == 1))
                            {
                                cell(a, b, c, d, true);
                            }
                        }
                    }
                }
                _ => {} // non-manifold edges cannot identify a diagonal
            }
        }
        for list in hops.values_mut() {
            list.sort_unstable_by_key(|h| (h.cost, h.next));
            list.dedup_by_key(|h| h.next);
        }
        Self {
            p,
            rep,
            incident,
            tips,
            hops,
            directions,
        }
    }

    fn axis(&self, [a, b]: Rail) -> V3 {
        self.directions.unit(self.p[b] - self.p[a])
    }

    fn step(&self, r: Rail, n: Rail) -> V3 {
        let delta = (self.p[n[0]] - self.p[r[0]]) + (self.p[n[1]] - self.p[r[1]]);
        self.directions
            .unit(delta.reject_from_normalized(self.axis(r)))
    }

    fn next(&self, prev: Rail, r: Rail, back: V3) -> Option<(Rail, V3)> {
        let list = self.hops.get(&key(r))?;
        for hop in list {
            let mut n = hop.next;
            if r[0] > r[1] {
                n.reverse();
            }
            if n != prev {
                let step = self.step(r, n);
                if step.dot(back) < ZERO {
                    return Some((n, step));
                }
            }
        }
        None
    }

    // A support triangle may be a cap fan with its third vertex arbitrarily
    // far along the rail. Remove that component before comparing tangents.
    fn support(&self, r: Rail, inner: Rail, step: V3) -> Option<usize> {
        let mut tips = self
            .tips
            .get(&key(r))?
            .iter()
            .copied()
            .filter(|v| !inner.contains(v))
            .filter(|&v| (self.p[v] - self.p[r[0]]).dot(step) < ZERO);
        let first = tips.next()?;
        let Some(second) = tips.next() else {
            return Some(first);
        };
        let axis = self.axis(r);
        [first, second].into_iter().chain(tips).max_by_key(|&v| {
            (self.p[v] - self.p[r[0]])
                .reject_from_normalized(axis)
                .length_squared()
        })
    }

    fn tangent(&self, r: Rail, tip: usize) -> V3 {
        self.directions
            .unit((self.p[tip] - self.p[r[0]]).reject_from_normalized(self.axis(r)))
    }

    fn trace(
        &self,
        first: Rail,
        second: Rail,
        tolerance: Q,
        scratch: &mut Scratch,
        panels: &[Panel],
    ) -> Option<Panel> {
        let back = self.step(second, first);
        let (third, forward) = self.next(first, second, back)?;
        // A straight run has no sampling turn. In particular, do not let
        // the last bit of a normalized self-dot seed a trace at every row.
        if back == -forward {
            return None;
        }
        let inside = ONE + back.dot(forward);
        let direction = self.step(first, second);
        let left = self.support(first, second, direction)?;
        let incoming = -self.tangent(first, left);
        let boundary = ONE - incoming.dot(direction);
        // A chord at a tangent makes half a sampling turn. A uniform
        // cylinder/sphere has no such curvature change. Allow nonuniform
        // sampling, also admitting a wide support next to a disturbed chord.
        let axis = self.axis(first);
        if boundary >= ONE
            || (boundary * num(5) >= inside * num(4)
                && (inside <= ZERO
                    || (self.p[left] - self.p[first[0]])
                        .reject_from_normalized(axis)
                        .length_squared()
                        <= num(4) * self.p[second[0]].distance_squared(self.p[first[0]])))
        {
            return None;
        }
        let Path { rails, candidates } = &mut scratch.path;
        rails.clear();
        rails.extend([first, second, third]);
        candidates.clear();
        scratch.seen.clear();
        scratch.seen.extend([first, second, third]);
        let mut bulge = [V3::ZERO; 2];
        loop {
            let n = rails.len();
            let (prev, r) = (rails[n - 2], rails[n - 1]);
            if key(r) == first || axis.dot(self.axis(r)) <= ZERO {
                break;
            }
            for side in 0..2 {
                bulge[side] += self.p[prev[side]] - self.p[first[side]];
            }
            let back = self.step(r, prev);
            let span = self.step(first, r);
            if let Some(right) = self.support(r, prev, back) {
                let outgoing = self.tangent(r, right);
                let a = incoming.dot(span);
                let b = outgoing.dot(span);
                // Equal tangent lengths apply to planes. A long transverse
                // support chord may instead be a secant of a curved surface:
                // admit it only to the independent interior consensus fit.
                let secant = n >= 5
                    && ((self.p[left] - self.p[first[0]])
                        .reject_from_normalized(axis)
                        .length_squared()
                        > num(4) * self.p[second[0]].distance_squared(self.p[first[0]])
                        || (self.p[right] - self.p[r[0]])
                            .reject_from_normalized(self.axis(r))
                            .length_squared()
                            > num(4) * self.p[prev[0]].distance_squared(self.p[r[0]]));
                if a > ZERO
                    && b > ZERO
                    && ((a - b).abs() * num(10) < ONE || secant)
                    && incoming.dot(outgoing) < ONE
                {
                    candidates.push(Candidate {
                        len: n,
                        tips: [left, right],
                        bulge,
                    });
                }
            }
            let Some((next, step)) = self.next(prev, r, back) else {
                break;
            };
            if step.dot(span) <= ZERO || !scratch.seen.insert(next) {
                break;
            }
            rails.push(next);
        }
        if candidates.is_empty() {
            return None;
        }
        for (old, index) in &scratch.recent {
            if let Some(delta) = scratch.path.translation(old, self.p) {
                let panel = &panels[*index];
                let rows = std::array::from_fn(|i| {
                    let s = &panel.rows[i];
                    Section {
                        ids: scratch.path.rails[..s.ids.len()]
                            .iter()
                            .map(|r| r[i])
                            .collect(),
                        center: s.center + delta,
                        axis: s.axis,
                        normals: s.normals,
                        radius: s.radius,
                    }
                });
                if rows.iter().all(|s| s.center.is_finite()) {
                    return Some(Panel {
                        rows,
                        quality: panel.quality,
                    });
                }
            }
        }
        // Fit the full span first. Its score bounds shorter prefixes; on
        // equal scores retain the earlier contact just as in a forward scan.
        let mut best: Option<Panel> = None;
        for candidate in scratch.path.candidates.iter().rev() {
            let floor = best.as_ref().map_or(ZERO, |p| p.quality);
            if let Some(panel) = self.fit(
                &scratch.path.rails[..candidate.len],
                candidate,
                tolerance,
                floor,
                &mut scratch.votes,
            ) && panel.quality >= floor
            {
                best = Some(panel);
            }
        }
        if best.is_some() {
            let spare = if scratch.recent.len() == 4 {
                scratch.recent.pop_front().unwrap().0
            } else {
                Path::default()
            };
            scratch
                .recent
                .push_back((std::mem::replace(&mut scratch.path, spare), panels.len()));
        }
        best
    }

    fn fit(
        &self,
        rails: &[Rail],
        candidate: &Candidate,
        tolerance: Q,
        floor: Q,
        votes: &mut Vec<Q>,
    ) -> Option<Panel> {
        let tips = candidate.tips;
        let end = rails.len() - 1;
        let contacts = [rails[0], rails[end]];
        let mut quality = ONE;
        let mut rows = [None, None];
        let spine = (self.axis(contacts[0]) + self.axis(contacts[1])).try_normalize()?;
        let translation = |[a, b]: Rail| self.p[b] - self.p[a];
        let drift = translation(contacts[0]).distance(translation(contacts[1]));
        let secant_cap = num(9) / num(10);
        for (side, row) in rows.iter_mut().enumerate() {
            let start = self.p[rails[0][side]];
            let chord = self.p[rails[end][side]] - start;
            let length = chord.length();
            if length <= ZERO {
                return None;
            }
            let along = chord / length;
            // Infer the station plane from the integrated signed sagitta,
            // not a single possibly dented midpoint. Axial skew in a straight
            // strip is projected out when both rails are parallel.
            let mut axis = candidate.bulge[side].cross(along).try_normalize()?;
            if axis.dot(spine).abs() < MID {
                return None;
            }
            // Equal rail translations identify a straight sweep even if
            // an interior sample has wandered along the cylinder axis.
            let straight = drift <= tolerance.min(length / num(10000));
            let projected = if straight {
                axis = spine * axis.dot(spine).signum();
                chord.reject_from_normalized(axis)
            } else {
                chord
            };
            let d = projected.try_normalize()?;
            let mut offsets = [V3::ZERO; 2];
            for k in 0..2 {
                let tip = self.p[tips[k]];
                let [a, b] = contacts[k].map(|v| self.p[v]);
                let near = if tip.distance_squared(a) < tip.distance_squared(b) {
                    a
                } else {
                    b
                };
                offsets[k] = (tip - near).reject_from_normalized(axis);
            }
            let [ta, tb] = [-offsets[0].try_normalize()?, offsets[1].try_normalize()?];
            let turn = ta.cross(tb).dot(axis);
            if turn <= ZERO || ta.dot(d) <= ZERO || tb.dot(d) <= ZERO {
                return None;
            }
            let mut sin = (tb - ta).length() * MID;
            let mut cos = (tb + ta).length() * MID;
            let half = projected.length() * MID;
            let mut radius = half / sin;
            if !radius.is_finite() || radius <= ZERO {
                return None;
            }
            let radial = d.cross(axis);
            let mut normals = [radial * cos - d * sin, radial * cos + d * sin];
            let mut tangent_error = ta
                .distance(axis.cross(normals[0]))
                .max(tb.distance(axis.cross(normals[1])));
            // A polygonal cylinder contact is a secant, not a tangent. With
            // fixed contacts every interior point votes for a centre on the
            // perpendicular bisector. Use the median only when the support
            // chords imply a distinct, lower transverse curvature. On an
            // ordinary tube both extrapolated support radii equal the arc's.
            // Neither a non-negative residual nor a secant consensus can
            // lift this prefix above the current best. This avoids voting
            // over every prefix of a densely sampled, well-supported arc.
            if floor > secant_cap && ONE - tangent_error / sin < floor {
                return None;
            }
            if end >= 4 {
                votes.clear();
                for rail in &rails[1..end] {
                    let v =
                        (self.p[rail[side]] - start).reject_from_normalized(axis) - projected * MID;
                    let rise = v.dot(radial);
                    if rise > ZERO {
                        let offset = (half * half - v.length_squared()) / (TWO * rise);
                        if offset > ZERO {
                            votes.push(offset);
                        }
                    }
                }
                if votes.len() * 2 > end - 1 {
                    let mid = votes.len() / 2;
                    let offset = *votes.select_nth_unstable(mid).1;
                    let r = half.hypot(offset);
                    let a = half / r;
                    let c = offset / r;
                    let fitted = [radial * c - d * a, radial * c + d * a];
                    let allowance = tolerance.min(r / num(1000));
                    let consistent = votes
                        .iter()
                        .filter(|&&h| (h - offset).abs() <= allowance)
                        .count()
                        * 2
                        > end - 1;
                    if consistent
                        && (r - radius).abs() > allowance
                        && offsets
                            .iter()
                            .zip(fitted)
                            .all(|(v, n)| num(3) * r * v.dot(n).abs() < v.length_squared())
                    {
                        sin = a;
                        cos = c;
                        radius = r;
                        normals = fitted;
                        let consensus = votes
                            .iter()
                            .filter_map(|&h| {
                                let e = (h - offset).abs();
                                (e <= allowance).then_some(e)
                            })
                            .max()
                            .unwrap();
                        tangent_error = consensus / r;
                        // A transverse secant and a contact tangent constrain
                        // an osculating circle but not a unique free surface.
                        quality = quality.min(secant_cap);
                    }
                }
            }
            let center = start - normals[0] * radius;
            // Angular leverage at the ends distinguishes a tangent from
            // simply truncating an ordinary circle at arbitrary samples.
            let mut mismatches = 0;
            for (i, k) in [(0, 1), (1, end - 1)] {
                let delta = (self.p[rails[k][side]] - self.p[rails[i * end][side]])
                    .reject_from_normalized(axis);
                let chord2 = delta.length_squared();
                let sag = -TWO * radius * delta.dot(normals[i]);
                if (sag - chord2).abs() * TWO > chord2 {
                    mismatches += 1;
                }
            }
            if mismatches == 2 || tangent_error * num(20) > sin {
                return None;
            }
            let depth = radius * (ONE - cos);
            let limit = (depth / num(8)).max(tolerance.min(depth / num(4)));
            let mut inliers = 0;
            let mut loss = ZERO;
            for rail in &rails[1..end] {
                let v = (self.p[rail[side]] - center).reject_from_normalized(axis);
                let e = (v.length() - radius).abs();
                if !e.is_finite() {
                    return None;
                }
                inliers += usize::from(e <= limit);
                loss += e.min(depth);
            }
            if depth <= ZERO || inliers * 2 < end - 1 {
                return None;
            }
            let residual = loss / (num(end - 1) * depth);
            quality = quality.min(ONE - residual - tangent_error / sin - num(mismatches) / num(8));
            if quality < floor || quality <= ZERO {
                return None;
            }
            *row = Some(Section {
                ids: rails.iter().map(|r| r[side]).collect(),
                center,
                axis,
                normals,
                radius,
            });
        }
        let rows = rows.map(Option::unwrap);
        if rows[0].axis.dot(rows[1].axis) < ZERO {
            return None;
        }
        Some(Panel { rows, quality })
    }
}

struct Panel {
    rows: [Section; 2],
    quality: Q,
}

fn ends(s: &Section) -> Rail {
    [s.ids[0], *s.ids.last().unwrap()]
}

fn reverse(s: &mut Section) {
    s.ids.reverse();
    s.normals.reverse();
    s.axis = -s.axis;
}

fn face_sign(g: &Geometry, band: &Band) -> [usize; 2] {
    let radial: BTreeMap<_, _> = band
        .sections
        .iter()
        .flat_map(|s| {
            s.ids
                .iter()
                .map(move |&id| (g.points[id], g.points[id] - s.center))
        })
        .collect();
    let mut count = [0; 2];
    for &f in &band.faces {
        let tri = g.faces[f];
        let n = normal(&g.points, tri);
        let dot = tri
            .iter()
            .filter_map(|&i| radial.get(&g.points[i]))
            .copied()
            .sum::<V3>()
            .dot(n);
        if dot != ZERO {
            count[usize::from(dot < ZERO)] += 1;
        }
    }
    count
}

pub(super) fn convexity(g: &Geometry, band: &Band) -> &'static str {
    if band.kind == "recovered_plane_plane" && band.faces.is_empty() {
        let n = normal(&g.points, g.faces[*band.supports[0].first().unwrap()]);
        return if n.dot(band.sections[0].normals[0]) > ZERO {
            "convex"
        } else {
            "concave"
        };
    }
    match face_sign(g, band) {
        [0, 0] => "mixed",
        [_, 0] => "convex",
        [0, _] => "concave",
        _ => "mixed",
    }
}

fn circle(a: V3, b: V3, c: V3) -> Option<(V3, V3)> {
    let u = b - a;
    let v = c - a;
    let axis = u.cross(v).try_normalize()?;
    let w = u.cross(v).dot(axis);
    let center =
        a + (v.cross(axis) * u.length_squared() + axis.cross(u) * v.length_squared()) / (TWO * w);
    center.is_finite().then_some((center, axis))
}

fn support_kind(g: &Geometry, b: &Band, side: usize) -> &'static str {
    let faces = &b.supports[side];
    let Some(f) = faces
        .iter()
        .max_by_key(|&&i| normal(&g.points, g.faces[i]).length_squared())
    else {
        return "missing";
    };
    let Some(n) = normal(&g.points, g.faces[*f]).try_normalize() else {
        return "missing";
    };
    let point = |s: &Section| g.points[ends(s)[side]];
    let a = point(&b.sections[0]);
    let points = || faces.iter().flat_map(|&i| g.faces[i].map(|v| g.points[v]));
    // Scale the classification resolution with the local patch. This is
    // a relative shape discriminator, never a geometric repair tolerance.
    let resolution = points()
        .map(|p| p.distance_squared(a))
        .max()
        .unwrap()
        .sqrt()
        / num(10000);
    if points().all(|p| (p - a).dot(n).abs() <= resolution) {
        // An extruded curved support may have only one transverse chord.
        // Distinguish its osculating cylinder from a plane using the robust
        // arc tangent, then verify all sampled support points on that cylinder.
        let s = &b.sections[0];
        let radial = s.normals[side];
        let v = points()
            .map(|p| (p - a).reject_from_normalized(s.axis))
            .max_by_key(|v| v.length_squared())
            .unwrap();
        if v.dot(radial).abs() > resolution {
            let r = v.length_squared() / (TWO * v.dot(radial));
            let center = a + radial * r;
            if points().all(|p| {
                ((p - center).reject_from_normalized(s.axis).length() - r.abs()).abs() <= resolution
            }) {
                return "cylinder";
            }
        }
        return "plane";
    }
    if b.sections.len() < 3 {
        return "freeform";
    }
    let far = b
        .sections
        .iter()
        .max_by_key(|s| point(s).distance_squared(a))
        .unwrap();
    let v = point(far) - a;
    let off = b
        .sections
        .iter()
        .max_by_key(|s| v.cross(point(s) - a).length_squared())
        .unwrap();
    if let Some((origin, axis)) = circle(a, point(far), point(off)) {
        let radius = a.distance(origin);
        let h = |p: V3| (p - origin).dot(axis);
        let r = |p: V3| (p - origin).reject_from_normalized(axis).length();
        let high = points().max_by_key(|&p| h(p).abs()).unwrap();
        if h(high).abs() > resolution {
            let slope = (r(high) - radius) / h(high);
            if points().all(|p| (r(p) - radius - slope * h(p)).abs() <= resolution) {
                if (r(high) - radius).abs() <= resolution {
                    return "cylinder";
                }
                // Two rings alone also interpolate a cone. Require its
                // generator to agree with the independently observed contact.
                let generator = axis + (a - origin).normalize() * slope;
                if generator.dot(b.sections[0].normals[side]).abs() * num(100) < generator.length()
                {
                    return "cone";
                }
            }
        }
    }
    let n0 = b.sections[0].normals[side];
    let dn = far.normals[side] - n0;
    if dn.length_squared() > ZERO {
        let center = a - n0 * (v.dot(dn) / dn.length_squared());
        let radius = center.distance(a);
        if radius > ZERO && points().all(|p| (p.distance(center) - radius).abs() <= resolution) {
            return "sphere";
        }
    }
    "freeform"
}

pub(super) fn support_kinds(g: &Geometry, b: &Band) -> [&'static str; 2] {
    [support_kind(g, b, 0), support_kind(g, b, 1)]
}

fn classify(g: &Geometry, b: &Band, closed: bool, tolerance: Q) -> &'static str {
    let s = &b.sections;
    let min = s.iter().map(|r| r.radius).min().unwrap();
    let max = s.iter().map(|r| r.radius).max().unwrap();
    if max - min > tolerance {
        return "variable_radius";
    }
    let kinds = support_kinds(g, b);
    if closed {
        if kinds.contains(&"plane") && kinds.contains(&"cylinder") {
            let j = usize::from(kinds[1] == "cylinder");
            let far = s
                .iter()
                .max_by_key(|r| r.center.distance_squared(s[0].center))
                .unwrap();
            return if (s[0].center - far.center).dot(s[0].normals[j]) > ZERO {
                "outer_rim"
            } else {
                "hole_rim"
            };
        }
        return "ring";
    }
    if s.len() >= 3
        && !kinds.contains(&"cylinder")
        && s.iter().any(|r| {
            (r.center - s[0].center)
                .reject_from_normalized(s[0].axis)
                .length()
                > tolerance
        })
    {
        return "curved_path";
    }
    match kinds {
        ["plane", "plane"] => "plane_plane",
        ["plane", "cylinder"] | ["cylinder", "plane"] => "plane_cylinder",
        ["cylinder", "cylinder"] => "cylinder_cylinder",
        _ => "freeform",
    }
}

impl Net<'_> {
    fn collect_faces(&self, g: &Geometry, b: &mut Band) {
        let mut station = BTreeMap::new();
        let mut contacts: [BTreeSet<usize>; 2] = Default::default();
        for (index, s) in b.sections.iter().enumerate() {
            for &id in &s.ids {
                station.insert(id, index);
            }
            for (set, v) in contacts.iter_mut().zip(ends(s)) {
                set.insert(v);
            }
        }
        let mut incident = BTreeSet::new();
        for &v in station.keys() {
            incident.extend(self.incident[v].iter().copied());
        }
        let mut fragments = BTreeSet::new();
        for &f in &incident {
            let tri = g.faces[f].map(|i| self.rep[i]);
            let rows = tri.map(|v| station.get(&v));
            let same = rows[0] == rows[1] && rows[1] == rows[2];
            if rows.iter().all(Option::is_some) && (!same || normal(self.p, tri) == V3::ZERO) {
                b.faces.insert(f);
                continue;
            }
            if let Some(side) = contacts
                .iter()
                .position(|set| tri.iter().filter(|i| set.contains(*i)).count() >= 2)
            {
                b.supports[side].insert(f);
            } else if !same && rows.iter().flatten().count() == 2 {
                // A Boolean split of an interior triangle introduces a new
                // point between stations. Never take a planar end cap.
                let mut it = rows.into_iter().flatten();
                let (i, j) = (*it.next().unwrap(), *it.next().unwrap());
                if i == j {
                    continue;
                }
                let extra = tri.into_iter().find(|v| !station.contains_key(v)).unwrap();
                let (a, c) = (&b.sections[i], &b.sections[j]);
                let offset = self.p[extra] - a.center;
                let span = c.center - a.center;
                let t = offset.dot(span) / span.length_squared();
                if t > ZERO && t < ONE {
                    let r = a.radius * (ONE - t) + c.radius * t;
                    let d = (offset - span * t).length();
                    if (d - r).abs() * num(4) <= r {
                        fragments.insert(extra);
                    }
                }
            }
        }
        if !fragments.is_empty() {
            for &v in &fragments {
                for &f in &self.incident[v] {
                    if g.faces[f]
                        .iter()
                        .map(|&i| self.rep[i])
                        .all(|id| station.contains_key(&id) || fragments.contains(&id))
                    {
                        b.faces.insert(f);
                    }
                }
            }
        }
        // Carry the mate of a support triangle through its diagonal; a
        // single fan triangle already covers its whole local cap sector.
        for (set, support) in contacts.iter().zip(&mut b.supports) {
            let mut diagonals = BTreeSet::new();
            for &f in support.iter() {
                for (i, j) in edges(g.faces[f].map(|v| self.rep[v])) {
                    if set.contains(&i) != set.contains(&j) {
                        diagonals.insert(key([i, j]));
                    }
                }
            }
            for &f in &incident {
                let tri = g.faces[f].map(|v| self.rep[v]);
                if tri.iter().filter(|v| station.contains_key(*v)).count() == 1
                    && edges(tri)
                        .into_iter()
                        .any(|(i, j)| diagonals.contains(&key([i, j])))
                {
                    support.insert(f);
                }
            }
        }
    }
}

pub(super) fn detect(g: &Geometry, selected: &BTreeSet<usize>, tolerance: Q) -> Result<Vec<Band>> {
    if let Some(v) = g.points.iter().position(|p| !p.is_finite()) {
        return Err(
            Error::new("fillet_precision_exceeded", "invalid world-space sample")
                .details(json!({"vertex":v,"stage":"detection"})),
        );
    }
    if coplanar(&g.points) {
        return Ok(Vec::new());
    }
    let mut net = Net::new(g, selected);
    let chosen: HashSet<_> = if selected.len() == g.points.len() {
        HashSet::new()
    } else {
        selected.iter().map(|&v| net.rep[v]).collect()
    };
    let mut panels = Vec::new();
    let mut scratch = Scratch::default();
    for (&first, hops) in &net.hops {
        if net.tips.get(&first).is_none_or(|t| t.len() < 2) {
            continue;
        }
        for h in hops {
            if let Some(panel) = net.trace(first, h.next, tolerance, &mut scratch, &panels) {
                panels.push(panel);
            }
        }
    }
    drop(scratch);
    net.hops.clear();
    net.tips = HashMap::new();
    net.directions = Directions::default();
    panels.sort_by(|a, b| {
        b.quality
            .cmp(&a.quality)
            .then_with(|| b.rows[0].ids.len().cmp(&a.rows[0].ids.len()))
    });
    let mut occupied = HashSet::new();
    let mut sections = BTreeMap::new();
    let mut links = BTreeMap::<Rail, Vec<(Rail, bool, Q)>>::new();
    for Panel {
        rows: [a, b],
        quality,
    } in panels
    {
        let (u, v) = (key(ends(&a)), key(ends(&b)));
        let rails = a.ids.iter().zip(&b.ids).map(|(&i, &j)| key([i, j]));
        if rails.clone().any(|r| occupied.contains(&r)) {
            continue;
        }
        occupied.extend(rails);
        let same = (u == ends(&a)) == (v == ends(&b));
        links.entry(u).or_default().push((v, same, quality));
        links.entry(v).or_default().push((u, same, quality));
        sections.entry(u).or_insert(a);
        sections.entry(v).or_insert(b);
    }
    drop(occupied);
    let starts = [true, false].into_iter().flat_map(|leaf| {
        links
            .iter()
            .filter_map(move |(&k, adjacent)| ((adjacent.len() == 1) == leaf).then_some(k))
    });
    let mut bands = Vec::new();
    for first in starts {
        if !sections.contains_key(&first) {
            continue;
        }
        let mut current = first;
        let mut forward = true;
        let mut b = Band {
            sections: Vec::new(),
            faces: BTreeSet::new(),
            supports: Default::default(),
            ambiguity: Vec::new(),
            confidence: ONE,
            kind: String::new(),
        };
        let mut closed = false;
        while let Some(mut s) = sections.remove(&current) {
            if (ends(&s) == current) != forward {
                reverse(&mut s);
            }
            b.sections.push(s);
            let adjacent = &links[&current];
            if adjacent.len() > 2 {
                b.ambiguity.push(format!("branching_contact:{current:?}"));
            }
            let Some(&(next, same, quality)) = adjacent
                .iter()
                .find(|entry| sections.contains_key(&entry.0))
            else {
                closed = b.sections.len() > 2 && adjacent.iter().any(|entry| entry.0 == first);
                break;
            };
            forward = forward == same;
            current = next;
            b.confidence = b.confidence.min(quality);
        }
        if b.sections.len() < 2
            || (!chosen.is_empty()
                && !b
                    .sections
                    .iter()
                    .flat_map(|s| &s.ids)
                    .any(|v| chosen.contains(v)))
        {
            continue;
        }
        net.collect_faces(g, &mut b);
        if b.faces.is_empty() {
            continue;
        }
        if b.supports.iter().any(BTreeSet::is_empty) {
            b.ambiguity.push("support_missing".into());
        }
        if convexity(g, &b) == "mixed" {
            b.ambiguity.push("inconsistent_winding".into());
        }
        if b.sections
            .windows(2)
            .any(|w| w[0].axis.dot(w[1].axis) <= ZERO)
        {
            b.ambiguity.push("discontinuous_section_frame".into());
        }
        if b.confidence < MID {
            b.ambiguity.push("weak_radial_consensus".into());
        }
        b.kind = classify(g, &b, closed, tolerance).into();
        if !b.ambiguity.is_empty() {
            b.confidence *= MID;
        }
        bands.push(b);
    }
    // With long, narrow quads the triangulation diagonal can itself form
    // a second set of rails. Discard a strictly contained tracing only when
    // it describes the same circles and has lower support evidence.
    bands.sort_by_key(|b| std::cmp::Reverse((b.confidence, b.faces.len())));
    let mut covering = BTreeMap::<usize, usize>::new();
    let mut distinct: Vec<Band> = Vec::new();
    for band in bands {
        if let Some(&index) = covering.get(band.faces.first().unwrap()) {
            let outer = &distinct[index];
            if band.faces.is_subset(&outer.faces)
                && band.sections.len() == outer.sections.len()
                && [false, true].into_iter().any(|reverse| {
                    band.sections.iter().enumerate().all(|(i, s)| {
                        let reference = &outer.sections[if reverse {
                            outer.sections.len() - 1 - i
                        } else {
                            i
                        }];
                        let resolution = tolerance.min(s.radius * Q::ULP.sqrt());
                        (s.radius - reference.radius).abs() <= resolution
                            && (s.center - reference.center).abs().max_element() <= resolution
                    })
                })
            {
                continue;
            }
        }
        for &f in &band.faces {
            covering.entry(f).or_insert(distinct.len());
        }
        distinct.push(band);
    }
    let mut bands = distinct;
    bands.sort_by_key(|b| b.faces.first().copied());
    Ok(bands)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(radius: Q, angle: Q, count: usize, segments: usize) -> Geometry {
        let mut points = Vec::new();
        let mut faces = Vec::new();
        let stride = segments + 3;
        let mut section = vec![V3::X * radius - V3::Y * radius * TWO];
        for k in 0..=segments {
            section.push(V3::X.rotate(V3::Z, angle * num(k) / num(segments)) * radius);
        }
        section.push((V3::X + V3::Y * TWO).rotate(V3::Z, angle) * radius);
        for i in 0..count {
            let z = V3::Z * num(8 * i);
            points.extend(section.iter().map(|&p| z + p));
            if i > 0 {
                for k in 0..stride - 1 {
                    let a = (i - 1) * stride + k;
                    let b = a + stride;
                    if k % 2 == 0 {
                        faces.extend([[a, a + 1, b], [b, a + 1, b + 1]]);
                    } else {
                        faces.extend([[a, a + 1, b + 1], [a, b + 1, b]]);
                    }
                }
            }
        }
        Geometry {
            points,
            faces,
            indexed: true,
            removed: BTreeSet::new(),
        }
    }

    #[test]
    fn fillet_detection_single_split_pick_matches_full_long_band() {
        let stations = 64;
        let mut g = strip(num(5), RIGHT, stations, 8);
        let other = strip(TWO, RIGHT, 3, 8);
        let offset = g.points.len();
        g.points
            .extend(other.points.into_iter().map(|p| p + V3::X * num(100)));
        g.faces
            .extend(other.faces.into_iter().map(|t| t.map(|i| i + offset)));

        // A local dent breaks translation symmetry between otherwise
        // identical panels. Pick just one duplicate row far from either end.
        let id = 11 * (stations / 2) + 5;
        g.points[id].x += ONE / num(100);
        let split = g.points.len();
        g.points.push(g.points[id]);
        *g.faces
            .iter_mut()
            .flatten()
            .rev()
            .find(|v| **v == id)
            .unwrap() = split;

        let tolerance = ONE / num(1000);
        let all = detect(&g, &BTreeSet::new(), tolerance).unwrap();
        assert_eq!(all.len(), 2);
        let selected = detect(&g, &BTreeSet::from([split]), tolerance).unwrap();
        assert_eq!(selected.len(), 1);
        let (b, full) = (&selected[0], &all[0]);
        assert_eq!(b.sections.len(), stations);
        assert_eq!(b.faces.len(), (stations - 1) * 16);
        assert_eq!(b.faces, full.faces);
        assert_eq!(b.supports, full.supports);
        assert_eq!(b.confidence, full.confidence);
        assert_eq!(b.kind, full.kind);
        assert_eq!(b.ambiguity, full.ambiguity);
        for (i, (s, reference)) in b.sections.iter().zip(&full.sections).enumerate() {
            assert_eq!(s.ids, reference.ids);
            assert_eq!(s.center, reference.center);
            assert_eq!(s.center.z, num(8 * i));
            assert_eq!(s.normals, reference.normals);
            assert_eq!(s.axis, reference.axis);
            assert_eq!(s.radius, reference.radius);
        }
        assert!(
            detect(&g, &BTreeSet::from([0]), tolerance)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn fillet_detection_dense_arc_keeps_both_contacts() {
        let segments = 128;
        let g = strip(num(20), RIGHT, 3, segments);
        let bands = detect(&g, &BTreeSet::from([segments / 2]), ONE / num(1000)).unwrap();
        let b = bands
            .iter()
            .find(|b| b.faces.len() == 4 * segments)
            .unwrap();
        assert_eq!(b.sections.len(), 3);
        for (i, s) in b.sections.iter().enumerate() {
            let first = i * (segments + 3) + 1;
            assert_eq!(ends(s), [first, first + segments]);
            assert_eq!(s.ids.len(), segments + 1);
            assert!((s.radius - num(20)).abs() < ONE / num(1000000));
        }
    }

    #[test]
    fn fillet_detection_flat_grid_and_exact_plane_boundary() {
        let mut g = strip(ONE, RIGHT, 257, 254);
        for (i, p) in g.points.iter_mut().enumerate() {
            *p = V3::new(num(i % 257), num(i / 257), ZERO);
        }
        assert!(
            detect(&g, &BTreeSet::new(), ONE / num(100))
                .unwrap()
                .is_empty()
        );

        let mut tilted = [V3::ZERO, V3::X + V3::Z, V3::Y - V3::Z, V3::X + V3::Y];
        assert!(coplanar(&tilted));
        tilted[3].z += Q::ULP;
        assert!(!coplanar(&tilted));
    }

    #[test]
    fn fillet_detection_extreme_scales_and_turns() {
        for radius in [ONE / num(10), ONE, num(5), num(20)] {
            for degrees in [30, 45, 60, 90, 120, 150] {
                let mut g = strip(radius, num(degrees).to_radians(), 2, 8);
                if degrees > 90 {
                    for tri in &mut g.faces {
                        tri.swap(0, 1);
                    }
                }
                let bands = detect(&g, &BTreeSet::new(), radius / num(10000)).unwrap();
                assert_eq!(bands.len(), 1, "R={radius}, angle={degrees}");
                let b = &bands[0];
                assert_eq!(b.kind, "plane_plane");
                assert_eq!(
                    convexity(&g, b),
                    if degrees > 90 { "concave" } else { "convex" }
                );
                assert!(b.ambiguity.is_empty());
                assert_eq!(b.faces, (2..18).collect());
                assert_eq!(b.sections.len(), 2);
                for s in &b.sections {
                    assert!((s.radius - radius).abs() < radius / num(1000000));
                    assert!(s.center.truncate().length() < radius / num(1000000));
                }
            }
        }
    }

    #[test]
    fn fillet_detection_dent_hole_and_split_rows() {
        let mut g = strip(num(5), RIGHT, 3, 8);
        g.points[5] *= ONE - ONE / num(100);
        g.faces.remove(9);
        g.faces.push(g.faces[14]);
        let mut split = Vec::new();
        for face in &mut g.faces {
            for id in face {
                split.push(g.points[*id]);
                *id = split.len() - 1;
            }
        }
        g.points = split;
        let bands = detect(&g, &BTreeSet::from([g.faces[8][1]]), ONE / num(100)).unwrap();
        assert_eq!(bands.len(), 1);
        let b = &bands[0];
        assert_eq!(b.faces.len(), 32);
        assert_eq!(b.sections.len(), 3);
        assert!(
            b.sections
                .iter()
                .all(|s| (s.radius - num(5)).abs() < ONE / num(1000000))
        );
        assert!(b.confidence < ONE);
    }

    #[test]
    fn fillet_detection_variable_and_curved_stations() {
        let mut g = strip(TWO, RIGHT, 5, 8);
        let mut curved = strip(TWO, RIGHT, 5, 8);
        for (i, p) in g.points.iter_mut().enumerate() {
            let k = num(i / 11);
            let scale = ONE + k / num(20);
            p.x *= scale;
            p.y *= scale;
            let p = &mut curved.points[i];
            let axis = V3::X.rotate(V3::Y, -k / num(5));
            *p = axis * (num(40) + p.x) + V3::Y * p.y;
        }
        for (g, kind) in [(&g, "variable_radius"), (&curved, "plane_cylinder")] {
            let bands = detect(g, &BTreeSet::from([5]), ONE / num(1000)).unwrap();
            assert_eq!(bands.len(), 1);
            let b = &bands[0];
            assert_eq!(b.kind, kind);
            assert_eq!(b.sections.len(), 5);
            for (i, s) in b.sections.iter().enumerate() {
                let expected = if kind == "variable_radius" {
                    TWO + num(i) / num(10)
                } else {
                    TWO
                };
                assert!((s.radius - expected).abs() < ONE / num(1000000));
            }
        }
    }

    #[test]
    fn fillet_detection_rejects_unbounded_arc_and_flags_mixed_winding() {
        let mut g = strip(ONE, RIGHT, 2, 8);
        g.faces[9].swap(0, 1);
        let bands = detect(&g, &BTreeSet::new(), ONE / num(1000)).unwrap();
        assert_eq!(bands.len(), 1);
        assert_eq!(convexity(&g, &bands[0]), "mixed");
        assert!(
            bands[0]
                .ambiguity
                .iter()
                .any(|e| e == "inconsistent_winding")
        );
        g.faces.truncate(18);
        g.faces.drain(0..2);
        assert!(
            detect(&g, &BTreeSet::new(), ONE / num(1000))
                .unwrap()
                .is_empty()
        );
    }

    fn cylinder(bevel: bool) -> Geometry {
        let stock = crate::bevel::cylinder(
            num(12),
            num(8),
            16,
            Some(num(4)),
            bevel.then_some(crate::bevel::Bevel {
                radius: ONE,
                segments: 6,
            }),
            None,
        )
        .unwrap();
        Geometry {
            points: stock.positions,
            faces: stock
                .triangles
                .iter()
                .map(|f| f.indices.map(|i| i as usize))
                .collect(),
            indexed: true,
            removed: BTreeSet::new(),
        }
    }

    #[test]
    fn fillet_detection_native_bore_and_outer_rims_not_cylinder_body() {
        let all = BTreeSet::new();
        let tolerance = ONE / num(1000);
        assert!(
            detect(&cylinder(false), &all, tolerance)
                .unwrap()
                .is_empty()
        );
        let g = cylinder(true);
        let bands = detect(&g, &all, tolerance).unwrap();
        for kind in ["hole_rim", "outer_rim"] {
            let rims: Vec<_> = bands.iter().filter(|b| b.kind == kind).collect();
            assert_eq!(rims.len(), 2, "{kind}");
            for b in rims {
                assert_eq!(b.sections.len(), 16);
                assert_eq!(b.faces.len(), 16 * 6 * 2);
                for s in &b.sections {
                    assert!((s.radius - ONE).abs() < tolerance);
                    let radial = V2::new(s.center.x, s.center.z).length();
                    assert!(
                        (radial - if kind == "outer_rim" { num(11) } else { num(9) }).abs()
                            < tolerance
                    );
                }
            }
        }
    }
}
