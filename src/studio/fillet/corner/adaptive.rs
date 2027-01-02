//! Refine the solved surface, not its control mesh. Shared edges own their
//! midpoint and both incident triangles are retriangulated in the same pass.
use super::*;

type Edge = [usize; 2];
type Face = [usize; 3];

// Each Coons cell and the whole tensor bicubic are polynomials of bidegree
// (3,3). The second derivatives are convex combinations of scaled second
// differences of their Bernstein control net.
struct Hessian {
    uu: Q,
    uv: Q,
    vv: Q,
}

impl Hessian {
    fn new(grid: &Grid, method: &str, cell: usize) -> Result<Self> {
        let (x, y) = (cell % grid.width, cell / grid.width);
        let node = |i, j| grid.nodes[grid.index(i, j)];
        let curve = |a: Node, b: Node| {
            [
                a.p,
                a.p + derivative(a, b) / num(3),
                b.p + derivative(b, a) / num(3),
                b.p,
            ]
        };
        let net: [[V3; 4]; 4] = if method == "bicubic" {
            let [a, b, c, d] = [
                node(0, 0),
                node(grid.width, 0),
                node(grid.width, grid.height),
                node(0, grid.height),
            ];
            let bottom = curve(a, b);
            let top = curve(d, c);
            let left = curve(a, d);
            let right = curve(b, c);
            // Zero twist: each endpoint cross derivative repeats on the
            // adjacent control column (cubic smoothstep in the other axis).
            let row = |j: usize, k: usize, base: [V3; 4]| {
                std::array::from_fn(|i| {
                    let side = if i < 2 { left } else { right };
                    base[i] + (side[j] - side[k])
                })
            };
            [bottom, row(1, 0, bottom), row(2, 3, top), top]
        } else {
            let bottom = curve(node(x, 0), node(x + 1, 0));
            let top = curve(node(x, grid.height), node(x + 1, grid.height));
            let left = curve(node(0, y), node(0, y + 1));
            let right = curve(node(grid.width, y), node(grid.width, y + 1));
            // The bilinear correction uses the four corners of the *whole*
            // grid. Left/right and bottom/top are the outer boundary spans.
            std::array::from_fn(|j| {
                std::array::from_fn(|i| {
                    let (s, t) = (num(i) / num(3), num(j) / num(3));
                    let (u, v) = (
                        (num(x) + s) / num(grid.width),
                        (num(y) + t) / num(grid.height),
                    );
                    let corners = node(0, 0).p.lerp(node(grid.width, 0).p, u).lerp(
                        node(0, grid.height)
                            .p
                            .lerp(node(grid.width, grid.height).p, u),
                        v,
                    );
                    left[j].lerp(right[j], u) - corners + bottom[i].lerp(top[i], v)
                })
            })
        };
        let mut h = Self {
            uu: ZERO,
            uv: ZERO,
            vv: ZERO,
        };
        for i in 0..4 {
            for j in 0..4 {
                let p = net[j][i];
                let record = |dst: &mut Q, v: V3| -> Result<()> {
                    let length = v.length();
                    if !length.is_finite() {
                        return Err(unsolved("undefined rectangular curvature"));
                    }
                    *dst = (*dst).max(length);
                    Ok(())
                };
                if i < 2 {
                    record(
                        &mut h.uu,
                        (net[j][i + 2] - net[j][i + 1]) - (net[j][i + 1] - p),
                    )?;
                }
                if j < 2 {
                    record(
                        &mut h.vv,
                        (net[j + 2][i] - net[j + 1][i]) - (net[j + 1][i] - p),
                    )?;
                }
                if i < 3 && j < 3 {
                    record(
                        &mut h.uv,
                        (net[j + 1][i + 1] - net[j + 1][i]) - (net[j][i + 1] - p),
                    )?;
                }
            }
        }
        h.uu *= num(6);
        h.vv *= num(6);
        h.uv *= num(9);
        Ok(h)
    }

    // Taylor about a barycentric point cancels the linear terms. Bound the
    // variance in each coordinate by range²/4 and the mixed term by Cauchy.
    fn bound(&self, extent: V2) -> Q {
        let V2 { x, y } = extent;
        (self.uu * x * x + TWO * self.uv * x * y + self.vv * y * y) / num(8)
    }
}

struct Rectangle<'a> {
    grid: &'a Grid,
    method: &'a str,
    rim: BTreeMap<usize, V2>,
    added: Vec<V2>,
    bounds: Vec<Hessian>,
    gap: Q,
}

