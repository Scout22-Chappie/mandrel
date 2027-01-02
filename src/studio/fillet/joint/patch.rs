//! The solver sees a welded disk. The writer sees source rows only. A geometric
//! sample can therefore become several rows, never a mixture of two bindings.
use super::*;
use corner::{Disk, MeshPatch};
use reconstruction::Plan;
mod refine;

type Tri = [usize; 3];
type Source = (Tri, [Q; 3]);

pub(super) struct Output<'a> {
    pub(super) next: Assembly,
    pub(super) band: Band,
    pub(super) charts: Vec<Band>,
    pub(super) action: Value,
    pub(super) mode: &'a str,
}

// Match detection's first referenced row. Preserve original face numbering,
// so both explicit cuts and automatically flood-filled caps remain addressable.
fn weld(g: &Geometry, boundary: &mut [usize]) -> Result<Geometry> {
    let mut positions = BTreeMap::new();
    let faces = g
        .faces
        .iter()
        .map(|f| f.map(|v| *positions.entry(g.points[v]).or_insert(v)))
        .collect();
    for v in boundary {
        if *v >= g.points.len() || g.removed.contains(v) {
            return Err(bad("expected an active corner boundary row"));
        }
        *v = *positions
            .get(&g.points[*v])
            .ok_or_else(|| bad("unreferenced boundary row"))?;
    }
    Ok(Geometry {
        faces,
        points: g.points.clone(),
        indexed: true,
        removed: BTreeSet::new(),
    })
}

#[derive(Clone, Copy)]
struct Side {
    part: usize,
    a: usize,
    b: usize,
    tip: usize,
}

// For replacement the *inside* halfedge carries the material, even when the
// neighbouring strip has a different material or a different UV seam.
fn sides(a: &Assembly, welded: &Geometry, d: &Disk<'_>) -> Result<Vec<Side>> {
    let n = d.ids.len();
    let rim: BTreeMap<_, _> = (0..n)
        .map(|i| ((d.ids[i], d.ids[(i + 1) % n]), i))
        .collect();
    let mut sides = vec![None; n];
    let hole = d.remove.is_empty();
    for (f, face) in welded.faces.iter().enumerate() {
        if !hole && !d.remove.contains(&f) {
            continue;
        }
        for (u, v) in edges([0, 1, 2]) {
            let (i, j) = if hole { (v, u) } else { (u, v) };
            let Some(&k) = rim.get(&(face[i], face[j])) else {
                continue;
            };
            let raw = a.g.faces[f];
            let side = Side {
                part: a.face(f).0,
                a: raw[i],
                b: raw[j],
                tip: raw[3 - i - j],
            };
            if sides[k].replace(side).is_some() {
                return Err(conflict("ambiguous rim material"));
            }
        }
    }
    sides
        .into_iter()
        .map(|s| s.ok_or_else(|| conflict("missing oriented source halfedge for corner")))
        .collect()
}

