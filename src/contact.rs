//! Narrow phase for declared gap checks and full assembly audits. Distances
//! are measured on the actual transformed triangles, including through holes.
use crate::fixed::{V3 as P, q as num, *};
use crate::{
    error::{Error, Result},
    scene::Part,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub a: String,
    pub b: String,
    pub gap: Q,
    pub tolerance: Option<Q>,
    pub anchors: Option<[String; 2]>,
}

mod assembly;
use crate::scene::Bounds as Box3;
pub(crate) use assembly::BroadPhase;
impl Box3 {
    fn dist2(self, b: Self) -> Q {
        (self.min - b.max)
            .max(b.min - self.max)
            .max(P::ZERO)
            .length_squared()
    }
    fn contains(self, p: P) -> bool {
        (p - self.min).min_element() >= ZERO && (self.max - p).min_element() >= ZERO
    }
}

struct Face {
    id: usize,
    p: [P; 3],
    n: P,
    bounds: Box3,
}
impl Face {
    fn edges(&self) -> [(P, P); 3] {
        let [a, b, c] = self.p;
        [(a, b), (b, c), (c, a)]
    }
    fn projected_inside(&self, p: P, margin: Q) -> bool {
        self.edges().iter().all(|&(a, b)| {
            let e = b - a;
            e.cross(p - a).dot(self.n) > margin * e.length()
        })
    }
    fn distance2(&self, p: P) -> Q {
        if self.projected_inside(p, ZERO) {
            return (p - self.p[0]).dot(self.n).powi(2);
        }
        self.edges()
            .into_iter()
            .map(|(a, b)| {
                let e = b - a;
                p.distance_squared(a + e * ((p - a).dot(e) / e.length_squared()).clamp(ZERO, ONE))
            })
            .fold(Q::MAX, Q::min)
    }
    fn crosses_ray(&self, p: P) -> bool {
        // Half-open +X ray. The same projected edge always belongs to one
        // adjacent face, including hits on diagonals in triangulated caps.
        let proj = |v: P| V2::new(v.y - p.y, v.z - p.z);
        let mut inside = false;
        for (a, b) in self.edges() {
            let (a, b) = (proj(a), proj(b));
            if (a.y > ZERO) != (b.y > ZERO) && a.perp_dot(b) * (b.y - a.y) > ZERO {
                inside = !inside;
            }
        }
        inside && (self.p[0] - p).dot(self.n) * self.n.x > ZERO
    }
}

struct Node {
    bounds: Box3,
    faces: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}
pub(crate) struct Solid {
    vertices: Vec<P>,
    faces: Vec<Face>,
    nodes: Vec<Node>,
    mirrored: bool,
}
impl Solid {
    /// Exact surface separation, plus containment only against closed meshes.
    pub(crate) fn posed_contact(
        &self,
        other: &Self,
        closed: bool,
        other_closed: bool,
    ) -> (Q, [P; 2], bool) {
        let (d2, points, hit) = self.contact_squared(other, closed, other_closed);
        (d2.sqrt(), points, hit)
    }
    pub(crate) fn bounds(&self) -> Box3 {
        self.nodes[0].bounds
    }
    pub(crate) fn contact_squared(
        &self,
        other: &Self,
        closed: bool,
        other_closed: bool,
    ) -> (Q, [P; 2], bool) {
        let mut m = Measurement {
            insert: None,
            distance2: Q::MAX,
            witness: None,
            pair_points: None,
            tolerance: ZERO,
            test_crossing: false,
        };
        m.visit(self, 0, other, 0);
        let contained = |a: &Self, b: &Self| {
            a.faces.iter().any(|f| {
                b.nodes[0].bounds.contains(f.p[0])
                    && b.inside(0, f.p[0], num(1) / num(1000000000u128)) == Some(true)
            })
        };
        let penetration = self.bounds().dist2(other.bounds()) == ZERO
            && (self.penetration(other).is_some()
                || (closed && contained(other, self))
                || (other_closed && contained(self, other)));
        (
            m.distance2,
            m.pair_points.expect("nonempty posed surfaces"),
            penetration,
        )
    }
    fn new(part: &Part) -> Self {
        let vertices: Vec<_> = part.positions().collect();
        let mut result = Self::surface(
            &vertices,
            part.mesh.triangles.iter().enumerate(),
            part.parity,
        );
        result.vertices = vertices;
        result
    }

