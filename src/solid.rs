//! Free-form differences use closed solids on the fixed grid. The intersection loops
//! must open exactly the surfaces named by the author, including repeats.
//! Keep the corner attributes of both operands, reversing the tool normals.
use crate::fixed::{q as num, *};
use crate::{
    assembly::{Anchor, Anchors},
    contact::Solid,
    cut::{Machining, check_feature_id},
    error::{Error, Result},
    mesh::{Mesh, Shape},
};

use crate::csg::{FaceSource, Manifold, OpType, compute_boolean_with_sources};
use serde::Deserialize;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Difference {
    id: String,
    datum: String,
    offset: V3,
    #[serde(default)]
    rotate_deg: V3,
    tool: Shape,
    opens: Vec<String>,
    min_wall: Q,
}

pub fn prepare(anchors: &mut Anchors, ops: &[Difference]) -> Result<Vec<Mesh>> {
    let mut tools = Vec::new();
    for op in ops {
        check_feature_id(&op.id)?;
        let a = anchors
            .get(&op.datum)
            .ok_or_else(|| op.fail("missing_anchor", format!("unknown datum '{}'", op.datum)))?;
        if !op.offset.is_finite()
            || !op.rotate_deg.is_finite()
            || !op.min_wall.is_finite()
            || op.min_wall < ZERO
            || op.opens.is_empty()
        {
            return Err(op.fail(
                "invalid_cut",
                "a solid requires a finite frame, nonnegative wall and declared openings",
            ));
        }
        let transform = a.frame(crate::fixed::V3::splat(crate::fixed::ONE))
            * crate::fixed::Affine::placement(op.offset, op.rotate_deg);
        let mut mesh = op.tool.build().map_err(|e| op.fail(e.code, e.message))?;
        mesh.project_charts(&op.tool);
        let mut lo = Q::MAX;
        let mut hi = -Q::MAX;
        for p in &mut mesh.positions {
            lo = lo.min(p.y);
            hi = hi.max(p.y);
            *p = transform.transform_point3(*p);
        }

        for t in &mut mesh.triangles {
            t.normals = t
                .normals
                .map(|n| transform.transform_vector3(n).normalize());
        }
        mesh.inspect(
            crate::fixed::Affine::IDENTITY,
            crate::fixed::Matrix3::IDENTITY,
        )
        .map_err(|e| op.fail(e.code, e.message))?;
        for (suffix, y, n) in [
            ("center", (lo + hi) * MID, ONE),
            ("tool_top", hi, ONE),
            ("tool_bottom", lo, -ONE),
        ] {
            let key = format!("{}.{suffix}", op.id);
            let anchor = Anchor {
                origin: transform.transform_point3(V3::Y * y),
                normal: transform.transform_vector3(V3::Y * n).normalize(),
                tangent: transform.transform_vector3(V3::X).normalize(),
            };
            if anchors.insert(key.clone(), anchor).is_some() {
                return Err(op.fail("duplicate_anchor", key));
            }
        }
        tools.push(mesh);
    }
    Ok(tools)
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Union,
    Difference,
    Intersection,
}