struct Partition<'a> {
    a: &'a Assembly,
    patch: &'a MeshPatch,
    plans: Vec<Plan>,
    // Map each chart's new rows to logical solver samples, for a check of the
    // stored, transformed positions (including *all* copies along each seam).
    copies: Vec<Vec<usize>>,
    rows: BTreeMap<(usize, usize), usize>,
    owners: Vec<(usize, Tri)>,
}
impl Partition<'_> {
    fn face(
        &mut self,
        part: usize,
        chart: usize,
        face: Tri,
        mut transfer: impl FnMut(usize) -> Result<Source>,
    ) -> Result<()> {
        let r = &self.a.ranges[part];
        let plan = &mut self.plans[part];
        let mut out = [0; 3];
        for (slot, v) in out.iter_mut().zip(face) {
            if let Some(&row) = self.rows.get(&(chart, v)) {
                *slot = row;
                continue;
            }
            let (src, weights) = transfer(v)?;
            if src.iter().any(|&i| self.a.vertex(i).0 != part) {
                return Err(conflict("attribute transfer would cross a material seam"));
            }
            let source = src.map(|id| id - r.first_vertex);
            *slot = if v < self.a.g.points.len() {
                source[0]
            } else {
                let index = v - self.a.g.points.len();
                let row = r.vertex_count + plan.added.len();
                self.copies[part].push(index);
                plan.added
                    .push((self.patch.added[index].0, source, weights));
                row
            };
            self.rows.insert((chart, v), *slot);
        }
        self.owners.push((part, out));
        plan.triangles.push(out);
        Ok(())
    }

    // A rectangular hole has a unique ruled continuation if both opposite
    // sides agree cell by cell and neither transverse edge contradicts it.
    fn grid(&mut self, d: &Disk<'_>, sides: &[Side], width: usize) -> Result<()> {
        let n = sides.len();
        let height = n / 2 - width;
        let across = |i: usize| (sides[i], sides[2 * width + height - 1 - i]);
        let up = |i: usize| (sides[n - 1 - i], sides[width + i]);
        let aligned = |x: usize,
                       y: usize,
                       along: &dyn Fn(usize) -> (Side, Side),
                       other: &dyn Fn(usize) -> (Side, Side)| {
            (0..x).all(|i| along(i).0.part == along(i).1.part)
                && (0..y).all(|i| {
                    other(i).0.part == along(0).0.part && other(i).1.part == along(x - 1).0.part
                })
        };
        let vertical = aligned(width, height, &across, &up);
        if !vertical && !aligned(height, width, &up, &across) {
            return Err(conflict(
                "opposite sides do not determine a unique grid material partition",
            ));
        }
        let rim = rim_rows(d, sides)?;
        let first = self.a.g.points.len();
        for (i, &face) in self.patch.faces.iter().enumerate() {
            let (x, y) = (i / 2 % width, i / 2 / width);
            let part = if vertical { across(x) } else { up(y) }.0.part;
            self.face(part, part, face, |v| {
                if v < first {
                    return rim_row(&rim, part, v);
                }
                let (u, t) = ((v - first) % (width - 1) + 1, (v - first) / (width - 1) + 1);
                let (i, j, f) = if vertical {
                    (u, 2 * width + height - u, num(t) / num(height))
                } else {
                    (n - t, width + t, num(u) / num(width))
                };
                let a = rim_row(&rim, part, d.ids[i])?.0[0];
                let b = rim_row(&rim, part, d.ids[j])?.0[0];
                Ok(([a, b, a], [ONE - f, f, ZERO]))
            })?;
        }
        Ok(())
    }

    // The rolling solver preserves the radial cuts. Every triangle is in one
    // sector between consecutive spokes; no centroid voting or key tie-breaks.
    fn sectors(&mut self, d: &Disk<'_>, sides: &[Side]) -> Result<()> {
        let n = sides.len();
        let first = self.a.g.points.len();
        let pole = first + self.patch.added.len() - 1;
        let layers = (pole - first) / n + 1;
        let hole = d.remove.is_empty();
        // Disjoint arcs of the same binding are not evidence that their UV,
        // hard-normal or skin rows can be blended. Walk actual source indices
        // through the wraparound and give each continuous fan its own pole.
        let starts = |i: usize| {
            let prev = sides[(i + n - 1) % n];
            let current = sides[i];
            prev.b != current.a || (!hole && prev.tip != current.tip)
        };
        let start = (0..n).find(|&i| starts(i)).unwrap_or(0);
        let mut charts = vec![start; n];
        let mut centers = BTreeMap::new();
        let mut offset = 0;
        while offset < n {
            let begin = offset;
            let chart = (start + begin) % n;
            loop {
                charts[(start + offset) % n] = chart;
                offset += 1;
                if offset == n || starts((start + offset) % n) {
                    break;
                }
            }
            let side = sides[chart];
            let center = if hole {
                // A convex transfer on this arc only. A collinear UV arc
                // cannot define an interior area; Plan::apply rejects it.
                let end = sides[(start + offset - 1) % n].b;
                let other = if side.a == end {
                    sides[(chart + n / 2) % n].a
                } else {
                    end
                };
                ([side.a, side.a, other], [MID, ZERO, MID])
            } else {
                ([side.tip; 3], [ONE, ZERO, ZERO])
            };
            centers.insert(chart, center);
        }
        let split = self.patch.faces.len() - n;
        for (i, &face) in self.patch.faces.iter().enumerate() {
            let sector = if i < split { i / 2 % n } else { i - split };
            let side = sides[sector];
            let chart = charts[sector];
            self.face(side.part, chart, face, |v| {
                if v < first {
                    let row = if v == d.ids[sector] { side.a } else { side.b };
                    return Ok(([row; 3], [ONE, ZERO, ZERO]));
                }
                let center = centers[&chart];
                if v == pole {
                    return Ok(center);
                }
                let row = if (v - first) % n == sector {
                    side.a
                } else {
                    side.b
                };
                let t = num((v - first) / n + 1) / num(layers);
                if !d.remove.is_empty() {
                    return Ok(([row, side.tip, row], [ONE - t, t, ZERO]));
                }
                // Use a common edge midpoint as the chart's pole, so every
                // intermediate row stays a three-source barycentric sample.
                Ok((
                    [row, center.0[0], center.0[2]],
                    [ONE - t, t * MID, t - t * MID],
                ))
            })?;
        }
        Ok(())
    }
}