    pub fn placed(part: &Part, m: Affine) -> Self {
        let vertices: Vec<_> = part
            .mesh
            .positions
            .iter()
            .map(|v| m.transform_point3(*v))
            .collect();
        let mut s = Self::surface(
            &vertices,
            part.mesh.triangles.iter().enumerate(),
            part.parity,
        );
        s.vertices = vertices;
        s
    }
    // A surface crossing and complete containment are independent failures.
    // One interior query per connected shell suffices after the BVH traversal.
    pub fn garment(part: &Part, points: Vec<P>) -> Self {
        let mut s = Self::surface(&points, part.mesh.triangles.iter().enumerate(), part.parity);
        let mut parent: Vec<_> = (0..points.len()).collect();
        fn root(p: &mut [usize], mut i: usize) -> usize {
            while p[i] != i {
                p[i] = p[p[i]];
                i = p[i];
            }
            i
        }
        for face in &part.mesh.triangles {
            let [a, b, c] = face.indices.map(|v| root(&mut parent, v as usize));
            parent[b] = a;
            parent[c] = a;
        }
        s.vertices = points
            .into_iter()
            .enumerate()
            .filter_map(|(i, v)| (parent[i] == i).then_some(v))
            .collect();
        s
    }
    pub fn penetration(&self, b: &Self) -> Option<P> {
        self.crossing(b, None)
    }
    // A specified anatomical junction permits only the two tissue shells to
    // merge inside its moving attachment volume. Continue traversal beyond it.
    pub fn crossing(&self, b: &Self, insert: Option<(P, Q)>) -> Option<P> {
        let mut test = Measurement {
            insert,
            distance2: ZERO,
            witness: None,
            pair_points: None,
            tolerance: ZERO,
            test_crossing: true,
        };
        test.visit(self, 0, b, 0);
        if test.witness.is_some() || std::ptr::eq(self, b) {
            return test.witness;
        }
        for (src, dst) in [(self, b), (b, self)] {
            for &v in &src.vertices {
                if insert.is_none_or(|(c, r)| v.distance(c) > r)
                    && dst.nodes[0].bounds.contains(v)
                    && dst.inside(0, v, num(1) / num(1000000000u128)) == Some(true)
                {
                    return Some(v);
                }
            }
        }
        None
    }
    // Edge/face crossings miss two coincident interface rims sliding along
    // one another. Test face interiors as well, but never classify an open
    // fiber ribbon as a volume.
    pub fn intrusion(&self, b: &Self, insert: Option<(P, Q)>) -> Option<P> {
        if self.vertices.is_empty() || b.vertices.is_empty() {
            let (open, solid) = if self.vertices.is_empty() {
                (self, b)
            } else {
                (b, self)
            };
            let mut test = Measurement {
                insert,
                distance2: ZERO,
                witness: None,
                pair_points: None,
                tolerance: ZERO,
                test_crossing: true,
            };
            test.visit(open, 0, solid, 0);
            return test
                .witness
                .or_else(|| open.interior_witness(solid, num(1) / num(1000000000u128)));
        }
        self.crossing(b, insert).or_else(|| {
            if insert.is_some() {
                None
            } else {
                self.interior_witness(b, num(1) / num(1000000000u128))
                    .or_else(|| b.interior_witness(self, num(1) / num(1000000000u128)))
            }
        })
    }
    pub fn enclosed(&self, b: &Self) -> bool {
        b.inside(0, self.vertices[0], ZERO) == Some(true)
            || self.inside(0, b.vertices[0], ZERO) == Some(true)
    }
    pub fn surface<'a, V: Copy + Into<P>>(
        vertices: &[V],
        triangles: impl Iterator<Item = (usize, &'a crate::mesh::Triangle)>,
        parity: impl Into<Q>,
    ) -> Self {
        Self::indexed(
            vertices,
            triangles.map(|(id, t)| (id, t.indices.map(|i| i as usize))),
            parity,
        )
    }
    pub(crate) fn indexed<V: Copy + Into<P>>(
        vertices: &[V],
        triangles: impl Iterator<Item = (usize, [usize; 3])>,
        parity: impl Into<Q>,
    ) -> Self {
        let _perf = crate::perf::span("bvh_build_ns");
        let mirrored = parity.into() < ZERO;
        let faces = triangles
            .map(|(id, indices)| {
                let mut p = indices.map(|v| vertices[v].into());
                if mirrored {
                    p.swap(1, 2);
                }
                let [a, b, c] = p;
                Face {
                    id,
                    p,
                    n: (b - a).cross(c - a).normalize(),
                    bounds: Box3 {
                        min: a.min(b).min(c),
                        max: a.max(b).max(c),
                    },
                }
            })
            .collect();
        let mut s = Self {
            vertices: Vec::new(),
            faces,
            nodes: Vec::new(),
            mirrored,
        };
        s.split(0, s.faces.len());
        s
    }
    // Open patches have no interior. Reuse the vertex/face and edge/edge
    // narrow phase without classifying a patch as a closed volume.
    pub fn separation(&self, other: &Self, limit: Q) -> Q {
        let mut m = Measurement {
            insert: None,
            distance2: if limit == Q::MAX {
                Q::MAX
            } else {
                limit * limit
            },
            witness: None,
            pair_points: None,
            tolerance: ZERO,
            test_crossing: false,
        };
        m.visit(self, 0, other, 0);
        m.distance2.sqrt()
    }
    fn split(&mut self, start: usize, end: usize) -> usize {
        let faces = &mut self.faces[start..end];
        let mut bounds = faces[0].bounds;
        for f in faces.iter().skip(1) {
            bounds.min = bounds.min.min(f.bounds.min);
            bounds.max = bounds.max.max(f.bounds.max);
        }
        let i = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            faces: start..end,
            children: None,
        });
        if end - start > 6 {
            let k = (bounds.max - bounds.min).max_position();
            let mid = faces.len() / 2;
            let center = |f: &Face| f.bounds.min[k] + f.bounds.max[k];
            faces.select_nth_unstable_by(mid, |a, b| {
                center(a).cmp(&center(b)).then(a.id.cmp(&b.id))
            });
            let m = start + mid;
            self.nodes[i].children = Some([self.split(start, m), self.split(m, end)]);
        }
        i
    }

    fn inside(&self, id: usize, p: P, tol: Q) -> Option<bool> {
        let node = &self.nodes[id];
        let b = node.bounds;
        if p.x > b.max.x + tol
            || p.y < b.min.y - tol
            || p.y > b.max.y + tol
            || p.z < b.min.z - tol
            || p.z > b.max.z + tol
        {
            return Some(false);
        }
        if let Some([l, r]) = node.children {
            return Some(self.inside(l, p, tol)? ^ self.inside(r, p, tol)?);
        }
        let mut parity = false;
        for f in &self.faces[node.faces.clone()] {
            if f.bounds.dist2(Box3 { min: p, max: p }) <= tol * tol && f.distance2(p) <= tol * tol {
                return None;
            }
            parity ^= f.crosses_ray(p);
        }
        Some(parity)
    }
    fn interior_witness(&self, other: &Self, tol: Q) -> Option<P> {
        let bounds = other.nodes[0].bounds;
        // Shared vertices participate in several triangles. Classify each
        // position once per solid pair, including vertices on a contact rim.
        for &p in &self.vertices {
            if bounds.contains(p) && other.inside(0, p, tol) == Some(true) {
                return Some(p);
            }
        }
        for f in &self.faces {
            if f.bounds.dist2(bounds) > ZERO {
                continue;
            }
            let [a, b, c] = f.p;
            // A small step inward detects coincident shells, while a point on
            // a contact face itself never counts as strictly interior.
            let mid = (a + b + c) / num(3);
            if bounds.contains(mid) && other.inside(0, mid, tol) == Some(true) {
                return Some(mid);
            }
            let sample = mid - f.n * (TWO * tol);
            if !self.vertices.is_empty()
                && bounds.contains(sample)
                && other.inside(0, sample, tol) == Some(true)
                && self.inside(0, sample, tol) == Some(true)
            {
                return Some(sample);
            }
        }
        None
    }
}