pub fn combine(op: Operation, left: &Shape, right: &Shape, delta: V3, angles: V3) -> Result<Mesh> {
    let _perf = crate::perf::span("boolean_ns");
    if !delta.is_finite() || !angles.is_finite() {
        return Err(Error::new(
            "invalid_operand",
            "expected finite tool placement",
        ));
    }
    let transform = Affine::placement(delta, angles);
    let mut a = left.build()?;
    let mut b = right.build()?;
    a.project_charts(left);
    b.project_charts(right);
    for p in &mut b.positions {
        *p = transform.transform_point3(*p)
    }
    for t in &mut b.triangles {
        t.normals = t.normals.map(|n| transform.transform_vector3(n))
    }
    let input = |m: &Mesh| manifold(m).map_err(|e| Error::new("invalid_operand", e));
    let mode = match op {
        Operation::Union => OpType::Add,
        Operation::Difference => OpType::Subtract,
        Operation::Intersection => OpType::Intersect,
    };
    let (ma, mb) = (input(&a)?, input(&b)?);
    let empty = || Error::new("empty_boolean", "no remaining volume");
    // Exact separating axes: a face/edge/point touch cannot remove volume.
    // Do not let a scale-dependent kernel tolerance turn a small gap into a cut.
    let bounds = |m: &Mesh| crate::scene::Bounds::from_points(m.positions.iter().copied());
    let (ba, bb) = (bounds(&a), bounds(&b));
    let separated = (0..3).any(|i| ba.max[i] <= bb.min[i] || bb.max[i] <= ba.min[i]);
    let identical = a.positions == b.positions
        && a.triangles
            .iter()
            .map(|t| t.indices)
            .eq(b.triangles.iter().map(|t| t.indices));
    if identical && mode == OpType::Subtract || separated && mode == OpType::Intersect {
        return Err(empty());
    }
    if identical || separated && mode == OpType::Subtract {
        a.inspect(Affine::IDENTITY, Matrix3::IDENTITY)?;
        return Ok(a);
    }
    let (out, sources) = compute_boolean_with_sources(&ma, &mb, mode).map_err(|e| match e {
        crate::csg::BooleanError::Empty => empty(),
        _ => Error::new("boolean_failed", e.to_string()),
    })?;
    let faces = sources
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| Error::new("boolean_failed", "missing source triangle"))?;
    let result = transfer(&a, &b, &out, &faces, 0, matches!(op, Operation::Difference));
    result.inspect(
        crate::fixed::Affine::IDENTITY,
        crate::fixed::Matrix3::IDENTITY,
    )?;
    Ok(result)
}

fn manifold(mesh: &Mesh) -> std::result::Result<Manifold, String> {
    let points: Vec<_> = mesh.positions.iter().flat_map(|p| p.to_array()).collect();
    let indices: Vec<_> = mesh
        .triangles
        .iter()
        .flat_map(|f| f.indices.map(|i| i as usize))
        .collect();
    let body = Manifold::new(&points, &indices)?;
    if body.nv != mesh.positions.len() || body.nf != mesh.triangles.len() {
        return Err("Boolean input contains collapsed vertices or triangles".into());
    }
    Ok(body)
}

// Project onto the largest exact signed area. Squaring the cross product in
// Q can underflow on tiny features, or overflow on large coplanar faces.
struct Projection {
    axes: [usize; 2],
    corners: [V2; 3],
    area: bnum::types::I1024,
}
impl Projection {
    fn new(points: [V3; 3]) -> Self {
        [[0, 1], [1, 2], [2, 0]]
            .map(|[i, j]| {
                let corners = points.map(|p| V2::new(p[i], p[j]));
                let [a, b, c] = corners;
                Self {
                    axes: [i, j],
                    corners,
                    area: determinant(a, b, c),
                }
            })
            .into_iter()
            .max_by_key(|p| p.area.abs())
            .unwrap()
    }
    fn weights(&self, p: V3) -> [Q; 3] {
        use bnum::{
            cast::As,
            types::{I256, I1024},
        };
        let [i, j] = self.axes;
        let d = V2::new(p[i], p[j]);
        let [a, b, c] = self.corners;
        let ratio = |n: I1024| {
            let den = self.area.abs();
            let value = ((n.abs() << 128u32) + (den >> 1u32)) / den;
            let raw = value.as_::<I256>();
            if raw.as_::<I1024>() != value {
                return INVALID;
            }
            if n.is_negative() != self.area.is_negative() {
                -Q(raw)
            } else {
                Q(raw)
            }
        };
        let u = ratio(determinant(a, d, c));
        let v = ratio(determinant(a, b, d));
        [ONE - u - v, u, v]
    }
}