fn rim_rows(d: &Disk<'_>, sides: &[Side]) -> Result<BTreeMap<(usize, usize), usize>> {
    let mut rows = BTreeMap::new();
    for (i, s) in sides.iter().enumerate() {
        for (v, row) in [(d.ids[i], s.a), (d.ids[(i + 1) % sides.len()], s.b)] {
            if rows.insert((s.part, v), row).is_some_and(|old| old != row) {
                return Err(
                    conflict("multiple source charts for one primitive on the corner rim")
                        .details(json!({"vertex":v})),
                );
            }
        }
    }
    Ok(rows)
}
fn rim_row(rows: &BTreeMap<(usize, usize), usize>, part: usize, v: usize) -> Result<Source> {
    let &row = rows
        .get(&(part, v))
        .ok_or_else(|| conflict("corner would invent a boundary attribute row"))?;
    Ok(([row; 3], [ONE, ZERO, ZERO]))
}

// Material domains must agree as oriented polygons, including holes. Cancel
// internal edges, then ignore only exact collinear subdivisions. A triangle
// connecting three points of a concave chart can otherwise cut off a lobe or
// swallow a completely enclosed island without any of its corners noticing.
fn contours(triangles: impl Iterator<Item = [V2; 3]>) -> Result<BTreeSet<(V2, V2)>> {
    let mut rim = BTreeSet::new();
    for tri in triangles {
        if determinant(tri[0], tri[1], tri[2]) <= bnum::types::I1024::default() {
            return Err(conflict("projected corner triangle is folded or collapsed"));
        }
        for (i, j) in edges([0, 1, 2]) {
            let (a, b) = (tri[i], tri[j]);
            if !rim.remove(&(b, a)) && !rim.insert((a, b)) {
                return Err(conflict(
                    "overlapping oriented edges in source or target material domain",
                ));
            }
        }
    }
    let mut links = BTreeMap::new();
    for (a, b) in rim {
        if links.insert(a, b).is_some() {
            return Err(conflict("branched material contour in projected disk"));
        }
    }
    let mut out = BTreeSet::new();
    while let Some((start, mut p)) = links.pop_first() {
        let mut points = vec![start];
        while p != start {
            points.push(p);
            p = links
                .remove(&p)
                .ok_or_else(|| conflict("open material contour in projected disk"))?;
        }
        let n = points.len();
        let mut corners = vec![];
        for i in 0..n {
            let (a, b, c) = (points[(i + n - 1) % n], points[i], points[(i + 1) % n]);
            if determinant(a, b, c) != bnum::types::I1024::default() {
                corners.push(b);
            } else if !(a < b && b < c || a > b && b > c) {
                return Err(conflict("reversing material seam in projected disk"));
            }
        }
        if corners.len() < 3 {
            return Err(conflict("collapsed material contour in projected disk"));
        }
        for i in 0..corners.len() {
            out.insert((corners[i], corners[(i + 1) % corners.len()]));
        }
    }
    Ok(out)
}