struct Measurement {
    insert: Option<(P, Q)>,
    distance2: Q,
    witness: Option<P>,
    pair_points: Option<[P; 2]>,
    tolerance: Q,
    test_crossing: bool,
}
impl Measurement {
    fn visit(&mut self, a: &Solid, i: usize, b: &Solid, j: usize) {
        let (x, y) = (&a.nodes[i], &b.nodes[j]);
        let lower = x.bounds.dist2(y.bounds);
        if self.witness.is_some()
            || (lower >= self.distance2 && !(self.test_crossing && lower == ZERO))
        {
            return;
        }
        match (x.children, y.children) {
            (Some(children), _) if y.children.is_none() || x.faces.len() >= y.faces.len() => {
                let ordered = nearer(a, children, y.bounds);
                for k in ordered {
                    self.visit(a, k, b, j);
                }
            }
            (_, Some(children)) => {
                for k in nearer(b, children, x.bounds) {
                    self.visit(a, i, b, k);
                }
            }
            _ => {
                for f in &a.faces[x.faces.clone()] {
                    for g in &b.faces[y.faces.clone()] {
                        if std::ptr::eq(a, b)
                            && (f.id >= g.id || f.p.iter().any(|p| g.p.contains(p)))
                        {
                            continue;
                        }
                        let lower = f.bounds.dist2(g.bounds);
                        if lower < self.distance2 || (self.test_crossing && lower == ZERO) {
                            self.pair(f, g);
                            if self.witness.is_some() {
                                return;
                            }
                        }
                    }
                }
            }
        }
    }
    fn pair(&mut self, a: &Face, b: &Face) {
        for (src, dst) in [(a, b), (b, a)] {
            for (p, q) in src.edges() {
                let (u, v) = ((p - dst.p[0]).dot(dst.n), (q - dst.p[0]).dot(dst.n));
                if u * v < ZERO {
                    let hit = p + (q - p) * (u / (u - v));
                    if dst.projected_inside(hit, ZERO) {
                        self.distance2 = ZERO;
                        self.pair_points = Some([hit, hit]);
                        if self.test_crossing
                            && u.abs().min(v.abs()) > self.tolerance
                            && dst.projected_inside(hit, self.tolerance)
                            && self.insert.is_none_or(|(c, r)| hit.distance(c) > r)
                        {
                            self.witness = Some(hit);
                            return;
                        }
                    }
                }
                if self.distance2 > ZERO {
                    let d = dst.distance2(p);
                    if d < self.distance2 {
                        self.distance2 = d;
                        let q = dst.closest(p);
                        self.pair_points = Some(if std::ptr::eq(src, a) { [p, q] } else { [q, p] });
                    }
                }
            }
        }
        if self.distance2 == ZERO {
            return;
        }
        // Remaining minima lie at a common perpendicular between two open
        // edges. Endpoints and parallel cases are covered by vertex/face.
        for (p, q) in a.edges() {
            let u = q - p;
            for (r, s) in b.edges() {
                let v = s - r;
                let n = u.cross(v);
                let d = n.length_squared();
                let l = (r - p).cross(v).dot(n);
                let t = (r - p).cross(u).dot(n);
                if l > ZERO && t > ZERO && l < d && t < d {
                    let gap = (p - r).dot(n).powi(2) / d;
                    if gap < self.distance2 {
                        self.distance2 = gap;
                        self.pair_points = Some([p + u * (l / d), r + v * (t / d)]);
                    }
                }
            }
        }
    }
}

