//! A corner is one oriented disk, not a succession of edge edits. All boundary
//! rows stay in source index space; a single patch write transfers attributes.
use super::*;
mod adaptive;
mod rim;
mod sphere;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    method: Option<String>,
    continuity: Option<String>,
    pub(super) boundary: Vec<usize>,
    pub(super) boundary_width: Option<usize>,
    #[serde(skip)]
    pub(super) preserve_spokes: bool,
    #[serde(skip)]
    pub(super) partitioned: bool,
    corner_faces: Vec<usize>,
    radius_mm: Option<Q>,
    radius_tolerance_mm: Option<Q>,
    tangent_tolerance_deg: Option<Q>,
    chord_tolerance_mm: Option<Q>,
    normal_tolerance_deg: Option<Q>,
    max_edge_mm: Option<Q>,
    max_aspect_ratio: Option<Q>,
    min_segments: Option<usize>,
    max_segments: Option<usize>,
    segments: Option<usize>,
}

fn unsolved(reason: impl Into<String>) -> Error {
    Error::new("fillet_corner_unsolved", reason)
}

fn unit(v: V3, id: usize) -> Result<V3> {
    v.try_normalize().ok_or_else(|| {
        unsolved(format!(
            "singular corner frame at vertex {id}; check rim winding and spacing"
        ))
    })
}

fn pair(a: usize, b: usize) -> [usize; 2] {
    [a.min(b), a.max(b)]
}

fn perimeter(ids: &[usize]) -> impl Iterator<Item = (usize, usize)> + '_ {
    ids.iter().copied().zip(ids.iter().copied().cycle().skip(1))
}

fn ends(b: &Band) -> impl Iterator<Item = &Section> {
    b.sections
        .first()
        .into_iter()
        .chain(b.sections.last().filter(|_| b.sections.len() > 1))
}

fn on_loop(s: &Section, loop_edges: &BTreeSet<[usize; 2]>) -> bool {
    s.ids.len() >= 3
        && s.ids
            .windows(2)
            .all(|w| loop_edges.contains(&pair(w[0], w[1])))
}

// Only accept a unique cycle carrying one complete terminal arc per band.
// A topological hole can also contain intervening support or chamfer edges.
fn cycles(edges: BTreeSet<[usize; 2]>, bands: &[Band]) -> Result<Option<Vec<usize>>> {
    let mut links = BTreeMap::<usize, Vec<usize>>::new();
    for [a, b] in edges {
        links.entry(a).or_default().push(b);
        links.entry(b).or_default().push(a);
    }
    let mut found = None;
    for section in ends(&bands[0]) {
        let Some(&start) = section.ids.first() else {
            continue;
        };
        if found
            .as_ref()
            .is_some_and(|ids: &Vec<usize>| ids.contains(&start))
        {
            continue;
        }
        let mut ids = vec![start];
        let mut prev = start;
        let mut at = start;
        while let Some(&[a, b]) = links.get(&at).map(Vec::as_slice) {
            let next = if a == prev { b } else { a };
            prev = at;
            at = next;
            if at == start || ids.len() > 4096 {
                break;
            }
            ids.push(at);
        }
        if at != start || ids.len() < 3 {
            continue;
        }
        let rim = perimeter(&ids).map(|(a, b)| pair(a, b)).collect();
        if bands
            .iter()
            .all(|b| ends(b).filter(|s| on_loop(s, &rim)).count() == 1)
        {
            if found.is_some() {
                return Err(Error::new(
                    "fillet_ambiguous",
                    "two common terminals; specify boundary",
                ));
            }
            found = Some(ids);
        }
    }
    Ok(found)
}

pub(super) struct Disk<'a> {
    pub(super) ids: Vec<usize>,
    pub(super) remove: BTreeSet<usize>,
    terminals: Vec<&'a Section>,
    pub(super) axis: V3,
    origin: V3,
    normals: Vec<V3>,
    // Normal curvature of a cylindrical section along its circumferential direction.
    jets: Vec<Option<(V3, Q)>>,
    tangent_error: Q,
}