impl<'a> Rectangle<'a> {
    fn new(grid: &'a Grid, d: &Disk<'_>, method: &'a str) -> Result<Self> {
        let (w, h) = (grid.width, grid.height);
        let mut rim = BTreeMap::new();
        let mut added = Vec::with_capacity((w - 1) * (h - 1));
        let mut gap = ZERO;
        for y in 0..=h {
            for x in 0..=w {
                let uv = V2::new(num(x) / num(w), num(y) / num(h));
                if x == 0 || y == 0 || x == w || y == h {
                    let i = grid.index(x, y);
                    rim.insert(d.ids[i], uv);
                    if method == "bicubic" {
                        gap = gap.max(grid.sample(method, uv).distance(grid.nodes[i].p));
                    }
                } else {
                    added.push(uv);
                }
            }
        }
        let cells = match method {
            "coons" => w * h,
            "bicubic" => 1,
            _ => 0,
        };
        let bounds = (0..cells)
            .map(|cell| Hessian::new(grid, method, cell))
            .collect::<Result<_>>()?;
        Ok(Self {
            grid,
            method,
            rim,
            added,
            bounds,
            gap,
        })
    }

    fn bound(&self, parent: usize, [a, b, c]: [V2; 3]) -> Option<Q> {
        let span = a.max(b).max(c) - a.min(b).min(c);
        match self.method {
            "coons" => Some(self.bounds[parent / 2].bound(V2::new(
                span.x * num(self.grid.width),
                span.y * num(self.grid.height),
            ))),
            "bicubic" => Some(self.bounds[0].bound(span) + self.gap),
            _ => None,
        }
    }
}

// Gregory ribbons and inverse-distance jet graphs are not polynomials. Check
// edge quarters as well as midpoints (an inflection can hide at the latter),
// and test the face interior separately. These are samples, not extrema.
enum Surface<'a> {
    Grid(Rectangle<'a>),
    Graph {
        graph: &'a Graph,
        origin: V3,
        remaining: usize,
    },
}
impl Surface<'_> {
    fn parameter(&self, g: &Geometry, patch: &MeshPatch, id: usize) -> V3 {
        match self {
            Self::Grid(r) => (if id < g.points.len() {
                r.rim[&id]
            } else {
                r.added[id - g.points.len()]
            })
            .extend(ZERO),
            Self::Graph { .. } => patch.point(g, id),
        }
    }
    fn sample(&mut self, p: V3) -> Result<V3> {
        match self {
            Self::Grid(r) => {
                let q = r.grid.sample(r.method, p.truncate());
                if !q.is_finite() {
                    return Err(unsolved("singular subdivided ribbon"));
                }
                Ok(q)
            }
            Self::Graph {
                graph,
                origin,
                remaining,
            } => {
                *remaining = remaining.checked_sub(graph.controls.len()).ok_or_else(|| {
                    Error::new(
                        "fillet_budget_exceeded",
                        "adaptive corner exceeds boundary jet evaluation budget",
                    )
                })?;
                Ok(*origin + graph.sample(p - *origin)?)
            }
        }
    }
}

// Red split for three marked edges. One and two-edge green splits close
// neighbours without propagating refinement all the way across the disk.
pub(super) fn children(
    face: Face,
    splits: &BTreeMap<Edge, usize>,
    out: &mut Vec<Face>,
    point: impl Fn(usize) -> V3,
) {
    let mid = edges(face).map(|(a, b)| splits.get(&pair(a, b)).copied());
    if let [Some(x), Some(y), Some(z)] = mid {
        let [a, b, c] = face;
        out.extend([[a, x, z], [x, b, y], [z, y, c], [x, y, z]]);
    } else if let Some(i) = (0..3).find(|&i| mid[i].is_some() && mid[(i + 2) % 3].is_none()) {
        let [a, b, c] = [face[i], face[(i + 1) % 3], face[(i + 2) % 3]];
        let x = mid[i].unwrap();
        if let Some(y) = mid[(i + 1) % 3] {
            out.push([x, b, y]);
            if point(a).distance_squared(point(y)) < point(x).distance_squared(point(c)) {
                out.extend([[a, x, y], [a, y, c]]);
            } else {
                out.extend([[a, x, c], [x, y, c]]);
            }
        } else {
            out.extend([[a, x, c], [x, b, c]]);
        }
    } else {
        out.push(face);
    }
}