#[test]
fn fillet_corner_partition_rejects_concave_shortcut() {
    let (a, b, c, d) = (V2::ZERO, V2::X, V2::X + V2::Y, V2::Y);
    let notch = V2::new(MID, MID);
    let domain = |faces: Vec<[V2; 3]>| contours(faces.into_iter()).unwrap();
    let source = domain(vec![[a, b, notch], [b, c, notch], [d, a, notch]]);
    let midpoint = V2::X * MID;
    let split = domain(vec![
        [a, midpoint, notch],
        [midpoint, b, notch],
        [b, c, notch],
        [d, a, notch],
    ]);
    assert_eq!(source, split);
    assert_ne!(source, domain(vec![[a, b, c], [a, c, d]]));
}

impl Partition<'_> {
    fn conforming(&self, d: &Disk<'_>) -> Result<()> {
        let g = &self.a.g;
        let u = d.axis.any_orthonormal_vector();
        let v = d.axis.cross(u);
        let origin = g.points[d.ids[0]];
        let uv = |p: V3| V2::new((p - origin).dot(u), (p - origin).dot(v));
        for (r, plan) in self.a.ranges.iter().zip(&self.plans) {
            let source = contours(
                plan.remove
                    .iter()
                    .map(|&i| g.faces[r.first_face + i].map(|j| uv(g.points[j]))),
            );
            let target = contours(plan.triangles.iter().map(|tri| {
                tri.map(|j| {
                    uv(if j < r.vertex_count {
                        g.points[r.first_vertex + j]
                    } else {
                        plan.added[j - r.vertex_count].0
                    })
                })
            }));
            let context = |e: Error| {
                conflict("invalid material contour").details(json!({"key":r.key,"error":e}))
            };
            let before = source.map_err(context)?;
            let after = target.map_err(context)?;
            if before != after {
                let edge = before
                    .symmetric_difference(&after)
                    .next()
                    .map(|(a, b)| [a.to_array(), b.to_array()]);
                return Err(conflict("corner tessellation does not preserve the projected material boundary")
                    .details(json!({"key":r.key,"projected_edge_mm":edge,"source_edges":before.len(),"target_edges":after.len()})));
            }
        }
        Ok(())
    }
}