pub(super) fn disk<'a>(
    g: &Geometry,
    bands: &'a [Band],
    opt: &Options,
    grid: bool,
) -> Result<Disk<'a>> {
    if bands.len() < if grid { 1 } else { 2 } || bands.iter().any(|b| b.sections.len() < 2) {
        return Err(Error::new(
            "fillet_insufficient_samples",
            "need incident bands with at least two stations",
        ));
    }
    let mut remove: BTreeSet<_> = opt.corner_faces.iter().copied().collect();
    if remove.len() != opt.corner_faces.len() || remove.last().is_some_and(|&f| f >= g.faces.len())
    {
        return Err(unsolved("corner_faces must be distinct existing face ids"));
    }
    let mut ids = opt.boundary.clone();
    let mut infer_cap = false;
    if ids.is_empty() && !grid {
        let arcs = bands
            .iter()
            .flat_map(ends)
            .flat_map(|s| s.ids.windows(2).map(|w| pair(w[0], w[1])))
            .collect();
        if let Some(loop_ids) = cycles(arcs, bands)? {
            ids = loop_ids;
            infer_cap = remove.is_empty();
        } else {
            let mut count = BTreeMap::<_, usize>::new();
            for (i, &f) in g.faces.iter().enumerate() {
                if !remove.contains(&i) {
                    for (a, b) in edges(f) {
                        *count.entry(pair(a, b)).or_default() += 1;
                    }
                }
            }
            ids = cycles(
                count
                    .into_iter()
                    .filter_map(|(e, n)| (n == 1).then_some(e))
                    .collect(),
                bands,
            )?
            .ok_or_else(|| {
                unsolved("no common terminal loop; specify boundary and corner_faces")
            })?;
        }
    }
    let members: BTreeSet<_> = ids.iter().copied().collect();
    if !(3..=4096).contains(&ids.len())
        || members.len() != ids.len()
        || members
            .iter()
            .any(|&i| i >= g.points.len() || g.removed.contains(&i))
    {
        return Err(unsolved(
            "boundary needs 3..4096 distinct live vertices in cyclic order",
        ));
    }
    let rim: BTreeSet<_> = perimeter(&ids).map(|(a, b)| pair(a, b)).collect();
    let mut terminals = vec![];
    for b in bands {
        let mut matches = ends(b).filter(|s| on_loop(s, &rim));
        if !grid {
            let s = matches
                .next()
                .ok_or_else(|| unsolved("boundary omits an incident terminal arc"))?;
            if matches.next().is_some() {
                return Err(unsolved("boundary contains both ends of one band"));
            }
            terminals.push(s);
        } else if !b
            .sections
            .iter()
            .any(|s| s.ids.windows(2).any(|w| rim.contains(&pair(w[0], w[1]))))
        {
            return Err(unsolved(
                "patch boundary has no section edge from the selected fillet",
            ));
        }
    }
    let retained = |i: usize| {
        bands
            .iter()
            .any(|b| b.faces.contains(&i) || b.supports.iter().any(|set| set.contains(&i)))
    };
    if infer_cap
        && g.faces.iter().enumerate().any(|(i, &face)| {
            face.iter().any(|v| members.contains(v))
                && !retained(i)
                && edges(face).iter().any(|&(a, b)| rim.contains(&pair(a, b)))
        })
    {
        // Grow only the disk behind the terminal cuts. Never cross a band or
        // support face, even if a crack connects the corner to the exterior.
        let mut adj = BTreeMap::<_, Vec<usize>>::new();
        let mut pending = vec![];
        for (i, &face) in g.faces.iter().enumerate() {
            if retained(i) {
                continue;
            }
            for (a, b) in edges(face) {
                let edge = pair(a, b);
                if rim.contains(&edge) {
                    pending.push(i);
                } else {
                    adj.entry(edge).or_default().push(i);
                }
            }
        }
        while let Some(i) = pending.pop() {
            if remove.insert(i) {
                for (a, b) in edges(g.faces[i]) {
                    if let Some(neighbors) = adj.remove(&pair(a, b)) {
                        pending.extend(neighbors);
                    }
                }
            }
        }
    }
    // Require replacement, not excision: each discarded component must touch
    // the cut and may have no other exposed edge or contact with retained faces.
    let mut cut = BTreeMap::<_, Vec<usize>>::new();
    for &i in &remove {
        if retained(i) {
            return Err(unsolved(format!(
                "corner face {i} belongs to a protected band or support"
            )));
        }
        for (a, b) in edges(g.faces[i]) {
            cut.entry(pair(a, b)).or_default().push(i);
        }
    }
    let mut seen = BTreeSet::new();
    let mut stack: Vec<_> = rim
        .iter()
        .find_map(|e| cut.get(e))
        .into_iter()
        .flatten()
        .copied()
        .collect();
    while let Some(i) = stack.pop() {
        if seen.insert(i) {
            for (a, b) in edges(g.faces[i]) {
                stack.extend(&cut[&pair(a, b)]);
            }
        }
    }
    let vertices = cut.keys().flatten().copied().collect::<BTreeSet<_>>();
    if seen != remove
        || (!remove.is_empty() && vertices.len() + remove.len() != cut.len() + 1)
        || cut
            .iter()
            .any(|(e, f)| f.len() != if rim.contains(e) { 1 } else { 2 })
    {
        return Err(unsolved(
            "corner_faces extends outside the disk or contains a disconnected component",
        ));
    }
    let mut outside = BTreeMap::new();
    let mut sums = BTreeMap::<usize, V3>::new();
    for (i, &face) in g.faces.iter().enumerate() {
        if remove.contains(&i)
            || !face
                .iter()
                .any(|v| members.contains(v) || vertices.contains(v))
        {
            continue;
        }
        if face
            .iter()
            .any(|v| vertices.contains(v) && !members.contains(v))
        {
            return Err(unsolved(format!(
                "corner interior vertex also belongs to retained face {i}"
            )));
        }
        for (a, b) in edges(face) {
            let e = pair(a, b);
            if rim.contains(&e) {
                if outside.insert(e, a).is_some() {
                    return Err(unsolved(format!(
                        "occupied or nonmanifold rim edge {a}-{b}"
                    )));
                }
                let n = normal(&g.points, face);
                *sums.entry(a).or_default() += n;
                *sums.entry(b).or_default() += n;
            } else if cut.contains_key(&e) {
                return Err(unsolved(format!(
                    "replacement would detach surviving face {i} at {a}-{b}"
                )));
            }
        }
    }
    if outside.get(&pair(ids[0], ids[1])) == Some(&ids[0]) {
        if grid {
            return Err(unsolved("rectangular boundary must be in new face winding"));
        }
        ids[1..].reverse();
    }
    for (a, b) in perimeter(&ids) {
        if outside.get(&pair(a, b)) != Some(&b) {
            return Err(unsolved(format!(
                "missing or inconsistent retained halfedge {b}->{a}"
            )));
        }
    }
    let origin = ids.iter().map(|&i| g.points[i]).sum::<V3>() / num(ids.len());
    let axis = unit(
        perimeter(&ids)
            .map(|(a, b)| (g.points[a] - origin).cross(g.points[b] - origin))
            .sum(),
        ids[0],
    )?;
    let mut refs = BTreeMap::<usize, Vec<&Section>>::new();
    for s in bands.iter().flat_map(|b| &b.sections) {
        for &i in &s.ids {
            if members.contains(&i) {
                refs.entry(i).or_default().push(s);
            }
        }
    }
    let mut normals = Vec::with_capacity(ids.len());
    let mut jets = Vec::with_capacity(ids.len());
    let mut tangent_error = ZERO;
    let tol = opt.radius_tolerance_mm.unwrap_or(ONE / num(100));
    for &i in &ids {
        let mesh = unit(sums[&i], i)?;
        let mut analytical: Option<V3> = None;
        let mut jet = None;
        for &s in refs.get(&i).into_iter().flatten() {
            let offset = g.points[i] - s.center;
            let r = offset.reject_from_normalized(s.axis);
            let err = (r.length() - s.radius).hypot(offset.dot(s.axis));
            if s.radius <= ZERO
                || !err.is_finite()
                || err > tol
                || opt.radius_mm.is_some_and(|x| (x - s.radius).abs() > tol)
            {
                return Err(Error::new("fillet_radius_conflict", format!("rim vertex {i} is not on the requested terminal circle; refit the band first"))
                    .details(json!({"vertex":i,"section_radius_mm":s.radius,"radius_tolerance_mm":tol,"measured_mm":r.length()})));
            }
            let sign = mesh.dot(r).signum();
            let n = unit(r, i)? * sign;
            let d = unit(s.axis.cross(n), i)?;
            if let Some(prev) = analytical {
                tangent_error = tangent_error.max(prev.angle_between(n).to_degrees());
            } else {
                analytical = Some(n);
            }
            if let Some((other, k)) = jet
                && opt.continuity.as_deref() == Some("g2")
                && (d.cross(other).length()
                    > opt.tangent_tolerance_deg.unwrap_or(MID).to_radians().sin()
                    || (ONE / k + sign * s.radius).abs() > tol)
            {
                return Err(Error::new(
                    "fillet_curvature_conflict",
                    format!("incompatible curvature tensors at shared vertex {i}"),
                ));
            }
            jet = Some((d, -sign / s.radius));
        }
        normals.push(analytical.unwrap_or(mesh));
        jets.push(jet);
    }
    Ok(Disk {
        ids,
        remove,
        terminals,
        axis,
        origin,
        normals,
        jets,
        tangent_error,
    })
}

#[derive(Clone, Default)]
pub(super) struct MeshPatch {
    pub(super) added: Vec<(V3, [usize; 3], [Q; 3])>,
    pub(super) faces: Vec<[usize; 3]>,
}

impl MeshPatch {
    fn point(&self, g: &Geometry, id: usize) -> V3 {
        if id < g.points.len() {
            g.points[id]
        } else {
            self.added[id - g.points.len()].0
        }
    }

