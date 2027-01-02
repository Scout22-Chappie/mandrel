//! Clamped rational splines, normal offsets and Bernstein lattice edits.
//! All control points and tolerances are expressed in part coordinates.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    stock::Surface,
};

use serde::Deserialize;
use std::borrow::Cow;

pub fn cubic() -> usize {
    3
}

// Keep knots in the author's parameterization. Splitting starts at *every*
// distinct knot, including repeated knots between joined Bézier pieces.
pub struct Axis<'a> {
    knots: Cow<'a, [Q]>,
    degree: usize,
}

pub struct Basis {
    first: usize,
    count: usize,
    terms: [(Q, Q); 8],
}

impl Basis {
    pub fn terms(&self) -> impl Iterator<Item = (usize, Q, Q)> + '_ {
        self.terms[..self.count]
            .iter()
            .enumerate()
            .map(|(j, &(b, d))| (self.first + j, b, d))
    }
}

impl<'a> Axis<'a> {
    pub fn new(n: usize, degree: usize, knots: Option<&'a [Q]>) -> Result<Self> {
        if !(1..=7).contains(&degree) || n <= degree || n > 64 {
            return Err(Error::new(
                "invalid_spline",
                "need degree 1..7 and degree+1..64 controls",
            ));
        }
        let Some(k) = knots else {
            let knots = (0..=n + degree)
                .map(|i| q(i.saturating_sub(degree).min(n - degree)))
                .collect::<Vec<_>>();
            return Ok(Self {
                knots: Cow::Owned(knots),
                degree,
            });
        };
        if k.len() != n + degree + 1
            || k.iter().any(|t| !t.is_finite())
            || k.windows(2).any(|p| p[0] > p[1])
            || k[0] != k[degree]
            || k[n] != k[n + degree]
            || !(k[n] - k[degree]).is_finite()
            || (1..n).any(|i| k[i] == k[i + degree])
        {
            return Err(Error::new(
                "invalid_knots",
                format!(
                    "expected {} nondecreasing knots, clamped ends, interior multiplicity <= {degree}",
                    n + degree + 1
                ),
            ));
        }
        Ok(Self {
            knots: Cow::Borrowed(k),
            degree,
        })
    }

    pub fn breaks(&self) -> Vec<Q> {
        let mut x = self.knots[self.degree..self.knots.len() - self.degree].to_vec();
        x.dedup();
        x
    }

    fn intervals(&self, samples: &[Q]) -> Result<Vec<[Basis; 3]>> {
        samples
            .windows(2)
            .map(|edge| Ok(probes(edge[0], edge[1])?.map(|t| self.basis(t))))
            .collect()
    }

    // Cox–de Boor, storing only the active support. Each lower-degree
    // function contributes to two neighbours; differentiate by lowering
    // degree, not by taking a chord across a potentially very short span.
    pub fn basis(&self, t: Q) -> Basis {
        let n = self.knots.len() - self.degree - 1;
        let span = self.knots[..n].partition_point(|&x| x <= t) - 1;
        let mut terms = [(ZERO, ZERO); 8];
        terms[0].0 = ONE;
        for p in 1..=self.degree {
            let mut carry = (ZERO, ZERO);
            for (j, term) in terms[..p].iter_mut().enumerate() {
                let i = span - p + j + 1;
                let width = self.knots[i + p] - self.knots[i];
                let right = term.0 * ((t - self.knots[i]) / width);
                let d = if p == self.degree {
                    q(p) * term.0 / width
                } else {
                    ZERO
                };
                *term = (carry.0 + (term.0 - right), carry.1 - d);
                carry = (right, d);
            }
            terms[p] = carry;
        }
        Basis {
            first: span - self.degree,
            count: self.degree + 1,
            terms,
        }
    }
}

pub fn probes(a: Q, b: Q) -> Result<[Q; 3]> {
    let d = (b - a) * MID;
    let ts = [a + d * MID, a + d, b - d * MID];
    if !(a < ts[0] && ts[0] < ts[1] && ts[1] < ts[2] && ts[2] < b) {
        return Err(Error::new(
            "precision_unverified",
            format!("indistinguishable spline probes in [{a},{b}]"),
        ));
    }
    Ok(ts)
}

pub fn split(samples: &mut Vec<Q>, i: usize, tolerance: Q) -> Result<()> {
    let a = samples[i];
    if samples.len() >= 513 {
        return Err(Error::new(
            "tessellation_limit",
            format!("tolerance {tolerance} exceeded near parameter {a} (513 samples per axis)"),
        ));
    }
    samples.insert(i + 1, a + (samples[i + 1] - a) * MID);
    Ok(())
}