// A non-fan source disk supplies the complete atlas, including interior seams.
// Intersect the source domains of all three vertices. Crossing a chart without
// a conforming target edge is a conflict, not an invitation to vote by area.
impl Partition<'_> {
    fn atlas(&mut self, d: &Disk<'_>) -> Result<()> {
        let g = &self.a.g;
        let u = d.axis.any_orthonormal_vector();
        let v = d.axis.cross(u);
        let origin = g.points[d.ids[0]];
        let uv = |p: V3| V2::new((p - origin).dot(u), (p - origin).dot(v));
        let mut samples: Vec<_> = self
            .patch
            .added
            .iter()
            .enumerate()
            .map(|(i, s)| (uv(s.0), g.points.len() + i))
            .collect();
        samples.sort_unstable_by_key(|(p, i)| (p.x, *i));
        let mut domains = BTreeMap::<usize, BTreeMap<usize, Source>>::new();
        let rim: BTreeMap<_, _> = d.ids.iter().map(|&i| (g.points[i], i)).collect();
        for &f in &d.remove {
            let part = self.a.face(f).0;
            let tri = g.faces[f];
            for &row in &tri {
                if let Some(&id) = rim.get(&g.points[row]) {
                    let old = domains
                        .entry(id)
                        .or_default()
                        .insert(part, ([row; 3], [ONE, ZERO, ZERO]));
                    if old.is_some_and(|(s, _)| s[0] != row) {
                        return Err(conflict("split source rows at projected rim"));
                    }
                }
            }
            let [a, b, c] = tri.map(|i| uv(g.points[i]));
            let det = (b - a).perp_dot(c - a);
            if !det.is_finite() || det <= ZERO {
                return Err(conflict("source corner atlas folds in the disk frame")
                    .details(json!({"face":f})));
            }
            let low = a.min(b).min(c);
            let high = a.max(b).max(c);
            let start = samples.partition_point(|(p, _)| p.x < low.x);
            for &(p, id) in samples[start..].iter().take_while(|(p, _)| p.x <= high.x) {
                if p.y < low.y || p.y > high.y {
                    continue;
                }
                let area = [
                    (b - p).perp_dot(c - p),
                    (c - p).perp_dot(a - p),
                    (a - p).perp_dot(b - p),
                ];
                if area.iter().any(|&x| x < ZERO) {
                    continue;
                }
                let mut w = area.map(|x| x / det);
                let largest = if w[0] >= w[1] && w[0] >= w[2] {
                    0
                } else if w[1] >= w[2] {
                    1
                } else {
                    2
                };
                w[largest] = ONE - w[(largest + 1) % 3] - w[(largest + 2) % 3];
                if w.iter().any(|&x| !x.is_finite() || x < ZERO) {
                    return Err(conflict("unrepresentable corner atlas weights"));
                }
                let old = domains.entry(id).or_default().insert(part, (tri, w));
                if let Some((prior, weights)) = old
                    && prior
                        .into_iter()
                        .zip(weights)
                        .any(|(i, t)| t > ZERO && !tri.contains(&i))
                {
                    return Err(conflict("non-unique source chart at projected sample")
                        .details(json!({"face":f,"sample":id})));
                }
            }
        }
        for &face in &self.patch.faces {
            let mut owners = domains
                .get(&face[0])
                .into_iter()
                .flat_map(|m| m.keys())
                .filter(|&part| {
                    face[1..]
                        .iter()
                        .all(|v| domains.get(v).is_some_and(|m| m.contains_key(part)))
                });
            let Some(&part) = owners.next().filter(|_| owners.next().is_none()) else {
                return Err(conflict("target triangle does not lie in one source chart")
                    .details(json!({"vertices":face})));
            };
            self.face(part, part, face, |id| Ok(domains[&id][&part]))?;
        }
        Ok(())
    }
}