pub(super) fn refine(
    g: &Geometry,
    d: &Disk<'_>,
    opt: &Options,
    solution: &mut Solution,
    grid: Option<&Grid>,
) -> Result<()> {
    let Some(tolerance) = opt.chord_tolerance_mm else {
        return Ok(());
    };
    let mut segments = grid.map_or(solution.layers, |r| r.width.max(r.height));
    let limit = opt.max_segments.unwrap_or(1024);
    let mut surface = if let Some(grid) = grid {
        let rect = Rectangle::new(grid, d, &solution.method)?;
        if rect.gap > tolerance {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "retained bicubic rim misses requested chord tolerance",
            )
            .details(json!({"gap_mm":rect.gap,"chord_tolerance_mm":tolerance})));
        }
        Surface::Grid(rect)
    } else {
        Surface::Graph {
            graph: solution.graph.as_ref().unwrap(),
            origin: d.origin,
            remaining: 8_000_000 - solution.patch.added.len() * d.ids.len(),
        }
    };
    let patch = &mut solution.patch;
    loop {
        let mut marked = BTreeSet::new();
        let mut tested = BTreeSet::new();
        let mut chord = ZERO;
        for (i, &face) in patch.faces.iter().enumerate() {
            let parent = if solution.parents.is_empty() {
                i
            } else {
                solution.parents[i]
            };
            let params = face.map(|v| surface.parameter(g, patch, v));
            let bound = match &surface {
                Surface::Grid(r) => r.bound(parent, params.map(V3::truncate)),
                _ => None,
            };
            if let Some(error) = bound {
                if !error.is_finite() {
                    return Err(unsolved("undefined rectangular error bound"));
                }
                chord = chord.max(error);
                if error > tolerance {
                    marked.extend(edges(face).map(|(a, b)| pair(a, b)));
                    continue;
                }
                if opt.max_edge_mm.is_none() {
                    continue;
                }
            }
            let mut failed = false;
            for (a, b) in edges([0, 1, 2]) {
                let e = pair(face[a], face[b]);
                if marked.contains(&e) {
                    failed = true;
                    continue;
                }
                if !tested.insert(e) {
                    tested.remove(&e);
                    continue;
                }
                let (p, q) = (patch.point(g, face[a]), patch.point(g, face[b]));
                let mut split = opt.max_edge_mm.is_some_and(|limit| p.distance(q) > limit);
                if bound.is_none() && !split {
                    for t in [MID, MID * MID, ONE - MID * MID] {
                        let delta = surface
                            .sample(params[a].lerp(params[b], t))?
                            .distance(p.lerp(q, t));
                        if !delta.is_finite() {
                            return Err(unsolved("undefined corner edge deviation"));
                        }
                        chord = chord.max(delta);
                        if delta > tolerance {
                            split = true;
                            break;
                        }
                    }
                }
                if split {
                    marked.insert(e);
                    failed = true;
                }
            }
            if failed || bound.is_some() {
                continue;
            }
            let p = face.map(|id| patch.point(g, id)).into_iter().sum::<V3>() / num(3);
            let error = surface
                .sample(params.into_iter().sum::<V3>() / num(3))?
                .distance(p);
            if !error.is_finite() {
                return Err(unsolved("undefined corner interior deviation"));
            }
            chord = chord.max(error);
            if error > tolerance {
                marked.extend(edges(face).map(|(a, b)| pair(a, b)));
            }
        }
        if marked.is_empty() {
            solution.chord = chord;
            return Ok(());
        }
        if let Some(n) = opt.segments {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "fixed segments prevent adaptive corner subdivision",
            )
            .details(json!({"segments":n,"chord_mm":chord,"chord_tolerance_mm":tolerance})));
        }
        segments *= 2;
        if segments > limit || patch.added.len() + marked.len() > 1_000_000 {
            return Err(Error::new("fillet_budget_exceeded","adaptive corner exceeds segment or vertex budget").details(json!({"required_segments":segments,"max_segments":limit,"required_vertices":patch.added.len()+marked.len()})));
        }
        let mut splits = BTreeMap::new();
        for [a, b] in marked {
            let mid = surface
                .parameter(g, patch, a)
                .lerp(surface.parameter(g, patch, b), MID);
            let p = surface.sample(mid)?;
            if let Surface::Grid(r) = &mut surface {
                r.added.push(mid.truncate());
            }
            let id = g.points.len() + patch.added.len();
            patch.added.push((p, [a, b, a], [MID, MID, ZERO]));
            solution.splits.push([a, b, id]);
            splits.insert([a, b], id);
        }
        let capacity = patch.faces.len() + 2 * splits.len();
        let mut faces = Vec::with_capacity(capacity);
        let mut parents = Vec::with_capacity(capacity);
        for (i, &face) in patch.faces.iter().enumerate() {
            children(face, &splits, &mut faces, |id| patch.point(g, id));
            let parent = if solution.parents.is_empty() {
                i
            } else {
                solution.parents[i]
            };
            parents.resize(faces.len(), parent);
        }
        patch.faces = faces;
        solution.parents = parents;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn disk_samples<'a>(points: Vec<V3>, normals: Vec<V3>, axis: V3) -> (Geometry, Disk<'a>) {
        let n = points.len();
        let d = Disk {
            ids: (0..n).collect(),
            remove: BTreeSet::new(),
            terminals: vec![],
            axis,
            origin: points.iter().copied().sum::<V3>() / num(n),
            normals,
            jets: vec![None; n],
            tangent_error: ZERO,
        };
        (
            Geometry {
                points,
                faces: vec![],
                indexed: true,
                removed: BTreeSet::new(),
            },
            d,
        )
    }

    fn cylinder() -> (Geometry, Disk<'static>) {
        let mid = (V3::X + V3::Y).normalize();
        let normals = vec![V3::X, mid, V3::Y, V3::Y, V3::Y, mid, V3::X, V3::X];
        let points = normals
            .iter()
            .zip([0, 0, 0, 1, 2, 2, 2, 1])
            .map(|(&n, z)| n + V3::Z * num(z))
            .collect();
        disk_samples(points, normals, mid)
    }

    fn conforming(g: &Geometry, d: &Disk<'_>, s: &Solution, original_faces: usize) {
        let mut rim: BTreeSet<_> = perimeter(&d.ids).collect();
        for &[a, b, v] in &s.splits {
            assert!(a < v && b < v);
            let (_, source, bary) = s.patch.added[v - g.points.len()];
            assert_eq!(source, [a, b, a]);
            assert_eq!(bary, [MID, MID, ZERO]);
            for (x, y) in [(a, b), (b, a)] {
                if rim.remove(&(x, y)) {
                    rim.extend([(x, v), (v, y)]);
                }
            }
        }
        let mut open = BTreeSet::new();
        assert_eq!(s.parents.len(), s.patch.faces.len());
        assert_eq!(
            s.parents.iter().copied().collect::<BTreeSet<_>>(),
            (0..original_faces).collect()
        );
        for &face in &s.patch.faces {
            let [a, b, c] = face.map(|v| s.patch.point(g, v));
            assert!((b - a).cross(c - a).dot(d.axis) > ZERO);
            for (i, j) in edges(face) {
                if !open.remove(&(j, i)) {
                    assert!(open.insert((i, j)));
                }
            }
        }
        assert_eq!(open, rim);
    }

    #[test]
    fn fillet_adaptive_ribbon_and_tensor_chords() {
        let (g, d) = cylinder();
        let tol = ONE / num(100);
        for method in ["coons", "bicubic", "hermite"] {
            let opt = Options {
                method: Some(method.into()),
                chord_tolerance_mm: Some(tol),
                ..Default::default()
            };
            let s = solve(&g, &d, &[], &opt).unwrap();
            conforming(&g, &d, &s, 8);
            assert!(s.chord <= tol);
            assert!(s.patch.added[0].0.distance(d.axis + V3::Z) < ONE / num(1_000_000));
            for &face in &s.patch.faces {
                for (i, j) in edges(face) {
                    let p = s.patch.point(&g, i).lerp(s.patch.point(&g, j), MID);
                    assert!((p.truncate().length() - ONE).abs() <= tol);
                }
            }
        }
    }

    #[test]
    fn fillet_adaptive_limits_reject_coarse_solution() {
        let (g, d) = cylinder();
        for (segments, max_segments, code) in [
            (Some(2), None, "fillet_precision_exceeded"),
            (None, Some(2), "fillet_budget_exceeded"),
        ] {
            let opt = Options {
                method: Some("hermite".into()),
                segments,
                max_segments,
                chord_tolerance_mm: Some(ONE / num(100)),
                ..Default::default()
            };
            assert_eq!(solve(&g, &d, &[], &opt).err().unwrap().code, code);
        }
    }

    #[test]
    fn fillet_adaptive_graph_reprojects_every_split() {
        let axis = V3::splat(ONE).normalize();
        let terminals: [Section; 3] = std::array::from_fn(|i| {
            let j = (i + 1) % 3;
            Section {
                ids: vec![i, j],
                center: V3::ZERO,
                axis: V3::AXES[(i + 2) % 3],
                radius: ONE,
                normals: [V3::AXES[i], V3::AXES[j]],
            }
        });
        let (g, mut d) = disk_samples(V3::AXES.to_vec(), V3::AXES.to_vec(), axis);
        d.terminals = terminals.iter().collect();
        let mut opt = Options {
            method: Some("multi_boundary".into()),
            ..Default::default()
        };
        let mut s = solve(&g, &d, &[], &opt).unwrap();
        let original_faces = s.patch.faces.len();
        let tol = ONE / num(100);
        opt.chord_tolerance_mm = Some(tol);
        refine(&g, &d, &opt, &mut s, None).unwrap();
        conforming(&g, &d, &s, original_faces);
        let graph = s.graph.as_ref().unwrap();
        for &face in &s.patch.faces {
            for (i, j) in edges(face) {
                let mid = s.patch.point(&g, i).lerp(s.patch.point(&g, j), MID) - d.origin;
                assert!(graph.sample(mid).unwrap().distance(mid) <= tol);
            }
        }
    }
}