fn nearer(s: &Solid, mut ids: [usize; 2], b: Box3) -> [usize; 2] {
    if s.nodes[ids[0]].bounds.dist2(b) > s.nodes[ids[1]].bounds.dist2(b) {
        ids.swap(0, 1);
    }
    ids
}
fn measure(a: &Solid, b: &Solid, tol: Q, limit: Q) -> Measurement {
    let _perf = crate::perf::span("bvh_query_ns");
    let (x, y) = (a.nodes[0].bounds, b.nodes[0].bounds);
    let test_crossing = (x.max.min(y.max) - x.min.max(y.min)).min_element() > tol;
    let mut m = Measurement {
        insert: None,
        distance2: if limit == Q::MAX {
            Q::MAX
        } else {
            limit * limit
        },
        witness: None,
        pair_points: None,
        tolerance: tol,
        test_crossing,
    };
    m.visit(a, 0, b, 0);
    if test_crossing && m.witness.is_none() {
        m.witness = a
            .interior_witness(b, tol)
            .or_else(|| b.interior_witness(a, tol));
    }
    m
}

// A sweep's neighbouring bands meet by construction. Non-neighbours
// (including either end cap) must have strictly positive separation.
pub fn check_sweep(mesh: &crate::mesh::Mesh, ends: &[usize], runs: usize) -> Result<()> {
    let vertices: Vec<_> = mesh.positions.to_vec();
    let mut patches = Vec::new();
    let mut start = 0;
    for (i, &end) in ends.iter().enumerate() {
        let band = if i == ends.len() - 2 {
            0
        } else if i == ends.len() - 1 {
            runs + 1
        } else {
            i % runs + 1
        };
        let patch = Solid::surface(
            &vertices,
            mesh.triangles[start..end].iter().enumerate(),
            ONE,
        );
        patches.push((band, patch));
        start = end;
    }
    patches.sort_by(|a, b| a.1.nodes[0].bounds.min.x.cmp(&b.1.nodes[0].bounds.min.x));
    for (index, (i, a)) in patches.iter().enumerate() {
        let bounds = a.nodes[0].bounds;
        for (j, b) in &patches[index + 1..] {
            if b.nodes[0].bounds.min.x > bounds.max.x {
                break;
            }
            if i.abs_diff(*j) > 1
                && bounds.dist2(b.nodes[0].bounds) == ZERO
                && a.separation(b, Q::MAX) == ZERO
            {
                return Err(Error::new(
                    "sweep_self_intersection",
                    format!("path bands {i} and {j} intersect"),
                ));
            }
        }
    }
    Ok(())
}