    // March rings in cyclic parameter order. Splitting on the shorter diagonal
    // avoids a systematic slant when the angular sample counts differ.
    fn strip(&mut self, g: &Geometry, outer: &[usize], inner: &[usize]) {
        let (m, n) = (outer.len(), inner.len());
        let (mut i, mut j) = (0, 0);
        while i < m || j < n {
            let (a, b) = (outer[i % m], outer[(i + 1) % m]);
            let (d, c) = (inner[j % n], inner[(j + 1) % n]);
            let next = (2 * i + 1) * n;
            let other = (2 * j + 1) * m;
            if next == other {
                if self.point(g, a).distance_squared(self.point(g, c))
                    < self.point(g, b).distance_squared(self.point(g, d))
                {
                    self.faces.extend([[a, b, c], [a, c, d]]);
                } else {
                    self.faces.extend([[a, b, d], [b, c, d]]);
                }
                i += 1;
                j += 1;
            } else if next < other {
                self.faces.push([a, b, d]);
                i += 1;
            } else {
                self.faces.push([a, c, d]);
                j += 1;
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Ball {
    center: V3,
    radius: Q,
    error: Q,
    angle: Q,
}

impl Disk<'_> {
    fn ball(&self, g: &Geometry, opt: &Options) -> Result<Ball> {
        let count = num(self.terminals.len());
        let center = self.terminals.iter().map(|s| s.center).sum::<V3>() / count;
        let radius = opt
            .radius_mm
            .unwrap_or_else(|| self.terminals.iter().map(|s| s.radius).sum::<Q>() / count);
        let mut error = self
            .terminals
            .iter()
            .map(|s| s.center.distance(center) + (s.radius - radius).abs())
            .max()
            .unwrap();
        let mut angle = self.tangent_error;
        let sign = (self.origin - center).dot(self.axis).signum();
        for (&id, &n) in self.ids.iter().zip(&self.normals) {
            let r = g.points[id] - center;
            error = error.max((r.length() - radius).abs());
            angle = angle.max(n.angle_between(unit(r, id)? * sign).to_degrees());
        }
        if !center.is_finite() || !radius.is_finite() || !angle.is_finite() || !error.is_finite() {
            return Err(unsolved("undefined joint rolling sphere"));
        }
        Ok(Ball {
            center,
            radius,
            error,
            angle,
        })
    }

    // Orthogonal least squares intersection of all terminal centerline rays.
    // Their axial distances to the junction are actual available setbacks, not
    // dimensions to be silently obtained by shortening or rescaling a band.
    fn setbacks(&self, bands: &[Band], tolerance: Q) -> Result<Vec<Q>> {
        let mut gram = Matrix3::ZERO;
        let mut rhs = V3::ZERO;
        let mut axes = vec![];
        for (&s, b) in self.terminals.iter().zip(bands) {
            let adjacent = if std::ptr::eq(s, &b.sections[0]) {
                &b.sections[1]
            } else {
                &b.sections[b.sections.len() - 2]
            };
            let v = unit(s.center - adjacent.center, s.ids[0])?;
            let reject = Matrix3::IDENTITY - Matrix3(v.to_array().map(|k| v * k));
            gram += reject;
            rhs += reject * (s.center - self.origin);
            axes.push(v);
        }
        let joint = self.origin + gram.solve(rhs);
        if !joint.is_finite() {
            return Err(unsolved("setback centerlines are parallel or singular"));
        }
        let mut lengths = vec![];
        for (&s, axis) in self.terminals.iter().zip(axes) {
            let available = axis.dot(joint - s.center);
            if !available.is_finite() || available < -tolerance {
                return Err(unsolved(
                    "overrunning band; shorten the terminal before a setback blend",
                )
                .details(
                    json!({"vertex":s.ids[0],"available_mm":available,"tolerance_mm":tolerance}),
                ));
            }
            lengths.push(available);
        }
        for (i, s) in self.terminals.iter().enumerate() {
            for (j, t) in self.terminals.iter().enumerate().take(i) {
                let delta = (s.radius - t.radius).abs();
                if delta > tolerance && lengths[i] + lengths[j] <= delta {
                    return Err(Error::new("fillet_radius_too_large","insufficient setback for a regular varying-radius transition")
                        .details(json!({"vertices":[s.ids[0],t.ids[0]],"available_mm":lengths[i]+lengths[j],"radius_difference_mm":delta})));
                }
            }
        }
        Ok(lengths)
    }
}

// Normal graph in the joint frame. At each boundary sample the inverse
// fourth-power cardinal functions have zero first and second derivatives.
// Blending the local Taylor jets therefore preserves the prescribed tangent
// and, when requested, the cylindrical second fundamental form at that sample.
type GraphControl = (V3, V3, Option<(V3, Q)>, Q);

struct Graph {
    axis: V3,
    controls: Vec<GraphControl>,
}

impl Graph {
    fn new(g: &Geometry, d: &Disk<'_>, g2: bool, setbacks: &[Q]) -> Result<Self> {
        let mut controls = Vec::with_capacity(d.ids.len());
        for (i, &v) in d.ids.iter().enumerate() {
            let n = d.normals[i];
            let jet = d.jets[i];
            if n.dot(d.axis) <= ZERO {
                return Err(unsolved(format!(
                    "multi-valued tangent graph at rim vertex {v}"
                )));
            }
            if g2 && jet.is_none() {
                return Err(Error::new(
                    "fillet_curvature_conflict",
                    format!("no boundary curvature evidence at vertex {v}"),
                ));
            }
            let p = g.points[v] - d.origin;
            let span = d
                .terminals
                .iter()
                .zip(setbacks)
                .filter(|(s, _)| s.ids.contains(&v))
                .map(|(s, &length)| s.radius.hypot(length))
                .max()
                .unwrap_or(ONE);
            controls.push((p, n, if g2 { jet } else { None }, span));
        }
        Ok(Self {
            axis: d.axis,
            controls,
        })
    }

    fn sample(&self, x: V3) -> Result<V3> {
        let mut sum = ZERO;
        let mut value = ZERO;
        let mut scale = ZERO;
        for &(p, n, jet, span) in &self.controls {
            let t = (x - p).reject_from_normalized(self.axis);
            let dist = t.length_squared();
            if dist == ZERO {
                return Ok(p);
            }
            let nd = n.dot(self.axis);
            let mut z = -n.dot(x - p) / nd;
            if let Some((dir, k)) = jet {
                let u = (x - p + self.axis * z).dot(dir);
                z += MID * k * u * u / nd;
            }
            let w = span * span / dist;
            // Normalize before squaring to retain the nearest jet on small gaps.
            if w > scale {
                let f = scale / w;
                sum = sum * f * f;
                value = value * f * f;
                scale = w;
            }
            let r = w / scale;
            value += z * r * r;
            sum += r * r;
        }
        let out = x + self.axis * (value / sum);
        if !out.is_finite() {
            return Err(unsolved("corner jet interpolation outside fixed precision"));
        }
        Ok(out)
    }
}

// Transfer through a convex parameter polygon, never through a nearest
// source vertex. Binary search the fan at vertex zero in regular-disk space.
fn transfer(ids: &[usize], polygon: &[V2], p: V2) -> ([usize; 3], [Q; 3]) {
    let a = polygon[0];
    let (mut lo, mut hi) = (1, polygon.len() - 1);
    while hi - lo > 1 {
        let k = (hi + lo) / 2;
        if (polygon[k] - a).perp_dot(p - a) >= ZERO {
            lo = k;
        } else {
            hi = k;
        }
    }
    let (b, c) = (polygon[lo] - a, polygon[hi] - a);
    let det = b.perp_dot(c);
    let v = (p - a).perp_dot(c) / det;
    let w = b.perp_dot(p - a) / det;
    ([ids[0], ids[lo], ids[hi]], [ONE - v - w, v, w])
}

fn round_patch(
    g: &Geometry,
    d: &Disk<'_>,
    ball: Option<Ball>,
    graph: Option<&Graph>,
    layers: usize,
    preserve_spokes: bool,
) -> Result<MeshPatch> {
    let count = d.ids.len();
    if layers.saturating_mul(count) > 1_000_000
        || (graph.is_some() && layers * count * count > 8_000_000)
    {
        return Err(Error::new(
            "fillet_budget_exceeded",
            "corner exceeds vertex or boundary jet evaluation budget",
        ));
    }
    let mut patch = MeshPatch::default();
    let polygon: Vec<_> = (0..count)
        .map(|i| V2::from_angle(TAU * num(i) / num(count)))
        .collect();
    let mut prev = d.ids.clone();
    let turn = ball.map(|s| {
        d.ids
            .iter()
            .map(|&i| (d.origin - s.center).angle_between(g.points[i] - s.center))
            .max()
            .unwrap()
    });
    if turn.is_some_and(|x| x <= ZERO || x >= RIGHT) {
        return Err(unsolved("corner exceeds a single spherical chart"));
    }
    for layer in (0..layers).rev() {
        let t = num(layer) / num(layers);
        let n = if layer == 0 {
            1
        } else if preserve_spokes {
            // Keep the cut from each material break to the pole on mesh edges.
            count
        } else if let Some(a) = turn {
            // Circumference contracts as sin(latitude), not linearly.
            let samples = num(count) * (a * t).sin() / a.sin();
            ((-(-samples).floor()).int() as usize).max(3)
        } else {
            (layer * count).div_ceil(layers).max(3)
        };
        let mut next = Vec::with_capacity(n);
        for i in 0..n {
            let a = i * count / n;
            let b = (a + 1) % count;
            let u = num(i * count % n) / num(n);
            let target = g.points[d.ids[a]].lerp(g.points[d.ids[b]], u);
            let p = if let Some(s) = ball {
                let pole = unit(d.origin - s.center, d.ids[a])?;
                let dir = unit(target - s.center, d.ids[a])?;
                let turn = pole.angle_between(dir);
                let v = if turn == ZERO {
                    pole
                } else {
                    let (sn, cs) = (turn * t).sin_cos();
                    pole * cs + unit(dir - pole * pole.dot(dir), d.ids[a])? * sn
                };
                s.center + v * s.radius
            } else {
                d.origin + graph.unwrap().sample((target - d.origin) * t)?
            };
            let (src, w) = transfer(&d.ids, &polygon, polygon[a].lerp(polygon[b], u) * t);
            next.push(g.points.len() + patch.added.len());
            patch.added.push((p, src, w));
        }
        if layer == 0 {
            patch
                .faces
                .extend(perimeter(&prev).map(|(a, b)| [a, b, next[0]]));
        } else {
            patch.strip(g, &prev, &next);
        }
        prev = next;
    }
    Ok(patch)
}

#[derive(Clone, Copy)]
struct Node {
    p: V3,
    n: V3,
}

fn hermite(a: V3, b: V3, da: V3, db: V3, t: Q) -> V3 {
    let s = ONE - t;
    a + (b - a) * (t * t * (num(3) - TWO * t)) + (da * s - db * t) * (s * t)
}

fn derivative(a: Node, b: Node) -> V3 {
    let chord = b.p - a.p;
    let da = chord.reject_from_normalized(a.n);
    let db = chord.reject_from_normalized(b.n);
    // For a circular side the cubic control length is 4 R tan(theta/4)/3.
    let cosine = da.normalize().dot(db.normalize());
    let scale = TWO / (ONE + ((ONE + cosine) * MID).max(ZERO).sqrt());
    da.normalize() * chord.length() * scale
}

fn ribbon(a: Node, b: Node, t: Q) -> V3 {
    hermite(a.p, b.p, derivative(a, b), -derivative(b, a), t)
}

struct Grid {
    width: usize,
    height: usize,
    nodes: Vec<Node>,
}

impl Grid {
    fn index(&self, x: usize, y: usize) -> usize {
        if y == 0 {
            x
        } else if x == self.width {
            x + y
        } else if y == self.height {
            self.width * 2 + y - x
        } else {
            self.nodes.len() - y
        }
    }

    fn side(&self, horizontal: bool, end: bool, t: Q) -> Node {
        let count = if horizontal { self.width } else { self.height };
        let get = |k| {
            let i = if horizontal {
                self.index(k, if end { self.height } else { 0 })
            } else {
                self.index(if end { self.width } else { 0 }, k)
            };
            self.nodes[i]
        };
        if t == ONE {
            return get(count);
        }
        let q = t * num(count);
        let i = q.int() as usize;
        let (a, b) = (get(i), get(i + 1));
        let u = q.fract();
        if u == ZERO {
            return a;
        }
        Node {
            p: ribbon(a, b, u),
            n: a.n.lerp(b.n, u).normalize(),
        }
    }

    fn sample(&self, method: &str, uv: V2) -> V3 {
        let (u, v) = (uv.x, uv.y);
        let [bl, br, tr, tl] = [
            0,
            self.width,
            self.width + self.height,
            self.nodes.len() - self.height,
        ]
        .map(|i| self.nodes[i]);
        if method == "bicubic" {
            // Tensor Hermite patch with zero corner twist.
            let dv0 = hermite(
                derivative(bl, tl),
                derivative(br, tr),
                V3::ZERO,
                V3::ZERO,
                u,
            );
            let dv1 = hermite(
                -derivative(tl, bl),
                -derivative(tr, br),
                V3::ZERO,
                V3::ZERO,
                u,
            );
            return hermite(ribbon(bl, br, u), ribbon(tl, tr, u), dv0, dv1, v);
        }
        let [left, right] = [false, true].map(|e| self.side(false, e, v));
        let [bottom, top] = [false, true].map(|e| self.side(true, e, u));
        if method == "coons" {
            let corners = bl.p.lerp(br.p, u).lerp(tl.p.lerp(tr.p, u), v);
            return (left.p.lerp(right.p, u) - corners) + bottom.p.lerp(top.p, v);
        }
        // Gregory blending weights vanish to second order on the opposite
        // sides: each boundary inherits its own Hermite cross derivative.
        if u == ZERO {
            return left.p;
        }
        if u == ONE {
            return right.p;
        }
        if v == ZERO {
            return bottom.p;
        }
        if v == ONE {
            return top.p;
        }
        let (x, y) = (u * (ONE - u), v * (ONE - v));
        ribbon(left, right, u).lerp(ribbon(bottom, top, v), x * x / (x * x + y * y))
    }

    fn build(&self, g: &Geometry, d: &Disk<'_>, method: &str, tol: Q) -> Result<(MeshPatch, Q, Q)> {
        let (w, h) = (self.width, self.height);
        let mut patch = MeshPatch::default();
        let mut previous = vec![];
        let mut gap = ZERO;
        let mut angle = d.tangent_error;
        let mut chord = ZERO;
        let step = V2::new(ONE / num(w), ONE / num(h));
        for y in 0..=h {
            let v = num(y) / num(h);
            let mut row = Vec::with_capacity(w + 1);
            for x in 0..=w {
                let u = num(x) / num(w);
                let uv = V2::new(u, v);
                let p = self.sample(method, uv);
                if !p.is_finite() {
                    return Err(unsolved(format!("singular rectangular patch at ({x},{y})")));
                }
                let index = if x == 0 || x == w || y == 0 || y == h {
                    let i = self.index(x, y);
                    let node = self.nodes[i];
                    gap = gap.max(p.distance(node.p));
                    // Endpoint derivative of a cubic is recovered exactly from
                    // four one-sided samples. Coons is cubic on each side span.
                    if method != "hermite" {
                        for (edge, dir) in [
                            (
                                x == 0 || x == w,
                                V2::X * step.x * if x == w { -ONE } else { ONE },
                            ),
                            (
                                y == 0 || y == h,
                                V2::Y * step.y * if y == h { -ONE } else { ONE },
                            ),
                        ] {
                            if !edge {
                                continue;
                            }
                            let f = |t: Q| self.sample(method, uv + dir * t) - p;
                            let tangent = unit(
                                f(ONE / num(3)) * num(18) - f(TWO / num(3)) * num(9) + f(ONE) * TWO,
                                d.ids[i],
                            )?;
                            angle = angle.max(
                                tangent
                                    .dot(node.n)
                                    .abs()
                                    .atan2(tangent.cross(node.n).length())
                                    .to_degrees(),
                            );
                        }
                    }
                    d.ids[i]
                } else {
                    let (a, b) = (d.ids[self.index(0, y)], d.ids[self.index(w, y)]);
                    patch.added.push((p, [a, b, a], [ONE - u, u, ZERO]));
                    g.points.len() + patch.added.len() - 1
                };
                row.push(index);
                if x > 0 && y > 0 {
                    let [a, b, c, e] = [previous[x - 1], previous[x], index, row[x - 1]];
                    patch.faces.extend([[a, b, c], [a, c, e]]);
                }
                for (other, dir) in [
                    (if x > 0 { Some(row[x - 1]) } else { None }, V2::X * step.x),
                    (if y > 0 { Some(previous[x]) } else { None }, V2::Y * step.y),
                    (
                        if x > 0 && y > 0 {
                            Some(previous[x - 1])
                        } else {
                            None
                        },
                        step,
                    ),
                ] {
                    if let Some(id) = other {
                        let mid = patch.point(g, id).lerp(patch.point(g, index), MID);
                        let deviation = mid.distance(self.sample(method, uv - dir * MID));
                        if !deviation.is_finite() {
                            return Err(unsolved("undefined rectangular chord"));
                        }
                        chord = chord.max(deviation);
                    }
                }
            }
            previous = row;
        }
        if gap > tol {
            return Err(
                unsolved("bicubic side misses retained rim; use an interpolating ribbon")
                    .details(json!({"gap_mm":gap,"tolerance_mm":tol})),
            );
        }
        Ok((patch, angle, chord))
    }
}

pub(super) struct Solution {
    pub(super) patch: MeshPatch,
    pub(super) seed: Option<MeshPatch>,
    pub(super) parents: Vec<usize>,
    pub(super) splits: Vec<[usize; 3]>,
    method: String,
    ball: Option<Ball>,
    graph: Option<Graph>,
    angle: Q,
    chord: Q,
    layers: usize,
    setbacks: Vec<Q>,
}

fn layers(g: &Geometry, d: &Disk<'_>, opt: &Options, ball: Option<Ball>) -> Result<usize> {
    let pole = if let Some(s) = ball {
        s.center + unit(d.origin - s.center, d.ids[0])? * s.radius
    } else {
        d.origin
    };
    let span = d
        .ids
        .iter()
        .map(|&id| match ball {
            Some(s) => s.radius * (g.points[id] - s.center).angle_between(pole - s.center),
            None => g.points[id].distance(pole),
        })
        .max()
        .unwrap();
    let pitch = perimeter(&d.ids)
        .map(|(a, b)| g.points[a].distance(g.points[b]))
        .sum::<Q>()
        / num(d.ids.len());
    let mut step = pitch;
    if let Some(limit) = opt.max_edge_mm {
        step = step.min(limit * MID);
    }
    let r = d.terminals.iter().map(|s| s.radius).min().unwrap();
    if let Some(limit) = opt.chord_tolerance_mm
        && limit < r
    {
        // Initial meridian pitch. Actual triangle error, including the
        // circumferential edges, is checked on the generated mesh below.
        let square = limit * (TWO * r - limit);
        step = step.min(TWO * square.sqrt());
    }
    if let Some(limit) = opt.normal_tolerance_deg {
        step = step.min(r * (limit.to_radians() * MID).sin());
    }
    let ratio = span / step;
    if !ratio.is_finite() || ratio <= ZERO {
        return Err(unsolved("invalid corner sampling pitch"));
    }
    if let Some(n) = opt.segments {
        return Ok(n);
    }
    let needed = (-(-ratio).floor())
        .int()
        .max(opt.min_segments.unwrap_or(1) as i128);
    let max = opt.max_segments.unwrap_or(1024);
    if needed > max as i128 {
        return Err(Error::new(
            "fillet_budget_exceeded",
            "corner sampling exceeds max_segments",
        )
        .details(json!({"required_segments":needed.to_string(),"max_segments":max})));
    }
    Ok(needed as usize)
}

pub(super) fn solve(g: &Geometry, d: &Disk<'_>, bands: &[Band], opt: &Options) -> Result<Solution> {
    let method = opt.method.as_deref().unwrap_or("auto");
    let g2 = opt.continuity.as_deref() == Some("g2");
    let tol = opt.radius_tolerance_mm.unwrap_or(ONE / num(100));
    let angle_tol = opt.tangent_tolerance_deg.unwrap_or(MID);
    if matches!(method, "coons" | "hermite" | "bicubic") {
        if g2 {
            return Err(Error::new(
                "fillet_curvature_conflict",
                "a cubic ribbon cannot impose independent boundary curvature; use multi_boundary",
            ));
        }
        let n = d.ids.len();
        let w = opt.boundary_width.unwrap_or(n / 4);
        if !n.is_multiple_of(2) || w < 2 || w >= n / 2 - 1 {
            return Err(unsolved(
                "rectangular rim needs two or more segments on each side and matching opposite counts",
            ));
        }
        let h = n / 2 - w;
        if w.max(h) > opt.max_segments.unwrap_or(1024)
            || w.min(h) < opt.min_segments.unwrap_or(1)
            || opt.segments.is_some_and(|n| n != w)
            || w * h > 1_000_000
        {
            return Err(Error::new(
                "fillet_budget_exceeded",
                "boundary dimensions conflict with segment limits",
            )
            .details(json!({"width":w,"height":h})));
        }
        let nodes = d
            .ids
            .iter()
            .zip(&d.normals)
            .map(|(&i, &n)| Node { p: g.points[i], n })
            .collect();
        let grid = Grid {
            width: w,
            height: h,
            nodes,
        };
        let (patch, angle, chord) = grid.build(g, d, method, tol.min(ONE / num(1000)))?;
        let mut out = Solution {
            seed: None,
            parents: vec![],
            splits: vec![],
            patch,
            method: method.into(),
            ball: None,
            graph: None,
            angle,
            chord,
            layers: h,
            setbacks: vec![],
        };
        out.refine(g, d, opt, Some(&grid))?;
        return Ok(out);
    }
    if opt.boundary_width.is_some() {
        return Err(bad("boundary_width requires a rectangular patch"));
    }
    let candidate = d.ball(g, opt)?;
    let common = candidate.error <= tol && candidate.angle <= angle_tol;
    let unequal = d
        .terminals
        .iter()
        .any(|s| (s.radius - d.terminals[0].radius).abs() > tol);
    let method = match method {
        "auto" if common && !g2 => "rolling_ball",
        "auto" if unequal => "setback",
        "auto" => "multi_boundary",
        "sphere" | "rolling_ball" | "setback" | "multi_boundary" => method,
        _ => return Err(bad("unknown corner method")),
    };
    let spherical = matches!(method, "sphere" | "rolling_ball");
    if spherical && !common {
        return Err(Error::new(if candidate.error>tol {"fillet_radius_conflict"} else {"fillet_tangent_conflict"},
            "terminal sections do not share a tangent rolling sphere")
            .details(json!({"radial_residual_mm":candidate.error,"radius_tolerance_mm":tol,"angle_deg":candidate.angle,"angle_tolerance_deg":angle_tol})));
    }
    if opt.radius_mm.is_some() && !spherical && !g2 {
        return Err(Error::new(
            "fillet_radius_conflict",
            "no constant-radius corner is supported by these rims; specify a rolling sphere or omit radius_mm",
        ));
    }
    if g2 && (spherical || opt.radius_mm.is_some()) {
        return Err(Error::new(
            "fillet_curvature_conflict",
            "a sphere and a cylinder do not have equal axial curvature",
        ));
    }
    let ball = spherical.then_some(candidate);
    let setbacks = if method == "setback" || unequal {
        d.setbacks(bands, tol)?
    } else {
        vec![]
    };
    let graph = if spherical {
        None
    } else {
        Some(Graph::new(g, d, g2, &setbacks)?)
    };
    let layers = layers(g, d, opt, ball)?;
    let patch = round_patch(g, d, ball, graph.as_ref(), layers, opt.preserve_spokes)?;
    let angle = if spherical {
        candidate.angle
    } else {
        d.tangent_error
    };
    let mut out = Solution {
        seed: None,
        parents: vec![],
        splits: vec![],
        patch,
        method: method.into(),
        ball,
        graph,
        angle,
        chord: ZERO,
        layers,
        setbacks,
    };
    out.refine(g, d, opt, None)?;
    Ok(out)
}

// Exact spherical sag for a triangle: the nearest point to the ball center
// is either the plane projection inside the triangle, or on a closed edge.
fn sag([a, b, c]: [V3; 3], s: Ball) -> Q {
    let n = (b - a).cross(c - a).normalize();
    let dist = (s.center - a).dot(n);
    let x = s.center - n * dist;
    let mut nearest = s.center.distance(a);
    let mut inside = true;
    for (p, q) in [(a, b), (b, c), (c, a)] {
        let e = q - p;
        if e.cross(x - p).dot(n) < ZERO {
            inside = false;
        }
        let t = (s.center - p).dot(e) / e.length_squared();
        nearest = nearest.min(s.center.distance(p + e * t.clamp(ZERO, ONE)));
    }
    if inside {
        nearest = dist.abs();
    }
    (s.radius - nearest).abs().max(
        [a, b, c]
            .map(|p| (s.center.distance(p) - s.radius).abs())
            .into_iter()
            .max()
            .unwrap(),
    )
}

impl Solution {
    fn refine(
        &mut self,
        g: &Geometry,
        d: &Disk<'_>,
        opt: &Options,
        grid: Option<&Grid>,
    ) -> Result<()> {
        let Some(limit) = opt.chord_tolerance_mm else {
            return Ok(());
        };
        if self.ball.is_some() && opt.segments.is_some() {
            return Ok(());
        }
        let seed = opt.partitioned.then(|| self.patch.clone());
        if let Some(ball) = self.ball {
            sphere::refine(g, d, opt, self, ball, limit)?;
        } else {
            adaptive::refine(g, d, opt, self, grid)?;
        }
        if !self.splits.is_empty() {
            debug_assert_eq!(self.patch.faces.len(), self.parents.len());
            self.seed = seed;
        }
        Ok(())
    }
    fn validate(&self, stored: &Geometry, d: &Disk<'_>, opt: &Options) -> Result<Value> {
        let mut chord = self.chord;
        let mut edge = ZERO;
        let mut aspect = ZERO;
        let mut turn = ZERO;
        let mut radial = ZERO;
        let mut encoding = ZERO;
        let first = stored.points.len() - self.patch.added.len();
        for (i, &(p, _, _)) in self.patch.added.iter().enumerate() {
            let point = stored.points[first + i];
            let error = point.distance(p);
            if !error.is_finite() {
                return Err(unsolved("undefined stored position"));
            }
            encoding = encoding.max(error);
            if let Some(s) = self.ball {
                radial = radial.max((point.distance(s.center) - s.radius).abs());
            }
        }
        if self.ball.is_none() && opt.chord_tolerance_mm.is_some() {
            chord += encoding;
        }
        let mut sides = BTreeMap::new();
        for &face in &self.patch.faces {
            let [a, b, c] = face.map(|v| stored.points[v]);
            let normal = (b - a).cross(c - a);
            if normal.dot(d.axis) <= ZERO {
                return Err(Error::new(
                    "fillet_topology_invalid",
                    "folded corner patch; check cut ordering or increase setback",
                )
                .details(json!({"vertices":face})));
            }
            let ratio = aspect_ratio([a, b, c]);
            if !ratio.is_finite() {
                return Err(unsolved("corner aspect outside representable range"));
            }
            aspect = aspect.max(ratio);
            if let Some(s) = self.ball {
                chord = chord.max(sag([a, b, c], s));
            }
            for (i, j) in edges(face) {
                if let Some(other) = sides.remove(&(j, i)) {
                    if opt.normal_tolerance_deg.is_some() {
                        turn = turn.max(normal.angle_between(other).to_degrees());
                    }
                } else {
                    sides.insert((i, j), normal);
                    let (a, b) = (stored.points[i], stored.points[j]);
                    edge = edge.max(a.distance(b));
                    if let Some(graph) = &self.graph {
                        let mid = a.lerp(b, MID) - d.origin;
                        chord = chord.max(graph.sample(mid)?.distance(mid));
                    }
                }
            }
        }
        let rim = self.rim(d);
        if sides.len() != rim.len() || rim.iter().any(|e| !sides.contains_key(e)) {
            return Err(unsolved("patch does not share precisely the requested rim"));
        }
        let tangent = opt.tangent_tolerance_deg.unwrap_or(MID);
        if opt.continuity.as_deref() != Some("g0") && self.angle > tangent {
            return Err(Error::new(
                "fillet_tangent_conflict",
                "joint boundary tangent exceeds tolerance",
            )
            .details(json!({"measured_deg":self.angle,"allowed_deg":tangent})));
        }
        if opt.max_edge_mm.is_some_and(|x| edge > x)
            || opt.max_aspect_ratio.is_some_and(|x| aspect > x)
            || opt.chord_tolerance_mm.is_some_and(|x| chord > x)
            || opt.normal_tolerance_deg.is_some_and(|x| turn > x)
            || radial.max(encoding) > opt.radius_tolerance_mm.unwrap_or(ONE / num(100))
        {
            return Err(Error::new("fillet_precision_exceeded","corner exceeds sampling limits; refine incident rims before blending")
                .details(json!({"edge_mm":edge,"aspect_ratio":aspect,"chord_mm":chord,"normal_step_deg":turn,
                    "radial_mm":radial,"encoding_mm":encoding,"max_edge_mm":opt.max_edge_mm,
                    "max_aspect_ratio":opt.max_aspect_ratio,"chord_tolerance_mm":opt.chord_tolerance_mm,"normal_tolerance_deg":opt.normal_tolerance_deg})));
        }
        Ok(
            json!({"method":self.method,"boundary":d.ids,"terminal_radii_mm":d.terminals.iter().map(|s|s.radius).collect::<Vec<_>>(),
            "setbacks_mm":self.setbacks,"radial_layers":self.layers,"added_vertices":self.patch.added.len(),"added_faces":self.patch.faces.len(),
            "replaced_faces":d.remove.len(),"g0_shared_vertices":rim.len(),"boundary_tangent_error_deg":self.angle,
            "adaptive_edge_splits":self.splits.len(),"rim_splits":rim.len()-d.ids.len(),"chord_tolerance_mm":opt.chord_tolerance_mm,
            "continuity_scope":"analytic boundary sample jets, not triangle face normals","chord_error_mm":chord,
            "chord_measure":if self.ball.is_some() {"spherical_triangle_extremum"} else if opt.chord_tolerance_mm.is_none() {"edge_midpoint_samples"} else if matches!(self.method.as_str(),"coons"|"bicubic") {"bernstein_bound"} else {"edge_and_interior_samples"},
            "corner_center_mm":self.ball.map(|s|s.center.to_array()),"sphere_radius_mm":self.ball.map(|s|s.radius),
            "radius_max_error_mm":self.ball.map(|s|s.error.max(radial)),"encoding_max_error_mm":encoding,
            "max_edge_mm":edge,"max_aspect_ratio":aspect,"max_normal_step_deg":opt.normal_tolerance_deg.map(|_|turn)}),
        )
    }
}

pub(super) fn parse(options: &Value) -> Result<(Options, bool)> {
    let opt = Options::deserialize(options).map_err(bad)?;
    if opt.radius_mm.is_some_and(|x| x <= ZERO) {
        return Err(Error::new(
            "fillet_invalid_radius",
            "positive corner radius required",
        ));
    }
    if options.get("radius_profile").is_some() {
        return Err(Error::new(
            "fillet_radius_conflict",
            "fit variable bands before solving their common rim",
        ));
    }
    if !matches!(opt.continuity.as_deref(), None | Some("g0" | "g1" | "g2"))
        || opt.min_segments.unwrap_or(1) == 0
        || opt.min_segments.unwrap_or(1) > opt.max_segments.unwrap_or(1024)
        || opt.segments.is_some_and(|n| {
            !(opt.min_segments.unwrap_or(1)..=opt.max_segments.unwrap_or(1024)).contains(&n)
        })
        || opt.max_segments.unwrap_or(1024) > 4096
        || opt
            .normal_tolerance_deg
            .is_some_and(|x| x <= ZERO || x >= num(180))
        || opt.max_aspect_ratio.is_some_and(|x| x <= ONE)
        || opt.max_edge_mm.is_some_and(|x| x <= ZERO)
        || opt.chord_tolerance_mm.is_some_and(|x| x <= ZERO)
    {
        return Err(bad(
            "invalid corner continuity, tolerance or segment limits",
        ));
    }
    let grid = matches!(opt.method.as_deref(), Some("coons" | "hermite" | "bicubic"));
    Ok((opt, grid))
}

impl Solution {
    pub(super) fn measure(
        &self,
        stored: &Geometry,
        d: &Disk<'_>,
        opt: &Options,
        grid: bool,
        bands: &[Band],
    ) -> Result<Value> {
        let mut report = self.validate(stored, d, opt)?;
        if grid && let Some(r) = opt.radius_mm {
            let reference = &bands[0].sections[0];
            let deviation = d
                .ids
                .iter()
                .copied()
                .chain(stored.points.len() - self.patch.added.len()..stored.points.len())
                .map(|i| {
                    ((stored.points[i] - reference.center)
                        .reject_from_normalized(reference.axis)
                        .length()
                        - r)
                        .abs()
                })
                .max()
                .unwrap();
            if !deviation.is_finite()
                || deviation > opt.radius_tolerance_mm.unwrap_or(ONE / num(100))
            {
                return Err(Error::new(
                    "fillet_radius_conflict",
                    "rectangular patch misses the requested reference cylinder",
                )
                .details(json!({"radius_mm":r,"max_error_mm":deviation})));
            }
            report["radius_max_error_mm"] = json!(deviation);
        }
        Ok(report)
    }

    pub(super) fn chart(
        &self,
        d: &Disk<'_>,
        ids: impl Iterator<Item = usize>,
        faces: impl Iterator<Item = usize>,
    ) -> Band {
        Band {
            sections: vec![Section {
                ids: ids.collect(),
                center: self.ball.map_or(d.origin, |s| s.center),
                axis: d.axis,
                radius: self.ball.map_or(ZERO, |s| s.radius),
                normals: [d.normals[0], d.normals[1]],
            }],
            faces: faces.collect(),
            supports: Default::default(),
            kind: if self.ball.is_some() {
                "sphere"
            } else {
                "corner"
            }
            .into(),
            confidence: ONE,
            ambiguity: vec![],
        }
    }

    pub(super) fn mode<'a>(&self, options: &'a Value) -> Result<&'a str> {
        let sphere = self.ball.is_some();
        let mode =
            options["normal_mode"]
                .as_str()
                .unwrap_or(if sphere { "analytic" } else { "area" });
        if !matches!(mode, "area" | "angle" | "fitted")
            && !(sphere && matches!(mode, "analytic" | "sphere"))
        {
            return Err(Error::new(
                "fillet_attribute_conflict",
                "requested shading mode incompatible with corner surface",
            ));
        }
        Ok(mode)
    }
}

pub(super) fn blend(
    session: &mut Session,
    key: Key,
    g: &Geometry,
    bands: &[Band],
    options: &Value,
) -> Result<Value> {
    let (opt, grid) = parse(options)?;
    let d = disk(g, bands, &opt, grid)?;
    let solution = solve(g, &d, bands, &opt)?;
    let neighbours = solution.neighbours(g, &d)?;
    let mut remove = std::borrow::Cow::Borrowed(&d.remove);
    let mut faces = std::borrow::Cow::Borrowed(&solution.patch.faces);
    for (id, children) in &neighbours {
        remove.to_mut().insert(*id);
        faces.to_mut().extend_from_slice(children);
    }
    let new_faces = reconstruction::patch(session, key, g, &remove, &solution.patch.added, &faces)?;
    let stored = geometry(&session.current, key)?;
    let mut report = solution.measure(&stored, &d, &opt, grid, bands)?;
    report["retriangulated_neighbours"] = json!(neighbours.len());
    drop(stored);
    if normals::available(&session.current, key)? {
        let patch = solution.chart(
            &d,
            g.points.len()..g.points.len() + solution.patch.added.len(),
            new_faces.into_iter(),
        );
        report["normal_repair"] = normals::fix(session, key, &patch, solution.mode(options)?)?;
    } else if options.get("normal_mode").is_some() {
        return Err(Error::new(
            "fillet_attribute_conflict",
            "normal_mode requires an existing normal stream",
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank() -> Geometry {
        Geometry {
            points: vec![],
            faces: vec![],
            indexed: true,
            removed: BTreeSet::new(),
        }
    }

    // Each incident cylinder ends on its own circular arc; the opposite
    // station deliberately has unrelated indices. No cap or pole is supplied.
    fn incident(g: &mut Geometry, ids: Vec<usize>, center: V3, radius: Q) -> Band {
        let normals = [ids[0], *ids.last().unwrap()].map(|i| (g.points[i] - center).normalize());
        let axis = normals[0].cross(normals[1]).normalize();
        let first = g.points.len();
        for &i in &ids {
            g.points.push(g.points[i] - axis * TWO);
        }
        let start = g.faces.len();
        for (j, w) in ids.windows(2).enumerate() {
            g.faces
                .extend([[w[1], w[0], first + j], [w[1], first + j, first + j + 1]]);
        }
        Band {
            sections: vec![
                Section {
                    ids,
                    center,
                    axis,
                    radius,
                    normals,
                },
                Section {
                    ids: (first..g.points.len()).collect(),
                    center: center - axis * TWO,
                    axis,
                    radius,
                    normals,
                },
            ],
            faces: (start..g.faces.len()).collect(),
            supports: Default::default(),
            kind: "convex".into(),
            confidence: ONE,
            ambiguity: vec![],
        }
    }

    fn join(corners: &[V3], radius: Q) -> (Geometry, Vec<Band>) {
        let mut g = blank();
        for (i, &a) in corners.iter().enumerate() {
            let b = corners[(i + 1) % corners.len()];
            for j in 0..4 {
                g.points
                    .push(a.lerp(b, num(j) / num(4)).normalize() * radius);
            }
        }
        let bands = (0..corners.len())
            .map(|i| {
                let ids = (0..=4).map(|j| (i * 4 + j) % (4 * corners.len())).collect();
                incident(&mut g, ids, V3::ZERO, radius)
            })
            .collect();
        (g, bands)
    }

    fn stored(mut g: Geometry, solution: &Solution) -> Geometry {
        g.points.extend(solution.patch.added.iter().map(|s| s.0));
        g.faces.extend_from_slice(&solution.patch.faces);
        g
    }

    #[test]
    fn fillet_adaptive_spherical_extrema_and_sewn_neighbours() {
        let square = [V3::X, V3::Y, -V3::X, -V3::Y].map(|v| (v + V3::Z).normalize());
        for (corners, r) in [
            (&V3::AXES[..], num(5)),
            (&square[..], num(5)),
            (&V3::AXES[..], ONE / num(10)),
        ] {
            let (g, bands) = join(corners, r);
            let limit = ONE / num(100);
            let opt = Options {
                chord_tolerance_mm: Some(limit),
                max_segments: Some(64),
                ..Default::default()
            };
            let d = disk(&g, &bands, &opt, false).unwrap();
            let s = solve(&g, &d, &bands, &opt).unwrap();
            let neighbours = s.neighbours(&g, &d).unwrap();
            if r > ONE {
                assert!(!neighbours.is_empty());
            }
            let mut open = BTreeSet::new();
            for &tri in &s.patch.faces {
                let points = tri.map(|v| s.patch.point(&g, v));
                // Independent barycentric samples of the known origin-centred sphere.
                for i in 0..=6 {
                    for j in 0..=6 - i {
                        let p =
                            (points[0] * num(i) + points[1] * num(j) + points[2] * num(6 - i - j))
                                / num(6);
                        assert!((p.length() - r).abs() <= limit);
                    }
                }
                for (a, b) in edges(tri) {
                    if !open.remove(&(b, a)) {
                        assert!(open.insert((a, b)));
                    }
                }
            }
            let replaced: BTreeSet<_> = neighbours.iter().map(|(f, _)| *f).collect();
            for &tri in neighbours.iter().flat_map(|(_, tris)| tris).chain(
                g.faces
                    .iter()
                    .enumerate()
                    .filter_map(|(i, f)| (!replaced.contains(&i)).then_some(f)),
            ) {
                for (a, b) in edges(tri) {
                    open.remove(&(b, a));
                }
            }
            assert!(open.is_empty());
            let result = stored(g, &s);
            let report = s.validate(&result, &d, &opt).unwrap();
            assert!(scalar(&report["chord_error_mm"]).unwrap() <= limit);
        }
    }

    #[test]
    fn fillet_adaptive_sphere_budget_and_locked_pitch() {
        let (g, bands) = join(&V3::AXES, num(5));
        let mut opt = Options {
            chord_tolerance_mm: Some(ONE / num(100)),
            max_segments: Some(2),
            ..Default::default()
        };
        let d = disk(&g, &bands, &opt, false).unwrap();
        assert_eq!(
            solve(&g, &d, &bands, &opt).err().unwrap().code,
            "fillet_budget_exceeded"
        );
        opt.segments = Some(2);
        let solution = solve(&g, &d, &bands, &opt).unwrap();
        assert_eq!(
            solution
                .validate(&stored(g, &solution), &d, &opt)
                .unwrap_err()
                .code,
            "fillet_precision_exceeded"
        );
    }

    #[test]
    fn fillet_corner_joint_sphere_and_four_way() {
        let square = [V3::X, V3::Y, -V3::X, -V3::Y].map(|v| (v + V3::Z).normalize());
        for corners in [&V3::AXES[..], &square[..]] {
            let (g, bands) = join(corners, num(5));
            let opt = Options::default();
            let d = disk(&g, &bands, &opt, false).unwrap();
            let s = solve(&g, &d, &bands, &opt).unwrap();
            assert_eq!(s.method, "rolling_ball");
            let initial = g.points.len();
            let output = stored(g, &s);
            s.validate(&output, &d, &opt).unwrap();
            for p in &output.points[initial..] {
                assert!((p.dot(*p) - num(25)).abs() < ONE / num(1_000_000_000));
            }
            let mut degree = BTreeMap::<_, usize>::new();
            for &f in &output.faces {
                for e in edges(f) {
                    *degree.entry(e).or_default() += 1;
                }
            }
            for (i, j) in perimeter(&d.ids) {
                assert_eq!((degree[&(i, j)], degree[&(j, i)]), (1, 1));
            }
        }
    }

    #[test]
    fn fillet_corner_two_band_transition_and_cap_replacement() {
        let (mut g, bands) = join(&V3::AXES, ONE);
        let pole = g.points.len();
        g.points.push(V3::splat(MID));
        let first = g.faces.len();
        for i in 0..12 {
            g.faces.push([i, (i + 1) % 12, pole]);
        }
        let opt = Options {
            method: Some("multi_boundary".into()),
            boundary: (0..12).collect(),
            corner_faces: (first..first + 12).collect(),
            ..Default::default()
        };
        let d = disk(&g, &bands[..2], &opt, false).unwrap();
        let s = solve(&g, &d, &bands[..2], &opt).unwrap();
        assert_eq!(d.remove.len(), 12);
        assert!(s.patch.faces.iter().all(|f| !f.contains(&pole)));
        g.faces.truncate(first);
        s.validate(&stored(g, &s), &d, &opt).unwrap();
    }
    #[test]
    fn fillet_corner_unequal_setbacks_and_short_edge() {
        for length in [num(5), ZERO] {
            let mut g = blank();
            let mut bands = vec![];
            let mut rim = vec![];
            for (i, r) in [num(4), num(3), TWO].into_iter().enumerate() {
                let (u, v) = (V3::AXES[i], V3::AXES[(i + 1) % 3]);
                let center = (u + v) * (num(4) - r) - u.cross(v) * length;
                let start = g.points.len();
                for radial in [u, (u + v).normalize(), v] {
                    g.points.push(center + radial * r);
                }
                rim.extend(start..start + 3);
                bands.push(incident(&mut g, (start..start + 3).collect(), center, r));
            }
            for i in 0..3 {
                let (a, b) = (rim[3 * i + 2], rim[(3 * i + 3) % 9]);
                let n = V3::AXES[(i + 1) % 3];
                let outside =
                    g.points[a].lerp(g.points[b], MID) + (g.points[b] - g.points[a]).cross(n);
                g.faces.push([b, a, g.points.len()]);
                g.points.push(outside);
            }
            let mut opt = Options {
                boundary: rim,
                method: Some("sphere".into()),
                ..Default::default()
            };
            let d = disk(&g, &bands, &opt, false).unwrap();
            assert_eq!(
                solve(&g, &d, &bands, &opt).err().unwrap().code,
                "fillet_radius_conflict"
            );
            opt.method = Some("setback".into());
            let result = solve(&g, &d, &bands, &opt);
            if length == ZERO {
                assert_eq!(result.err().unwrap().code, "fillet_radius_too_large");
            } else {
                let solution = result.unwrap();
                assert_eq!(
                    solution.setbacks,
                    [length + num(3) * MID, length + ONE, length + MID]
                );
                opt.continuity = Some("g2".into());
                let curved = solve(&g, &d, &bands, &opt).unwrap();
                let graph = curved.graph.as_ref().unwrap();
                // The first cylindrical contact has R=4, normal +X and
                // axial direction Z. Check both principal curvatures by
                // independent symmetric differences in millimetres.
                let p = g.points[d.ids[0]] - d.origin;
                let h = ONE / num(10_000);
                for (dir, k) in [(V3::Y, -ONE / num(4)), (V3::Z, ZERO)] {
                    let a = graph.sample(p - dir * h).unwrap();
                    let b = graph.sample(p + dir * h).unwrap();
                    assert!(((b - a) / (TWO * h) - dir).length() < ONE / num(100_000));
                    assert!(((a + b - TWO * p).x / (h * h) - k).abs() < ONE / num(100_000));
                }
                let out = stored(g, &solution);
                solution.validate(&out, &d, &opt).unwrap();
            }
        }
    }

    #[test]
    fn fillet_corner_rejects_conflicting_jets_and_missing_rims() {
        let (mut g, bands) = join(&V3::AXES, ONE);
        let opt = Options {
            continuity: Some("g2".into()),
            ..Default::default()
        };
        assert_eq!(
            disk(&g, &bands, &opt, false).err().unwrap().code,
            "fillet_curvature_conflict"
        );
        g.faces[0].swap(0, 1);
        assert_eq!(
            disk(&g, &bands, &Options::default(), false)
                .err()
                .unwrap()
                .code,
            "fillet_corner_unsolved"
        );
        let (g, bands) = join(&[V3::X, V3::Y, -V3::X, -V3::Y], ONE);
        let opt = Options {
            method: Some("sphere".into()),
            ..Default::default()
        };
        let d = disk(&g, &bands, &opt, false).unwrap();
        assert!(solve(&g, &d, &bands, &opt).is_err());
    }

    #[test]
    fn fillet_corner_curved_hole_real_mgb() {
        let key = Key {
            node: 0,
            primitive: 0,
        };
        for method in ["coons", "hermite", "bicubic"] {
            let mut session = super::super::tests::fixture(num(5), 4, 5, ZERO);
            let original = geometry(&session.current, key).unwrap();
            let removed = BTreeSet::from([16, 17, 18, 19, 28, 29, 30, 31]);
            reconstruction::patch(&mut session, key, &original, &removed, &[], &[]).unwrap();
            let g = geometry(&session.current, key).unwrap();
            let sections = (0..5)
                .map(|k| Section {
                    ids: (k * 7 + 1..=k * 7 + 5).filter(|&i| i != 17).collect(),
                    center: V3::Z * num(5 * k),
                    axis: V3::Z,
                    radius: num(5),
                    normals: [V3::X, V3::Y],
                })
                .collect();
            let band = Band {
                sections,
                faces: (0..g.faces.len()).collect(),
                supports: Default::default(),
                kind: "convex".into(),
                confidence: ONE,
                ambiguity: vec![],
            };
            let args =
                json!({"method":method,"boundary":[9,10,11,18,25,24,23,16],"boundary_width":2});
            blend(&mut session, key, &g, &[band], &args).unwrap();
            let out = geometry(&session.current, key).unwrap();
            assert_eq!(out.faces.len(), original.faces.len());
            assert!(
                out.points[g.points.len()].distance(original.points[17]) < ONE / num(1_000_000)
            );
            assert!(out.faces.iter().all(|f| !f.contains(&17)));
        }
    }
}