// Reproject a split corner onto its original plane. Coplanar simplification
// may span the old diagonal. Planar charts are affine across that diagonal.
fn transfer(
    stock: &Mesh,
    tool: &Mesh,
    out: &Manifold,
    sources: &[FaceSource],
    feature: u32,
    reverse_right: bool,
) -> Mesh {
    let mut mesh = Mesh::default();
    let offset = 1 + stock.charts.iter().map(|c| c.0).max().unwrap();
    mesh.positions = out.ps.clone();
    let mut coordinates = BTreeMap::<(u32, usize), Vec<V2>>::new();
    for (s, hs) in sources.iter().zip(out.hs.as_chunks::<3>().0) {
        let cut = s.operand == 1;
        let source = if cut { tool } else { stock };
        let face = &source.triangles[s.triangle];
        let (island, chart) = source.charts[s.triangle];
        let key = island + if cut { offset } else { 0 };
        let ids = [hs[0].tail, hs[1].tail, hs[2].tail];
        // Match endpoints in the Boolean kernel's input lattice before
        // interpolation. An original corner must keep its exact chart value,
        // including at the origin where relative proximity cannot weld it.
        let corners = face.indices.map(|i| source.positions[i as usize]);
        let projection = std::cell::OnceCell::new();
        let weights = ids.map(|i| {
            let p = mesh.positions[i];
            if let Some(k) = corners.iter().position(|&v| v == p) {
                return V3::AXES[k].to_array();
            }
            projection
                .get_or_init(|| Projection::new(corners))
                .weights(p)
        });
        let normals = weights.map(|w| {
            let [a, b, c] = face.normals.map(V3::from);
            (a * w[0] + b * w[1] + c * w[2]).normalize()
                * if cut && reverse_right { -ONE } else { ONE }
        });
        let uv = std::array::from_fn(|k| {
            let [a, b, c] = chart.map(V2::from);
            let [w, u, v] = weights[k];
            let q = a * w + b * u + c * v;
            let points = coordinates.entry((key, ids[k])).or_default();
            if let Some(&p) = points
                .iter()
                .find(|p| p.distance(q) < num(8) * (ONE / num(1 << 23)) * q.length())
            {
                p
            } else {
                points.push(q);
                q
            }
        });
        mesh.mapped(ids.map(|i| i as u32), normals, key, uv);
        let t = mesh.triangles.last_mut().unwrap();
        t.feature = if cut { feature } else { face.feature };
        t.panel = face.panel;
        t.machined = face.machined;
    }
    mesh
}

fn curvature(mesh: &Mesh, i: usize) -> Q {
    let t = &mesh.triangles[i];
    let mut k = ZERO;
    for j in 0..3 {
        let l = (j + 1) % 3;
        let d = mesh.positions[t.indices[l] as usize] - mesh.positions[t.indices[j] as usize];
        let v = (t.normals[l] - t.normals[j]).dot(d) / d.length_squared();
        if v.abs() > k.abs() {
            k = v;
        }
    }
    k
}

// Grow only the continuous supporting surface of a mouth. A floor, an
// opposite wall or a change in fillet radius remains a thickness obstacle.
fn landing(
    mesh: &Mesh,
    body: &Manifold,
    first: usize,
    feature: u32,
    refs: &[FaceSource],
    stock: &Mesh,
    region: &mut [usize],
) {
    let mut stack = vec![first];
    while let Some(i) = stack.pop() {
        if region[i] != usize::MAX {
            continue;
        }
        region[i] = first;
        let a = &mesh.triangles[i];
        let u = curvature(stock, refs[i].triangle);
        for k in 0..3 {
            let pair = body.hs[3 * i + k].pair;
            let j = pair / 3;
            let b = &mesh.triangles[j];
            if b.feature == feature || b.feature != a.feature || region[j] != usize::MAX {
                continue;
            }
            // Loft shoulders have variable curvature. Preserve the actual
            // profile boundaries, including the adjacent corner fillets.
            let same_surface = if a.panel != 0 || b.panel != 0 {
                a.panel == b.panel
            } else {
                let v = curvature(stock, refs[j].triangle);
                (u - v).abs()
                    <= (num(8) / num(100)) * u.abs().max(v.abs()) + (num(1) / num(10000u128))
            };
            if same_surface
                && a.normals[k].dot(b.normals[(pair + 1) % 3]) > (num(99999) / num(100000))
                && a.normals[(k + 1) % 3].dot(b.normals[pair % 3]) > (num(99999) / num(100000))
            {
                stack.push(j);
            }
        }
    }
}
impl Difference {
    fn fail(&self, code: &'static str, msg: impl AsRef<str>) -> Error {
        Error::new(code, format!("subtract '{}': {}", self.id, msg.as_ref()))
            .details(json!({"feature":self.id}))
    }