pub fn audit(
    parts: &[Part],
    checks: &[Check],
    fits: &[crate::cut::Fit],
    assembly_tolerance: Option<Q>,
) -> Result<Value> {
    let tol = assembly_tolerance.unwrap_or(num(1) / num(1000000u128));
    if !tol.is_finite() || tol <= ZERO {
        return Err(Error::new(
            "invalid_tolerance",
            "assembly_tolerance must be positive and finite",
        ));
    }
    let mut pairs = BTreeMap::new();
    let mut add = |i: usize, j: usize, gap: Q, t: Q| {
        if i == j || !gap.is_finite() || gap < ZERO || !t.is_finite() || t <= ZERO {
            return Err(Error::new(
                "invalid_gap",
                "use distinct parts, a nonnegative finite gap and positive finite tolerance",
            )
            .part(&parts[i].id));
        }
        if pairs.insert((i.min(j), i.max(j)), (gap, t)).is_some() {
            return Err(Error::new(
                "duplicate_check",
                format!("duplicate gap check with '{}'", parts[j].id),
            )
            .part(&parts[i].id));
        }
        Ok(())
    };
    for (i, p) in parts.iter().enumerate() {
        if let Some(g) = p.attach.as_ref().and_then(|a| a.gap) {
            add(i, p.parent.expect("attachment parent"), g, tol)?;
        }
    }
    let ids: BTreeMap<_, _> = parts
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    let index = |name: &str| {
        ids.get(name)
            .copied()
            .ok_or_else(|| Error::new("missing_part", "unknown part in gap check").part(name))
    };
    let mut ports = Vec::new();
    for check in checks {
        let (i, j) = (index(&check.a)?, index(&check.b)?);
        let tolerance = check.tolerance.unwrap_or(tol);
        add(i, j, check.gap, tolerance)?;
        if let Some([pa, pb]) = &check.anchors {
            let locate = |p: &Part, name: &str| {
                p.anchors
                    .get(name)
                    .map(|a| a.world(p.world, p.normal_matrix))
                    .ok_or_else(|| {
                        Error::new("missing_anchor", format!("unknown mating port '{name}'"))
                            .part(&p.id)
                    })
            };
            let (a, b) = (locate(&parts[i], pa)?, locate(&parts[j], pb)?);
            let error = (b.origin - a.origin - a.normal * check.gap).length();
            let normal_error = a.opposing_error(b);
            let report = json!({"parts":[check.a,check.b],"anchors":[pa,pb],"origin_error":error,
                "normal_error":normal_error,"tolerance":tolerance,"gap":check.gap});
            if error > tolerance || normal_error > (num(1) / num(100000u128)) {
                return Err(Error::new(
                    "port_mismatch",
                    format!("'{}.{pa}' and '{}.{pb}' do not mate", check.a, check.b),
                )
                .details(report)
                .part(&check.b));
            }
            ports.push(report);
        }
    }
    let full = assembly_tolerance.is_some();
    if !full && pairs.is_empty() && fits.is_empty() {
        return Ok(Value::Null);
    }
    let solids: Vec<std::cell::OnceCell<Solid>> = (0..parts.len())
        .map(|_| std::cell::OnceCell::new())
        .collect();
    let tolerance_squared = tol * tol;
    let mut contacts = Vec::new();
    let mut assertions = Vec::new();
    let mut links = vec![Vec::new(); parts.len()];
    let mut tested = 0;
    let spatial = full.then(|| BroadPhase::new(parts.iter().map(|p| p.bounds).collect()));
    // Explicit gaps and shaft fits can be far apart. Never cull them.
    let mut required = vec![Vec::new(); parts.len()];
    for &(i, j) in pairs.keys() {
        required[i].push(j);
    }
    for f in fits {
        let (i, j) = (index(&f.part)?, index(&f.shaft)?);
        if i != j {
            required[i.min(j)].push(i.max(j));
        }
    }
    let mut candidates = Vec::new();
    for (i, a) in solids.iter().enumerate() {
        required[i].sort_unstable();
        candidates.clear();
        candidates.extend_from_slice(&required[i]);
        if let Some(tree) = &spatial {
            tree.following(i, ZERO, tolerance_squared, &mut candidates);
        }
        candidates.sort_unstable();
        candidates.dedup();
        for &j in &candidates {
            let check = pairs.get(&(i, j));
            let a = a.get_or_init(|| Solid::new(&parts[i]));
            let b = solids[j].get_or_init(|| Solid::new(&parts[j]));
            if a.bounds().dist2(b.bounds()) > tolerance_squared
                && required[i].binary_search(&j).is_err()
            {
                continue;
            }
            tested += 1;
            let (name, other) = (&parts[i].id, &parts[j].id);
            let margin = check.map_or(tol, |&(_, t)| if full { t.min(tol) } else { t });
            let m = measure(
                a,
                b,
                margin,
                if check.is_some() { Q::MAX } else { tol * TWO },
            );
            if let Some(p) = m.witness {
                return Err(Error::new(
                    "interference",
                    format!("'{name}' penetrates '{other}' near {p} m; tolerance {margin} m"),
                )
                .details(json!({"parts":[name,other],"witness":p,"tolerance":margin}))
                .part(other));
            }
            let gap = m.distance2.sqrt();
            if let Some(&(expected, t)) = check {
                if (gap - expected).abs() > t {
                    return Err(Error::new(
                        "contact_gap",
                        format!(
                            "'{name}' to '{other}': measured {gap} m, expected {expected} +/- {t} m"
                        ),
                    )
                    .details(
                        json!({"parts":[name,other],"gap":gap,"expected":expected,"tolerance":t}),
                    )
                    .part(other));
                }
                assertions.push(
                    json!({"parts":[name,other],"gap":gap,"expected":expected,"tolerance":t}),
                );
            }
            if gap <= tol {
                contacts.push(json!({"parts":[name,other],"gap":gap}));
                links[i].push(j);
                links[j].push(i);
            }
        }
    }
    if full {
        let mut visited = vec![false; parts.len()];
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            if !visited[i] {
                visited[i] = true;
                stack.extend(&links[i]);
            }
        }
        if let Some(i) = visited.iter().position(|seen| !*seen) {
            return Err(Error::new(
                "floating_part",
                format!("no contact path to '{}' within {tol} m", parts[0].id),
            )
            .part(&parts[i].id));
        }
    }
    let mut result = json!({"full_assembly":full,"tolerance":tol,"pairs_tested":tested,"assertions":assertions,"contacts":contacts,"interferences":0});
    if !ports.is_empty() {
        result["ports"] = json!(ports);
    }
    Ok(result)
}