pub(super) fn blend<'a>(
    session: &mut Session,
    a: &Assembly,
    regions: &mut [Region],
    bands: &[Band],
    c: &'a Value,
) -> Result<Output<'a>> {
    let (mut opt, grid) = corner::parse(c)?;
    let mut welded = weld(&a.g, &mut opt.boundary)?;
    let d = corner::disk(&welded, bands, &opt, grid)?;
    let sides = sides(a, &welded, &d)?;
    let hole = d.remove.is_empty();
    let fan = !grid
        && (hole
            || (d.remove.len() == sides.len()
                && sides
                    .iter()
                    .all(|s| a.g.points[s.tip] == a.g.points[sides[0].tip])));
    opt.preserve_spokes = fan;
    opt.partitioned = true;
    let solution = corner::solve(&welded, &d, bands, &opt)?;
    let mode = solution.mode(c)?;
    let mut split = Partition {
        a,
        patch: solution.seed.as_ref().unwrap_or(&solution.patch),
        owners: Vec::new(),
        plans: a.ranges.iter().map(|_| Plan::default()).collect(),
        copies: vec![vec![]; a.ranges.len()],
        rows: BTreeMap::new(),
    };
    for &id in &d.remove {
        let (p, f) = a.face(id);
        split.plans[p].remove.insert(f);
    }
    let method = if grid && hole {
        split.grid(&d, &sides, opt.boundary_width.unwrap_or(d.ids.len() / 4))?;
        "opposite_rim"
    } else if fan {
        split.sectors(&d, &sides)?;
        if hole { "radial_rim" } else { "source_fan" }
    } else {
        split.atlas(&d)?;
        split.conforming(&d)?;
        "source_triangles"
    };
    let neighbours = split.refine(&welded, &d, &solution)?;
    let Partition {
        mut plans, copies, ..
    } = split;
    for (r, plan) in a.ranges.iter().zip(&plans) {
        if !plan.remove.is_empty() && plan.triangles.is_empty() {
            return Err(conflict("unresolved interior material would disappear")
                .details(json!({"key":r.key})));
        }
    }
    let edits = a.apply_plans(session, regions, &mut plans)?;
    let next = Assembly::read(&session.current, a.ranges.iter().map(|r| r.key))?;
    let first = welded.points.len();
    let n = solution.patch.added.len();
    welded.points.resize(first + n, V3::ZERO);
    let mut assigned = vec![false; n];
    let mut charts = vec![];
    let mut partition = vec![];
    let mut total = 0;
    for (p, r) in next.ranges.iter().enumerate() {
        let start = a.ranges[p].vertex_count;
        for (j, &sample) in copies[p].iter().enumerate() {
            let point = next.g.points[r.first_vertex + start + j];
            if assigned[sample] && welded.points[first + sample] != point {
                return Err(conflict("stored copies of a corner sample diverge")
                    .details(json!({"key":r.key,"sample":sample})));
            }
            assigned[sample] = true;
            welded.points[first + sample] = point;
        }
        charts.push(solution.chart(&d, start..r.vertex_count, edits[p].0.iter().copied()));
        if !edits[p].0.is_empty() {
            total += copies[p].len();
            partition.push(json!({"key":r.key,"added_vertices":copies[p].len(),"added_faces":edits[p].0.len(),"replaced_faces":plans[p].remove.len()}));
        }
    }
    let mut action = solution.measure(&welded, &d, &opt, grid, bands)?;
    if next.seam_gap > ZERO {
        let conservative = scalar(&action["chord_error_mm"])? + next.seam_gap;
        if let Some(t) = c.get("chord_tolerance_mm")
            && conservative > scalar(t)?
        {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "stored cross-node chord exceeds tolerance",
            )
            .details(
                json!({"chord_mm":conservative,"seam_gap_mm":next.seam_gap,"chord_tolerance_mm":t}),
            ));
        }
        action["chord_error_mm"] = json!(conservative);
    }
    action["retriangulated_neighbours"] = json!(neighbours.len());
    action["material_partition"] =
        json!({"method":method,"primitives":partition,"seam_copies":total-n,"geometric_samples":n});
    action["added_vertices"] = json!(total);
    // Visualization references the retained incident band, not the new disk:
    // new rows in earlier bindings shift all subsequent global indices.
    let mut band = bands[0].clone();
    for s in &mut band.sections {
        for id in &mut s.ids {
            let (p, v) = a.vertex(*id);
            *id = next.ranges[p].first_vertex + v;
        }
    }
    for set in std::iter::once(&mut band.faces).chain(&mut band.supports) {
        for id in std::mem::take(set) {
            let (p, f) = a.face(id);
            let start = next.ranges[p].first_face;
            if let Some(indices) = neighbours.get(&id) {
                set.extend(edits[p].0[indices.clone()].iter().map(|&j| start + j));
            } else {
                set.insert(start + edits[p].1.get(&f).copied().unwrap_or(f));
            }
        }
    }
    Ok(Output {
        next,
        band,
        charts,
        action,
        mode,
    })
}
