//! Conforming local cuts. A topological edge has one new position, but
//! each incident face independently interpolates its own chart coordinates.
use super::*;

pub(super) fn is_local(tool: &Tool) -> bool {
    matches!(
        tool,
        Tool::SplitEdges { .. }
            | Tool::Subdivide { .. }
            | Tool::Quadrangulate { .. }
            | Tool::Smooth { .. }
            | Tool::Relax { .. }
            | Tool::Remesh { .. }
            | Tool::Decimate { .. }
    )
}

pub(super) struct Region(Vec<bool>);
impl Region {
    pub fn new(m: &Mesh, w: Affine, select: Option<&Select>) -> Result<Self> {
        let Some(select) = select else {
            return Ok(Self(Vec::new()));
        };
        let faces = select.faces(m, w, |i| m.charts[i].0)?;
        if faces.is_empty() {
            return Err(bad("empty face selection"));
        }
        let mut active = vec![false; m.triangles.len()];
        for i in faces {
            active[i] = true;
        }
        Ok(Self(active))
    }
    fn contains(&self, i: usize) -> bool {
        self.0.is_empty() || self.0[i]
    }
    pub fn vertices(&self, m: &Mesh) -> Vec<bool> {
        if self.0.is_empty() {
            return vec![];
        }
        let mut ids = vec![false; m.positions.len()];
        for (i, t) in m.triangles.iter().enumerate() {
            if self.contains(i) {
                for v in t.indices {
                    ids[v as usize] = true;
                }
            }
        }
        ids
    }

    fn cut(
        &mut self,
        m: &mut Mesh,
        mask: &mut Vec<Q>,
        fractions: Map<Edge, Q>,
        quads: bool,
    ) -> Result<()> {
        let extra = fractions.len()
            + if quads {
                self.0.iter().filter(|&&b| b).count()
            } else {
                0
            };
        if m.triangles.len() + 2 * extra > 2_000_000 {
            return Err(Error::new(
                "budget_exceeded",
                "local refinement exceeds 2000000 triangles",
            ));
        }
        let mut marks = Map::new();
        let start = m.positions.len();
        let mut sources = Vec::with_capacity(fractions.len());
        for (e @ [a, b], f) in fractions {
            let p = m.positions[a as usize].lerp(m.positions[b as usize], f);
            marks.insert(e, push(m, p));
            sources.push((e, f));
            if !mask.is_empty() {
                mask.push(mask[a as usize].lerp(mask[b as usize], f));
            }
        }
        let mut centers = Map::new();
        if quads {
            for i in 0..m.triangles.len() {
                if !self.contains(i) {
                    continue;
                }
                let ids = m.triangles[i].indices;
                let p = ids.map(|v| m.positions[v as usize]).into_iter().sum::<V3>() / num(3);
                centers.insert(i, push(m, p));
                if !mask.is_empty() {
                    mask.push(ids.map(|v| mask[v as usize]).into_iter().sum::<Q>() / num(3));
                }
            }
        }
        let size = m.triangles.len() + 2 * extra;
        let old = std::mem::take(&mut m.charts);
        let mut charts = Vec::with_capacity(size);
        let mut active = if self.0.is_empty() {
            Vec::new()
        } else {
            Vec::with_capacity(size)
        };
        split_with(m, &marks, &Set::new(), &centers, |i, parent, child| {
            if !self.0.is_empty() {
                active.push(self.contains(i));
            }
            let (key, uv) = old[i];
            let corner = |v| uv[parent.iter().position(|&x| x == v).unwrap()];
            charts.push((
                key,
                child.map(|v| {
                    if (v as usize) < start {
                        return corner(v);
                    }
                    if let Some(&([a, b], f)) = sources.get(v as usize - start) {
                        corner(a).lerp(corner(b), f)
                    } else {
                        (uv[0] + uv[1] + uv[2]) / num(3)
                    }
                }),
            ));
        });
        self.0 = active;
        m.charts = charts;
        Ok(())
    }

    // The original refine:true footprint is defined on edge midpoints, not
    // face bounds. Preserve its deterministic index order for existing logs.
    pub fn midpoint_band(
        &mut self,
        m: &mut Mesh,
        w: Affine,
        mask: &mut Vec<Q>,
        near: impl Fn(V3) -> bool,
    ) -> Result<()> {
        let mut marks = Map::new();
        for (i, t) in m.triangles.iter().enumerate() {
            if !self.contains(i) {
                continue;
            }
            for k in 0..3 {
                let e @ [a, b] = edge(t.indices[k], t.indices[(k + 1) % 3]);
                let mid = (m.positions[a as usize] + m.positions[b as usize]) * MID;
                if near(w.transform_point3(mid)) {
                    marks.insert(e, MID);
                }
            }
        }
        if !marks.is_empty() {
            self.cut(m, mask, marks, false)?;
        }
        Ok(())
    }