// The supporting plane at a convex triangle's nearest point separates
// the entire swept particle segment, including edge and vertex contacts.
impl Face {
    fn closest(&self, p: P) -> P {
        if self.projected_inside(p, ZERO) {
            return p - self.n * (p - self.p[0]).dot(self.n);
        }
        let mut q = self.p[0];
        for (a, b) in self.edges() {
            let e = b - a;
            let v = a + e * ((p - a).dot(e) / e.length_squared()).clamp(ZERO, ONE);
            if v.distance_squared(p) < q.distance_squared(p) {
                q = v
            }
        }
        q
    }
}
impl Solid {
    pub(crate) fn collider(part: &Part) -> Self {
        Self::new(part)
    }
    fn near(&self, i: usize, p: P, d: &mut Q, plane: &mut (P, P)) {
        let node = &self.nodes[i];
        let query = Box3 { min: p, max: p };
        if node.bounds.dist2(query) > *d {
            return;
        }
        if let Some(children) = node.children {
            for child in nearer(self, children, query) {
                self.near(child, p, d, plane);
            }
        } else {
            for f in &self.faces[node.faces.clone()] {
                if f.bounds.dist2(query) > *d {
                    continue;
                }
                let q = f.closest(p);
                let r = p.distance_squared(q);
                if r < *d {
                    *d = r;
                    *plane = (q, f.n)
                }
            }
        }
    }
    pub(crate) fn closest_surface(&self, p: P) -> P {
        let mut hit = (P::ZERO, P::ZERO);
        let mut d = Q::MAX;
        self.near(0, p, &mut d, &mut hit);
        hit.0
    }
    // Exact closest point on the original triangles, not on a voxel cache.
    // Use half-open ray parity at concave edges and vertices as well.
    pub(crate) fn signed_distance(&self, p: P) -> (Q, P) {
        let mut d = Q::MAX;
        let mut hit = (P::ZERO, P::ZERO);
        self.near(0, p, &mut d, &mut hit);
        let (q, n) = hit;
        if d == ZERO {
            return (ZERO, n);
        }
        let s = if self.inside(0, p, ZERO) == Some(true) {
            -ONE
        } else {
            ONE
        };
        let v = s * d.sqrt();
        (v, (p - q) / v)
    }
    pub(crate) fn seat(&self, p: P, r: Q) -> P {
        let inside = self.inside(0, p, ZERO) == Some(true);
        let mut d = if inside { Q::MAX } else { r * r };
        let mut plane = (P::ZERO, P::ZERO);
        self.near(0, p, &mut d, &mut plane);
        if !inside && d >= r * r {
            return p;
        }
        let (q, n) = plane;
        if d < (num(1) / num(1000000000000000000000000u128)) {
            return q + n * r;
        }
        q + (p - q) * ((if inside { -r } else { r }) / d.sqrt())
    }
    pub(crate) fn sweep_particle(&self, p: P, to: &mut P, r: Q) -> bool {
        fn visit(s: &Solid, i: usize, b: Box3, p: P, q: &mut P, r: Q) -> bool {
            let node = &s.nodes[i];
            if node.bounds.dist2(b) > r * r {
                return false;
            }
            if let Some([l, h]) = node.children {
                return visit(s, l, b, p, q, r) | visit(s, h, b, p, q, r);
            }
            let mut hit = false;
            for f in &s.faces[node.faces.clone()] {
                if f.bounds.dist2(b) > r * r {
                    continue;
                }
                let a = f.closest(p);
                let n = (p - a).normalize();
                let depth = r - (*q - a).dot(n);
                if depth > (num(1) / num(100000000u128)) {
                    *q += depth * n;
                    hit = true;
                }
            }
            hit
        }
        visit(
            self,
            0,
            Box3 {
                min: p.min(*to),
                max: p.max(*to),
            },
            p,
            to,
            r,
        )
    }
}

// Certify a cloth triangle's swept prism in collider space. Project its
// six endpoints, expanded by thickness and the slerp interpolation bound.
// An unresolved prism is split in time; it may never pass on samples alone.
impl Solid {
    pub(crate) fn swept_face(&self, from: [P; 3], to: [P; 3], margin: Q) -> Option<(usize, Q, Q)> {
        fn separates(axis: P, a: &[P; 6], b: &Face, r: Q) -> bool {
            let norm = axis.length_squared();
            if norm == ZERO {
                return false;
            }
            let lo = axis.dot(b.p[1] - b.p[0]);
            let hi = axis.dot(b.p[2] - b.p[0]);
            let l = lo.min(hi).min(ZERO);
            let h = lo.max(hi).max(ZERO);
            let mut min = Q::MAX;
            let mut max = -Q::MAX;
            for p in a {
                let d = axis.dot(*p - b.p[0]);
                min = min.min(d);
                max = max.max(d);
            }
            let gap = (min - h).max(l - max);
            gap > ZERO && gap * gap > norm * r * r
        }
        fn clear(p: &[P; 6], f: &Face, r: Q) -> bool {
            if separates(f.n, p, f, r) {
                return true;
            }
            for i in [0, 3] {
                if separates((p[i + 1] - p[i]).cross(p[i + 2] - p[i]), p, f, r) {
                    return true;
                }
                for j in 0..3 {
                    let e = p[i + j] - p[i + (j + 1) % 3];
                    for (a, b) in f.edges() {
                        if separates(e.cross(b - a), p, f, r) {
                            return true;
                        }
                    }
                }
            }
            false
        }
        fn visit(s: &Solid, i: usize, b: Box3, p: &[P; 6], r: Q) -> Option<usize> {
            let node = &s.nodes[i];
            if node.bounds.dist2(b) > r * r {
                return None;
            }
            if let Some([l, h]) = node.children {
                return visit(s, l, b, p, r).or_else(|| visit(s, h, b, p, r));
            }
            s.faces[node.faces.clone()]
                .iter()
                .find(|f| f.bounds.dist2(b) <= r * r && !clear(p, f, r))
                .map(|f| f.id)
        }
        fn interval(s: &Solid, a: [P; 3], b: [P; 3], r: Q, lo: Q, hi: Q) -> Option<(usize, Q, Q)> {
            let v = [a[0], a[1], a[2], b[0], b[1], b[2]];
            let bounds = Box3 {
                min: v.into_iter().reduce(P::min).unwrap(),
                max: v.into_iter().reduce(P::max).unwrap(),
            };
            let id = visit(s, 0, bounds, &v, r)?;
            if hi - lo <= ONE / num(1024) {
                return Some((id, lo, hi));
            }
            let m = std::array::from_fn(|i| (a[i] + b[i]) * MID);
            let t = (lo + hi) * MID;
            interval(s, a, m, r, lo, t).or_else(|| interval(s, m, b, r, t, hi))
        }
        interval(self, from, to, margin, ZERO, ONE)
    }
}