    pub fn apply(
        &self,
        stock: &mut Mesh,
        shape: &Shape,
        tool: Mesh,
        world: Affine,
        audit: &mut Machining,
        limit: crate::fixed::Q,
    ) -> Result<()> {
        stock.project_charts(shape);
        let mut names = vec!["stock"];
        if let Some(records) = audit.report["features"].as_array() {
            names.extend(records.iter().map(|s| s["id"].as_str().unwrap()));
        }
        let id = names.len() as u32;
        for surface in &self.opens {
            if !names.contains(&surface.as_str()) {
                return Err(self.fail("missing_feature", format!("unknown opening '{surface}'")));
            }
        }

        let make = |m: &Mesh| manifold(m).map_err(|e| self.fail("invalid_operand", e));
        let (out, source) =
            compute_boolean_with_sources(&make(stock)?, &make(&tool)?, OpType::Subtract)
                .map_err(|e| self.fail("boolean_failed", e.to_string()))?;
        let sources = source
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| self.fail("boolean_failed", "no source for output triangle"))?;
        let mut ring = BTreeMap::new();
        let mut loops = Vec::new();
        for (k, h) in out.hs.iter().enumerate() {
            let a = sources[k / 3];
            if a.operand == 0 && sources[h.pair / 3].operand == 1 {
                let owner = stock.triangles[a.triangle].feature as usize;
                if ring.insert(h.tail, (h.head, names[owner], k / 3)).is_some() {
                    return Err(self.fail("boolean_failed", "intersection branches at a vertex"));
                }
            }
        }
        let mut opened = Vec::new();
        while let Some((a, (mut p, label, first))) = ring.pop_first() {
            let mut rim = vec![first];
            while a != p {
                let (next, s, face) = ring
                    .remove(&p)
                    .ok_or_else(|| self.fail("boolean_failed", "open seam"))?;
                if s != label {
                    return Err(self.fail(
                        "wall_breakthrough",
                        format!("intersection straddles '{s}' and '{label}'"),
                    ));
                }
                rim.push(face);
                p = next;
            }
            loops.push((label, rim));
            opened.push(label);
        }
        let mut required: Vec<_> = self.opens.iter().map(String::as_str).collect();
        required.sort();
        opened.sort();
        if required != opened {
            return Err(self
                .fail(
                    "wall_breakthrough",
                    format!("expected {required:?}, actual {opened:?}"),
                )
                .details(json!({"feature":self.id,"expected":required,"opened":opened})));
        }
        let mut mesh = transfer(stock, &tool, &out, &sources, id, true);
        let mut seen = BTreeSet::new();
        let mut stack = vec![0];
        while let Some(i) = stack.pop() {
            if seen.insert(i) {
                stack.extend((0..3).map(|j| out.hs[i * 3 + j].pair / 3));
            }
        }
        if seen.len() != mesh.triangles.len() {
            return Err(self.fail("split_stock", "subtraction splits the solid"));
        }
        let mut planes: Vec<_> = sources
            .iter()
            .map(|s| {
                let m = if s.operand == 0 { &*stock } else { &tool };
                let [a, b, c] = m.triangles[s.triangle]
                    .indices
                    .map(|i| m.positions[i as usize]);
                (b - a).cross(c - a).normalize()
                    * if s.operand == 0 {
                        crate::fixed::ONE
                    } else {
                        -crate::fixed::ONE
                    }
            })
            .collect();
        // One loop can cut both the intended top and an unintended
        // side while still carrying the same "stock" label throughout.
        let mut region = vec![usize::MAX; mesh.triangles.len()];
        for (label, rim) in loops {
            let first = rim[0];
            if region[first] == usize::MAX {
                landing(&mesh, &out, first, id, &sources, stock, &mut region);
            }
            if let Some(&face) = rim.iter().find(|&&i| region[i] != region[first]) {
                return Err(self
                    .fail(
                        "wall_breakthrough",
                        format!("opening on '{label}' crosses a surface boundary at face {face}"),
                    )
                    .details(json!({"feature":self.id,"surface":label,"face":face})));
            }
        }
        let mut exclude = region
            .iter()
            .enumerate()
            .filter_map(|(i, &v)| (v != usize::MAX).then_some(i))
            .collect();
        let eps = crate::condition::precision(&mesh);
        let merged = crate::condition::canonicalize(&mut mesh, id, &mut planes, &mut exclude, eps)
            .map_err(|e| self.fail(e.code, e.message))?;
        let splits = crate::condition::refine(&mut mesh, &planes, &mut exclude, world, limit)
            .map_err(|e| self.fail(e.code, e.message))?;
        let vertices: Vec<_> = mesh
            .positions
            .iter()
            .map(|&p| world.transform_point3(p))
            .collect();
        let parity = world.basis.determinant().signum();
        let patch = Solid::surface(
            &vertices,
            mesh.triangles
                .iter()
                .enumerate()
                .filter(|(_, t)| t.feature == id),
            parity,
        );
        let mut groups = BTreeMap::<u32, Vec<usize>>::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            if t.feature != id && !exclude.contains(&i) {
                groups.entry(t.feature).or_default().push(i);
            }
        }
        let mut min = Q::MAX;
        let mut against = 0;
        let mut update = Vec::new();
        for (j, indices) in groups {
            let wall = Solid::surface(
                &vertices,
                indices.into_iter().map(|i| (i, &mesh.triangles[i])),
                parity,
            );
            let d = patch.separation(&wall, Q::MAX);
            let mut required = self.min_wall;
            if j > 0 {
                let (required_wall, measured) = audit.walls[j as usize - 1];
                required = required.max(required_wall);
                if measured > d {
                    update.push((j as usize - 1, d));
                }
            }
            if d <= ZERO || d < required {
                let other = names[j as usize];
                return Err(self.fail("thin_wall",format!("{d} m to '{other}', required {required} m"))
                    .details(json!({"feature":self.id,"against":other,"remaining_wall":d,"min_wall":required})));
            }
            if d < min {
                min = d;
                against = j as usize;
            }
        }
        if !min.is_finite() || min == Q::MAX {
            return Err(self.fail("invalid_cut", "no remaining wall to measure"));
        }
        let feature = json!({"id":self.id,"tool":"solid","opens":opened,"remaining_wall":min,"against":names[against],"min_wall":self.min_wall});
        if audit.report.is_null() {
            audit.report = json!({"minimum_wall":min,"features":[]});
        }
        audit.walls.push((self.min_wall, min));
        audit.report["minimum_wall"] = json!(audit.walls.iter().map(|&(_, d)| d).min().unwrap());
        let records = audit.report["features"].as_array_mut().unwrap();
        for (i, d) in update {
            audit.walls[i].1 = d;
            records[i]["remaining_wall"] = json!(d);
            records[i]["against"] = json!(self.id);
        }
        let mut feature = feature;
        feature["coalesced_intersections"] = json!(merged);
        feature["edge_splits"] = json!(splits);
        records.push(feature);
        *stock = mesh;
        Ok(())
    }
}