    pub fn refine(
        &mut self,
        m: &mut Mesh,
        w: Affine,
        mask: &mut Vec<Q>,
        settings: Density,
        near: impl Fn(V3, V3) -> bool,
    ) -> Result<bool> {
        let Density {
            levels,
            edge_length,
            curvature,
            quads,
        } = settings;
        if !(1..=5).contains(&levels)
            || edge_length.is_some_and(|s| s <= ZERO || !(s * s).is_finite())
            || curvature.is_some_and(|x| edge_length.is_none() || !(ZERO..=ONE).contains(&x))
        {
            return Err(bad(
                "levels 1..5, positive edge_length, curvature in [0,1] requires edge_length",
            ));
        }
        let before = m.positions.len();
        for _ in 0..levels {
            let points: Vec<_> = m.positions.iter().map(|&v| w.transform_point3(v)).collect();
            let ns = curvature.map(|_| {
                m.triangles
                    .iter()
                    .map(|t| normal(t.indices.map(|v| points[v as usize])))
                    .collect::<Vec<_>>()
            });
            let mut marks = Map::new();
            for (i, t) in m.triangles.iter().enumerate() {
                if !self.contains(i) {
                    continue;
                }
                let [a, b, c] = t.indices.map(|v| points[v as usize]);
                if !near(a.min(b).min(c), a.max(b).max(c)) {
                    continue;
                }
                for [u, v] in [[0, 1], [1, 2], [2, 0]] {
                    marks.insert(edge(t.indices[u], t.indices[v]), MID);
                }
            }
            if let Some(length) = edge_length {
                let h = ns.as_ref().map(|_| halves(m));
                marks.retain(|&[a, b], _| {
                    let stretch = if let (Some(h), Some(ns), Some(weight)) = (&h, &ns, curvature) {
                        let cos = ns[h[&[a, b]].0].dot(ns[h[&[b, a]].0]).clamp(-ONE, ONE);
                        ONE + weight * (ONE - cos)
                    } else {
                        ONE
                    };
                    points[a as usize].distance_squared(points[b as usize])
                        > (length / stretch).powi(2)
                });
            }
            if marks.is_empty() {
                break;
            }
            self.cut(m, mask, marks, quads)?;
        }
        Ok(m.positions.len() != before)
    }
}

pub(super) struct Density {
    pub levels: u8,
    pub edge_length: Option<Q>,
    pub curvature: Option<Q>,
    pub quads: bool,
}

// Lock selection borders, hard features, machining boundaries and actual
// corner-UV discontinuities. Flat triangulation edges remain editable.
fn protected(m: &Mesh, w: Affine, region: &Region, angle: Option<Q>) -> Result<Vec<bool>> {
    let angle = angle.unwrap_or(num(45));
    if angle <= ZERO || angle > num(180) {
        return Err(bad("feature_angle_deg must be in (0,180]"));
    }
    let threshold = angle.to_radians().cos();
    let ns: Vec<_> = m
        .triangles
        .iter()
        .map(|t| {
            normal(
                t.indices
                    .map(|v| w.transform_point3(m.positions[v as usize])),
            )
        })
        .collect();
    let mut locked = vec![false; m.positions.len()];
    let h = halves(m);
    for (&[a, b], &(i, _)) in &h {
        if a >= b {
            continue;
        }
        let j = h[&[b, a]].0;
        let tags = |k: usize| {
            let t = &m.triangles[k];
            (t.machined, t.feature, t.panel)
        };
        if !region.contains(i)
            || !region.contains(j)
            || tags(i) != tags(j)
            || ns[i].dot(ns[j]) < threshold
            || metrics::seam(m, i, j, [a, b])
        {
            locked[a as usize] = true;
            locked[b as usize] = true;
        }
    }
    Ok(locked)
}