// All positive ray hits. Retain barycentric coordinates for opacity queries
// on open, double-sided charts. No inside/outside assumption for the cards.
impl Solid {
    // `triangle` must use the same IDs, positions and winding as the BVH
    // input before its parity swap. Distances stay in the caller's units.
    pub(crate) fn wall_chord(
        &self,
        face: usize,
        parity: Q,
        triangle: impl Fn(usize) -> [P; 3],
    ) -> Result<Q> {
        let [a, b, c] = triangle(face);
        let origin = (a + b + c) / num(3);
        let dir = (c - a).cross(b - a).normalize() * parity;
        let mut first = Q::MAX;
        self.layers(origin, dir, |j, mut weights| {
            if j != face {
                if parity < ZERO {
                    weights.swap(1, 2);
                }
                let hit = triangle(j)
                    .into_iter()
                    .zip(weights)
                    .map(|(p, w)| (p - origin) * w)
                    .sum::<P>();
                first = first.min(hit.dot(dir));
            }
        });
        if first <= ZERO || first == Q::MAX {
            return Err(
                Error::new("precision_unverified", "no reliable opposite wall")
                    .details(json!({"face":face})),
            );
        }
        Ok(first)
    }
    pub(crate) fn layers(
        &self,
        origin: impl Into<P>,
        dir: impl Into<P>,
        mut hit: impl FnMut(usize, [Q; 3]),
    ) {
        let (origin, dir) = (origin.into(), dir.into());
        let inv = P::from_array(
            dir.to_array()
                .map(|d| if d == ZERO { ZERO } else { ONE / d }),
        );
        let mut todo = vec![0];
        while let Some(i) = todo.pop() {
            let node = &self.nodes[i];
            let mut a = (node.bounds.min - origin) * inv;
            let mut b = (node.bounds.max - origin) * inv;
            // Parallel rays either miss the slab or put no bound on time.
            if (0..3).any(|k| {
                dir[k] == ZERO && (origin[k] < node.bounds.min[k] || origin[k] > node.bounds.max[k])
            }) {
                continue;
            }
            for k in 0..3 {
                if dir[k] == ZERO {
                    a[k] = -Q::MAX;
                    b[k] = Q::MAX;
                }
            }
            if a.min(b).max_element().max(ZERO) > a.max(b).min_element() {
                continue;
            }
            if let Some(pair) = node.children {
                todo.extend(pair);
                continue;
            }
            for f in &self.faces[node.faces.clone()] {
                let [v, b, c] = f.p;
                let (e, h) = (b - v, c - v);
                let p = dir.cross(h);
                let d = e.dot(p);
                if d == ZERO {
                    continue;
                }
                let s = origin - v;
                let u = s.dot(p) / d;
                let q = s.cross(e);
                let w = dir.dot(q) / d;
                if u >= ZERO && w >= ZERO && u + w <= ONE && h.dot(q) / d > ZERO {
                    hit(f.id, [ONE - u - w, u, w])
                }
            }
        }
    }
}