pub fn exceeds(deviation: Q, tolerance: Q) -> Result<bool> {
    if !deviation.is_finite() {
        return Err(Error::new(
            "precision_unverified",
            "spline deviation overflow",
        ));
    }
    Ok(deviation > tolerance)
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
pub enum Thickness {
    Uniform(Q),
    Grid(Vec<Vec<Q>>),
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub control: Vec<Vec<V3>>,
    pub thickness: Thickness,
    pub tolerance: Q,
    #[serde(default = "cubic")]
    pub degree_u: usize,
    #[serde(default = "cubic")]
    pub degree_v: usize,
    pub knots_u: Option<Vec<Q>>,
    pub knots_v: Option<Vec<Q>>,
    pub weights: Option<Vec<Vec<Q>>>,
}

#[derive(Clone, Copy)]
struct Skin {
    outer: V3,
    inner: V3,
    normal: V3,
    thickness: Q,
}

impl Patch {
    fn deviates(&self, a: &Skin, b: &Skin, sample: impl Fn(usize) -> Result<Skin>) -> Result<bool> {
        for i in 0..3 {
            let f = q(i + 1) / q(4);
            let p = sample(i)?;
            if exceeds(p.outer.distance(a.outer.lerp(b.outer, f)), self.tolerance)?
                || exceeds(p.inner.distance(a.inner.lerp(b.inner, f)), self.tolerance)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn at(&self, u: &Basis, v: &Basis) -> Result<Skin> {
        // Project only after both tensor factors, including the thickness
        // numerator. Projecting intermediate rows changes rational surfaces.
        let (mut h, mut hu, mut hv) = (V4::ZERO, V4::ZERO, V4::ZERO);
        let mut depth = ZERO;
        for (j, b, db) in v.terms() {
            let (mut row, mut du) = (V4::ZERO, V4::ZERO);
            let mut z = ZERO;
            for (i, a, da) in u.terms() {
                let w = self.weights.as_ref().map_or(ONE, |weights| weights[j][i]);
                let p = self.control[j][i].extend(ONE);
                row += p * (w * a);
                du += p * (w * da);
                if let Thickness::Grid(grid) = &self.thickness {
                    z += grid[j][i] * (w * a);
                }
            }
            h += row * b;
            hu += du * b;
            hv += row * db;
            depth += z * b;
        }
        let outer = h.truncate() / h.w;
        let thickness = match self.thickness {
            Thickness::Uniform(t) => t,
            Thickness::Grid(_) => depth / h.w,
        };
        let tangent = |d: V4| (d.truncate() - outer * d.w) / h.w;
        let (du, dv) = (tangent(hu), tangent(hv));
        if h.w <= ZERO
            || !outer.is_finite()
            || !du.is_finite()
            || !dv.is_finite()
            || thickness <= ZERO
        {
            return Err(Error::new(
                "precision_unverified",
                "surface projection exceeds fixed-point range",
            ));
        }
        let normal = du
            .cross(dv)
            .try_normalize()
            .ok_or_else(|| Error::new("invalid_surface", "singular surface tangent plane"))?;
        let inner = outer - normal * thickness;
        if !inner.is_finite() || inner == outer {
            return Err(Error::new(
                "precision_unverified",
                "shell offset outside fixed-point resolution",
            ));
        }
        Ok(Skin {
            outer,
            inner,
            normal,
            thickness,
        })
    }

    pub fn build(&self) -> Result<Surface> {
        let h = self.control.len();
        let w = self.control.first().map_or(0, Vec::len);
        let u = Axis::new(w, self.degree_u, self.knots_u.as_deref())?;
        let v = Axis::new(h, self.degree_v, self.knots_v.as_deref())?;
        let valid = |grid: &[Vec<Q>]| {
            grid.len() == h
                && grid
                    .iter()
                    .all(|r| r.len() == w && r.iter().all(|&x| x > ZERO))
        };
        if self
            .control
            .iter()
            .any(|r| r.len() != w || r.iter().any(|p| !p.is_finite()))
            || self.tolerance <= ZERO
            || !match &self.thickness {
                Thickness::Uniform(t) => *t > ZERO,
                Thickness::Grid(grid) => valid(grid),
            }
        {
            return Err(Error::new(
                "invalid_surface",
                "expected rectangular controls, positive thickness (scalar or matching grid) and tolerance",
            ));
        }
        if self.weights.as_ref().is_some_and(|grid| !valid(grid)) {
            return Err(Error::new(
                "invalid_weights",
                "expected a positive weight for each control point",
            ));
        }
        let (mut us, mut vs) = (u.breaks(), v.breaks());
        // Refine both *physical* skins, not just the control polygons. Every
        // line is shared across its whole chart, so no T junctions arise.
        loop {
            let (w, h) = (us.len(), vs.len());
            let ub: Vec<_> = us.iter().map(|&t| u.basis(t)).collect();
            let vb: Vec<_> = vs.iter().map(|&t| v.basis(t)).collect();
            let uq = u.intervals(&us)?;
            let vq = v.intervals(&vs)?;
            let mut grid = Vec::with_capacity(w * h);
            for y in &vb {
                for x in &ub {
                    grid.push(self.at(x, y)?);
                }
            }
            let mut cut_u = vec![false; w - 1];
            let mut cut_v = vec![false; h - 1];
            for (i, cut) in cut_u.iter_mut().enumerate() {
                for (j, y) in vb.iter().enumerate() {
                    let k = j * w + i;
                    if self.deviates(&grid[k], &grid[k + 1], |s| self.at(&uq[i][s], y))? {
                        *cut = true;
                        break;
                    }
                }
            }
            for (j, cut) in cut_v.iter_mut().enumerate() {
                for (i, x) in ub.iter().enumerate() {
                    let k = j * w + i;
                    if self.deviates(&grid[k], &grid[k + w], |s| self.at(x, &vq[j][s]))? {
                        *cut = true;
                        break;
                    }
                }
            }
            // Ruled saddle patches can have straight edges but a curved
            // triangulation diagonal. Check the actual emitted diagonal too.
            for (j, y) in cut_v.iter_mut().enumerate() {
                if *y {
                    continue;
                }
                for (i, x) in cut_u.iter_mut().enumerate() {
                    if *x {
                        continue;
                    }
                    let k = j * w + i;
                    if self.deviates(&grid[k], &grid[k + w + 1], |s| {
                        self.at(&uq[i][s], &vq[j][s])
                    })? {
                        *x = true;
                        *y = true;
                    }
                }
            }
            if !cut_u.contains(&true) && !cut_v.contains(&true) {
                return shell(&grid, w, h, matches!(self.thickness, Thickness::Grid(_)));
            }
            for (samples, cuts) in [(&mut us, cut_u), (&mut vs, cut_v)] {
                for (i, cut) in cuts.into_iter().enumerate().rev() {
                    if cut {
                        split(samples, i, self.tolerance)?;
                    }
                }
            }
        }
    }
}

fn shell(grid: &[Skin], w: usize, h: usize, variable: bool) -> Result<Surface> {
    let len = grid.len();
    let triangles = 4 * (len - 1);
    let mut mesh = Surface {
        triangles: Vec::with_capacity(triangles),
        charts: Vec::with_capacity(triangles),
        ..Surface::default()
    };
    let mut points = Vec::with_capacity(len * 2);
    points.extend(grid.iter().map(|s| s.outer));
    points.extend(grid.iter().map(|s| s.inner));
    // A tapered skin is not parallel to its source. Estimate its own tangent
    // plane from the offset grid; retain the outer normals for fold detection.
    let mut inside = Vec::new();
    if variable {
        inside.reserve(len);
        for j in 0..h {
            for i in 0..w {
                let du = grid[j * w + (i + 1).min(w - 1)].inner
                    - grid[j * w + i.saturating_sub(1)].inner;
                let dv = grid[(j + 1).min(h - 1) * w + i].inner
                    - grid[j.saturating_sub(1) * w + i].inner;
                inside.push(dv.cross(du).normalize());
            }
        }
    }
    // Arc-length coordinates averaged over iso-curves keep a single chart per skin.
    let distances = |count: usize, stride: usize, lines: usize, step: usize| {
        let mut lengths = vec![ZERO];
        for i in 1..count {
            let sum = (0..lines)
                .map(|j| {
                    let k = i * stride + j * step;
                    points[k].distance(points[k - stride])
                })
                .sum::<Q>();
            lengths.push(lengths[i - 1] + sum / q(lines));
        }
        lengths
    };
    let s = distances(w, 1, h, w);
    let t = distances(h, w, w, 1);
    for j in 0..h - 1 {
        for i in 0..w - 1 {
            let a = j * w + i;
            for ids in [[a, a + 1, a + w + 1], [a, a + w + 1, a + w]] {
                for side in 0..2 {
                    let mut tri = ids;
                    if side == 1 {
                        tri.swap(1, 2)
                    }
                    let indices = tri.map(|k| (k + side * len) as u32);
                    let expected = tri.map(|k| {
                        if side == 0 {
                            grid[k].normal
                        } else {
                            -grid[k].normal
                        }
                    });
                    let normals = if variable && side == 1 {
                        tri.map(|k| inside[k])
                    } else {
                        expected
                    };
                    let [p, q, r] = indices.map(|k| points[k as usize]);
                    let face = (q - p).cross(r - p);
                    if expected
                        .iter()
                        .chain(&normals)
                        .any(|n| face.dot(*n) <= ZERO)
                    {
                        return Err(Error::new(
                            "invalid_offset",
                            format!("fold at grid {i},{j}, layer {side}"),
                        ));
                    }
                    mesh.mapped(
                        indices,
                        normals,
                        side as u32,
                        tri.map(|k| V2::new(s[k % w], t[k / w])),
                    );
                }
            }
        }
    }
    for (key, edge) in [
        (0, (0..w).collect::<Vec<_>>()),
        (1, (0..h).map(|j| j * w + w - 1).collect()),
        (2, (len - w..len).rev().collect()),
        (3, (0..h).rev().map(|j| j * w).collect()),
    ] {
        let mut offset = ZERO;
        for e in edge.windows(2) {
            let (a, b) = (e[0], e[1]);
            let tangent = points[b] - points[a];
            let next = offset + tangent.length();
            let uv = [
                V2::new(offset, ZERO),
                V2::new(offset, grid[a].thickness),
                V2::new(next, grid[b].thickness),
                V2::new(next, ZERO),
            ];
            let indices = [a, a + len, b + len, b];
            for tri in [[0, 1, 2], [0, 2, 3]] {
                let ids = tri.map(|k| indices[k] as u32);
                let [p, q, r] = ids.map(|k| points[k as usize]);
                mesh.mapped(
                    ids,
                    [(q - p).cross(r - p).normalize(); 3],
                    2 + key,
                    tri.map(|k| uv[k]),
                );
            }
            offset = next;
        }
    }
    mesh.positions = points;
    Ok(mesh)
}

// Bernstein weights and derivatives via the degree-lowering identity.
fn basis(t: Q, count: usize) -> [(Q, Q); 8] {
    let mut b = [(ONE, ZERO); 8];
    let complement = ONE - t;
    for degree in 1..count {
        for i in (0..=degree).rev() {
            let a = if i == 0 { ZERO } else { b[i - 1].0 };
            let c = if i == degree { ZERO } else { b[i].0 };
            b[i] = (t * a + complement * c, q(degree) * (a - c));
        }
    }
    b
}

pub fn deform(mesh: &mut Surface, cage: &[Vec<Vec<V3>>]) -> Result<()> {
    let _perf = crate::perf::span("deform_ns");
    let valid = |n: usize| (2..=8).contains(&n);
    if !valid(cage.len())
        || !valid(cage[0].len())
        || !valid(cage[0][0].len())
        || cage.iter().any(|plane| {
            plane.len() != cage[0].len()
                || plane
                    .iter()
                    .any(|row| row.len() != cage[0][0].len() || row.iter().any(|p| !p.is_finite()))
        })
    {
        return Err(Error::new(
            "invalid_ffd",
            "expected rectangular 2..8 lattice in z,y,x order",
        ));
    }
    let lo = mesh.positions.iter().copied().reduce(V3::min).unwrap();
    let size = mesh.positions.iter().copied().reduce(V3::max).unwrap() - lo;
    let mut matrices = Vec::with_capacity(mesh.positions.len());
    for (index, point) in mesh.positions.iter_mut().enumerate() {
        let v = (*point - lo) / size;
        let bx = basis(v.x, cage[0][0].len());
        let by = basis(v.y, cage[0].len());
        let bz = basis(v.z, cage.len());
        let mut delta = V3::ZERO;
        let mut jac = [V3::X, V3::Y, V3::Z];
        for (plane, &(z, dz)) in cage.iter().zip(&bz) {
            for (row, &(y, dy)) in plane.iter().zip(&by) {
                for (&p, &(x, dx)) in row.iter().zip(&bx) {
                    delta += p * (x * y * z);
                    jac[0] += p * (dx * y * z / size.x);
                    jac[1] += p * (x * dy * z / size.y);
                    jac[2] += p * (x * y * dz / size.z);
                }
            }
        }
        let [a, b, c] = jac;
        let cofactor = [b.cross(c), c.cross(a), a.cross(b)];
        if jac.iter().any(|v| !v.is_finite()) || a.dot(cofactor[0]) <= ZERO {
            return Err(Error::new(
                "invalid_ffd",
                format!("nonpositive Jacobian at vertex {index}"),
            ));
        }
        *point += delta;
        matrices.push(cofactor);
    }
    for t in &mut mesh.triangles {
        for (n, i) in t.normals.iter_mut().zip(t.indices) {
            let [a, b, c] = matrices[i as usize];
            let v = *n;
            *n = (a * v.x + b * v.y + c * v.z).normalize();
        }
    }
    Ok(())
}