struct Fairing<'a> {
    factor: Q,
    iterations: u8,
    feature_angle_deg: Option<Q>,
    project: Option<&'a Solid>,
}
fn fair(
    m: &mut Mesh,
    w: Affine,
    region: &Region,
    mask: &[Q],
    options: Fairing<'_>,
) -> Result<bool> {
    let Fairing {
        factor,
        iterations,
        feature_angle_deg,
        project,
    } = options;
    if factor <= ZERO || factor > ONE || !(1..=32).contains(&iterations) {
        return Err(bad("factor in (0,1], iterations 1..32"));
    }
    let locked = protected(m, w, region, feature_angle_deg)?;
    let mut changed = false;
    let inv = w.inverse();
    let mut accum = vec![(V3::ZERO, 0usize); locked.len()];
    for _ in 0..iterations {
        accum.fill((V3::ZERO, 0));
        for t in &m.triangles {
            for k in 0..3 {
                let i = t.indices[k] as usize;
                if !locked[i] {
                    accum[i].0 += m.positions[t.indices[(k + 1) % 3] as usize] - m.positions[i];
                    accum[i].1 += 1;
                }
            }
        }
        let ns = project.map(|_| crate::subdiv::normals(m)).transpose()?;
        for (i, &(sum, count)) in accum.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let weight = factor * (ONE - mask.get(i).copied().unwrap_or(ZERO));
            if weight == ZERO {
                continue;
            }
            let p = m.positions[i];
            let mut delta = sum * (weight / num(count));
            if let (Some(ns), Some(tree)) = (&ns, project) {
                let n = (inv.basis.transpose() * ns[i]).normalize();
                let world = w.transform_point3(p);
                let tangent = w.transform_vector3(delta).reject_from_normalized(n);
                delta = inv.transform_vector3(tree.closest_surface(world + tangent) - world);
            }
            m.positions[i] += delta;
            changed |= delta.length_squared() > ZERO;
        }
        rebuild(m, false)?;
    }
    Ok(changed)
}

// Each collapse has an independent one-ring. Mapping both endpoints to the
// projected midpoint bounds displacement on every affected source triangle
// by the largest endpoint displacement, including the two collapsed faces.
fn decimate(
    m: &mut Mesh,
    w: Affine,
    region: &Region,
    mask: &mut Vec<Q>,
    source: &Solid,
    tool: &Tool,
) -> Result<()> {
    let Tool::Decimate {
        count,
        max_error,
        feature_angle_deg,
        ..
    } = *tool
    else {
        unreachable!()
    };
    if count == 0 || count > m.positions.len().saturating_sub(4) || max_error <= ZERO {
        return Err(bad(
            "decimate requires feasible count and positive max_error",
        ));
    }
    let mut blocked = protected(m, w, region, feature_angle_deg)?;
    for (i, &weight) in mask.iter().enumerate() {
        blocked[i] |= weight != ZERO;
    }
    let mut adj = vec![Vec::new(); blocked.len()];
    let mut candidates = Vec::new();
    for (i, t) in m.triangles.iter().enumerate() {
        for k in 0..3 {
            let a = t.indices[k] as usize;
            let b = t.indices[(k + 1) % 3] as usize;
            adj[a].push((i, b, k));
            if a < b && !blocked[a] && !blocked[b] {
                let d = w
                    .transform_vector3(m.positions[a] - m.positions[b])
                    .length_squared();
                candidates.push((d, a, b));
            }
        }
    }
    candidates.sort_unstable();
    let mut removed = vec![false; blocked.len()];
    let inv = w.inverse();
    let mut accepted = 0;
    for (_, a, b) in candidates {
        if blocked[a] || blocked[b] {
            continue;
        }
        if adj[a]
            .iter()
            .filter(|&&(_, u, _)| adj[b].iter().any(|&(_, v, _)| u == v))
            .count()
            != 2
        {
            continue;
        }
        let p = w.transform_point3(m.positions[a]);
        let q = w.transform_point3(m.positions[b]);
        let r = source.closest_surface(p.lerp(q, MID));
        if p.distance(r).max(q.distance(r)) > max_error {
            continue;
        }
        let new = inv.transform_point3(r);
        let uv = |v: usize| {
            let (i, _, k) = adj[v][0];
            m.charts[i].1[k]
        };
        let mid = uv(a).lerp(uv(b), MID);
        let fan = || adj[a].iter().chain(&adj[b]);
        if fan().any(|&(i, _, k)| {
            let face = m.triangles[i].indices;
            if face.contains(&(a as u32)) && face.contains(&(b as u32)) {
                return false;
            }
            let old = face.map(|v| m.positions[v as usize]);
            let mut next = old;
            next[k] = new;
            let area = |[x, y, z]: [V2; 3]| (y - x).perp_dot(z - x);
            let mut chart = m.charts[i].1;
            let prev = area(chart);
            chart[k] = mid;
            normal(old).dot(normal(next)) <= ZERO || area(chart) * prev <= ZERO
        }) {
            continue;
        }
        for &(i, v, k) in fan() {
            blocked[v] = true;
            m.triangles[i].indices[k] = a as u32;
            m.charts[i].1[k] = mid;
        }
        m.positions[a] = new;
        removed[b] = true;
        accepted += 1;
        if accepted == count {
            break;
        }
    }
    if accepted != count {
        return Err(Error::new(
            "budget_exceeded",
            format!(
                "only {accepted} of {count} independent collapses meet max_error and protected-feature constraints"
            ),
        ));
    }
    let mut remap = vec![0u32; blocked.len()];
    let mut next = 0;
    for (i, &drop) in removed.iter().enumerate() {
        remap[i] = next as u32;
        if !drop {
            m.positions[next] = m.positions[i];
            if !mask.is_empty() {
                mask[next] = mask[i];
            }
            next += 1;
        }
    }
    m.positions.truncate(next);
    mask.truncate(next);
    let mut i = 0;
    let mut j = 0;
    m.triangles.retain_mut(|t| {
        let [a, b, c] = t.indices;
        let keep = a != b && b != c && c != a;
        if keep {
            t.indices = t.indices.map(|v| remap[v as usize]);
            m.charts[j] = m.charts[i];
            j += 1;
        }
        i += 1;
        keep
    });
    m.charts.truncate(j);
    Ok(())
}