// BVH inputs are exactly the local positions, ordered indices, transform
// and parity. Comparing actual values also covers posed and edited scenes.
struct Spatial {
    positions: Vec<P>,
    indices: Vec<[u32; 3]>,
    world: Affine,
    parity: Q,
    tree: std::rc::Rc<Solid>,
    bytes: usize,
}
thread_local! {
    static SPATIAL:std::cell::RefCell<std::collections::VecDeque<Spatial>>=const{std::cell::RefCell::new(std::collections::VecDeque::new())};
}
pub fn clear_queries() {
    SPATIAL.with_borrow_mut(|cache| cache.clear());
}
pub fn query_tree(part: &Part) -> std::rc::Rc<Solid> {
    let mesh = &part.mesh;
    let indices = || mesh.triangles.iter().map(|t| t.indices);
    if let Some(tree) = SPATIAL.with_borrow(|cache| {
        cache
            .iter()
            .find(|entry| {
                entry.world == part.world
                    && entry.parity == part.parity
                    && entry.positions == mesh.positions
                    && indices().eq(entry.indices.iter().copied())
            })
            .map(|e| e.tree.clone())
    }) {
        crate::perf::event("bvh_hit", 1);
        return tree;
    }
    let tree = std::rc::Rc::new(Solid::new(part));
    let bytes = tree.vertices.capacity() * size_of::<P>()
        + tree.faces.capacity() * size_of::<Face>()
        + tree.nodes.capacity() * size_of::<Node>()
        + size_of_val(mesh.positions.as_slice())
        + mesh.triangles.len() * size_of::<[u32; 3]>();
    const LIMIT: usize = 64 << 20;
    if bytes <= LIMIT {
        SPATIAL.with_borrow_mut(|cache| {
            let mut total = bytes + cache.iter().map(|e| e.bytes).sum::<usize>();
            while total > LIMIT || cache.len() >= 16 {
                total -= cache.pop_front().expect("nonempty").bytes;
            }
            cache.push_back(Spatial {
                positions: mesh.positions.clone(),
                indices: indices().collect(),
                world: part.world,
                parity: part.parity,
                tree: tree.clone(),
                bytes,
            });
        })
    }
    tree
}
pub fn closest_pair(a: &Part, b: &Part) -> Value {
    let mut m = Measurement {
        insert: None,
        distance2: Q::MAX,
        witness: None,
        tolerance: ZERO,
        test_crossing: false,
        pair_points: None,
    };
    let (left, right) = (query_tree(a), query_tree(b));
    let _time = crate::perf::span("bvh_query_ns");
    m.visit(&left, 0, &right, 0);
    json!({"distance":m.distance2.sqrt(),"points":m.pair_points.unwrap()})
}
impl Solid {
    pub fn self_hit(&self, mesh: &crate::mesh::Mesh) -> Option<[usize; 2]> {
        self.self_hit_indexed(|i| mesh.triangles[i].indices.map(|v| v as usize))
    }
    pub(crate) fn self_hit_indexed(
        &self,
        indices: impl Fn(usize) -> [usize; 3],
    ) -> Option<[usize; 2]> {
        // Face::p is stored in outward winding. Keep even canonicalized
        // seam IDs paired with their actual positions on reflected nodes.
        let ordered = |id| {
            let mut ids = indices(id);
            if self.mirrored {
                ids.swap(1, 2);
            }
            ids
        };
        // Separating axes include the in-plane edge normals for coplanar faces.
        for a in &self.faces {
            let mut stack = vec![0];
            while let Some(i) = stack.pop() {
                let node = &self.nodes[i];
                if node.bounds.dist2(a.bounds) > ZERO {
                    continue;
                }
                if let Some(c) = node.children {
                    stack.extend(c);
                    continue;
                }
                for b in &self.faces[node.faces.clone()] {
                    if a.id >= b.id || a.bounds.dist2(b.bounds) > ZERO {
                        continue;
                    }
                    let x = ordered(a.id);
                    let y = ordered(b.id);
                    let common = x.iter().filter(|v| y.contains(v)).count();
                    if common == 2 {
                        if a.n.dot(b.n) < -(num(999999999999u64) / num(1000000000000u64)) {
                            return Some([a.id, b.id]);
                        }
                        continue;
                    }
                    let separates = |axis: P| {
                        if axis.length_squared() == ZERO {
                            return false;
                        }
                        let pa = a.p.map(|p| (p - a.p[0]).dot(axis));
                        let pb = b.p.map(|p| (p - a.p[0]).dot(axis));
                        let gap = |u: [Q; 3], v: [Q; 3]| {
                            u.into_iter().fold(Q::MAX, Q::min) - v.into_iter().fold(-Q::MAX, Q::max)
                        };
                        if common == 0 {
                            return gap(pa, pb) > ZERO || gap(pb, pa) > ZERO;
                        }
                        let only = |u: [usize; 3], v: [usize; 3], p: [Q; 3], sign: Q| {
                            let origin = p[u.iter().position(|i| v.contains(i)).unwrap()];
                            (0..3).all(|k| v.contains(&u[k]) || (p[k] - origin) * sign > ZERO)
                        };
                        [ONE, -ONE]
                            .iter()
                            .any(|&s| only(x, y, pa, s) && only(y, x, pb, -s))
                    };
                    let ea = a.edges().map(|(p, q)| q - p);
                    let eb = b.edges().map(|(p, q)| q - p);
                    if separates(a.n)
                        || separates(b.n)
                        || ea.iter().any(|&u| {
                            separates(a.n.cross(u))
                                || eb
                                    .iter()
                                    .any(|&v| separates(u.cross(v)) || separates(b.n.cross(v)))
                        })
                    {
                        continue;
                    }
                    if common == 1 {
                        // In a flat fan the separating direction may lie between two boundary axes.
                        let v = x.iter().position(|i| y.contains(i)).unwrap();
                        let w = y.iter().position(|i| x.contains(i)).unwrap();
                        let dirs = |f: &Face, k: usize| {
                            [1, 2].map(|j| (f.p[(k + j) % 3] - f.p[k]).normalize())
                        };
                        let [u, v] = dirs(a, v);
                        let [r, s] = dirs(b, w);
                        let edges = [u, v, -r, -s];
                        if separates(u + v - r - s)
                            || edges.iter().any(|&i| {
                                edges.iter().any(|&j| {
                                    separates(i + j)
                                        || edges.iter().any(|&k| separates((i - j).cross(i - k)))
                                })
                            })
                        {
                            continue;
                        }
                    }
                    return Some([a.id, b.id]);
                }
            }
        }
        None
    }
}