pub(super) fn apply(
    m: &mut Mesh,
    w: Affine,
    tool: &Tool,
    mask: &mut Vec<Q>,
    source: &Solid,
) -> Result<()> {
    let mut selected = match tool {
        Tool::SplitEdges { edges, factor } => {
            let f = factor.unwrap_or(MID);
            if edges.is_empty() || f <= ZERO || f >= ONE {
                return Err(bad("split_edges requires edges and 0 < factor < 1"));
            }
            let h = halves(m);
            let mut cuts = Map::new();
            for &[a, b] in edges {
                if !h.contains_key(&[a, b])
                    || cuts
                        .insert(edge(a, b), if a < b { f } else { ONE - f })
                        .is_some()
                {
                    return Err(bad(format!("invalid or repeated edge {a}-{b}")));
                }
            }
            return Region(Vec::new()).cut(m, mask, cuts, false);
        }
        Tool::Subdivide { select, .. }
        | Tool::Quadrangulate { select }
        | Tool::Smooth { select, .. }
        | Tool::Relax { select, .. }
        | Tool::Remesh { select, .. }
        | Tool::Decimate { select, .. } => Region::new(m, w, Some(select))?,
        _ => unreachable!(),
    };
    let changed = match *tool {
        Tool::Subdivide {
            levels,
            edge_length,
            curvature,
            ..
        } => selected.refine(
            m,
            w,
            mask,
            Density {
                levels,
                edge_length,
                curvature,
                quads: false,
            },
            |_, _| true,
        )?,
        Tool::Quadrangulate { .. } => selected.refine(
            m,
            w,
            mask,
            Density {
                levels: 1,
                edge_length: None,
                curvature: None,
                quads: true,
            },
            |_, _| true,
        )?,
        Tool::Smooth {
            factor,
            iterations,
            feature_angle_deg,
            ..
        }
        | Tool::Relax {
            factor,
            iterations,
            feature_angle_deg,
            ..
        } => fair(
            m,
            w,
            &selected,
            mask,
            Fairing {
                factor,
                iterations,
                feature_angle_deg,
                project: matches!(tool, Tool::Relax { .. }).then_some(source),
            },
        )?,
        Tool::Remesh {
            levels,
            edge_length,
            curvature,
            feature_angle_deg,
            ..
        } => {
            let split = selected.refine(
                m,
                w,
                mask,
                Density {
                    levels,
                    edge_length: Some(edge_length),
                    curvature,
                    quads: false,
                },
                |_, _| true,
            )?;
            let moved = fair(
                m,
                w,
                &selected,
                mask,
                Fairing {
                    factor: MID,
                    iterations: levels,
                    feature_angle_deg,
                    project: Some(source),
                },
            )?;
            split || moved
        }
        Tool::Decimate { .. } => {
            decimate(m, w, &selected, mask, source, tool)?;
            true
        }
        _ => unreachable!(),
    };
    if !changed {
        return Err(bad("no eligible edge or movable vertex in selection"));
    }
    rebuild(m, false)
}
