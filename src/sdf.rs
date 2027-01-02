//! CPU implicit modelling. All field calculations and user dimensions
//! are in millimetres. Only the final render mesh is stored in metres.
mod spline;
mod surface;
use crate::fixed::{V2 as U, V3 as V, q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    mesh::{Mesh, Shape},
};

use serde::{Deserialize, Serialize};

fn bad(s: impl Into<String>) -> Error {
    Error::new("invalid_sdf", s)
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    bounds_mm: [V; 2],
    cell_mm: Q,
    edge_mm: Q,
    field: Node,
}
#[derive(Debug, Serialize, Clone)]
pub struct Metrics {
    pub max_residual_mm: Q,
    pub min_normal_alignment: Q,
    pub edge_cv: Q,
    pub mean_edge_mm: Q,
    pub p99_edge_altitude_ratio: Q,
    pub cell_mm: Q,
    pub target_edge_mm: Q,
    pub splits: usize,
    pub collapses: usize,
    pub flips: usize,
    pub charts: usize,
    pub connected_solids: usize,
    pub boundary_components: usize,
}
#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Node {
    Ellipsoid {
        center: V,
        radii: V,
    },
    RoundedBox {
        center: V,
        size: V,
        radius: Q,
    },
    Capsule {
        a: V,
        b: V,
        radius: Q,
    },
    Torus {
        center: V,
        axis: V,
        major: Q,
        minor: Q,
    },
    SplineTube {
        knots: Vec<spline::Knot>,
        axis: Option<V>,
    },
    SplineRidge {
        knots: Vec<spline::Knot>,
        axis: V,
    },
    MeshSdf {
        shape: Box<Shape>,
    },
    SmoothUnion {
        radius: Q,
        a: Box<Node>,
        b: Box<Node>,
    },
    SmoothIntersect {
        radius: Q,
        a: Box<Node>,
        b: Box<Node>,
    },
    SmoothSubtract {
        radius: Q,
        a: Box<Node>,
        b: Box<Node>,
    },
    Offset {
        distance: Q,
        child: Box<Node>,
    },
    Shell {
        thickness: Q,
        child: Box<Node>,
    },
    Mirror {
        normal: V,
        offset: Q,
        child: Box<Node>,
    },
    Transform {
        translate: V,
        rotate_deg: V,
        child: Box<Node>,
    },
    Bend {
        profile: Vec<U>,
        child: Box<Node>,
    },
}
#[derive(Clone, Copy, Debug)]
struct Sample(Q, V);
impl std::ops::Neg for Sample {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0, -self.1)
    }
}
// Polynomial smooth minimum. The cubic correction and its first two
// derivatives vanish at the blend boundary. The gradient uses the
// derivative of the correction, not just the winner's normal.
fn union(a: Sample, b: Sample, r: Q) -> Sample {
    if a.0 > b.0 {
        return union(b, a, r);
    }
    if b.0 - a.0 >= r {
        return a;
    }
    let h = ONE - (b.0 - a.0) / r;
    Sample(a.0 - r * h * h * h / num(6), a.1.lerp(b.1, MID * h * h))
}
enum Field {
    Voxels(crate::field_mesh::Volume),
    Ellipsoid(V, V),
    Box(V, V, Q),
    Capsule(V, V, Q, Q),
    Torus(V, V, Q, Q),
    Tube(spline::Tube),
    Mesh(Solid),
    Blend(Box<Field>, Box<Field>, Q, Boolean),
    Offset(Q, Box<Field>),
    Shell(Q, Box<Field>),
    Mirror(V, Q, Box<Field>),
    Transform(V, Rotation, Box<Field>),
    Bend(Vec<U>, Box<Field>),
}
#[derive(Clone, Copy)]
enum Boolean {
    Union,
    Intersect,
    Subtract,
}
fn unit(v: V) -> Result<V> {
    v.try_normalize().ok_or_else(|| bad("undefined axis"))
}
fn positive(x: Q) -> Result<Q> {
    if !(x > ZERO && x.is_finite()) {
        return Err(bad(format!(
            "expected positive radius or thickness, got {x}"
        )));
    }
    Ok(x)
}
impl Node {
    fn compile(&self) -> Result<Field> {
        use Node::*;
        Ok(match self {
            Ellipsoid { center, radii } => {
                positive(radii.min_element())?;
                Field::Ellipsoid(*center, *radii)
            }
            RoundedBox {
                center,
                size,
                radius,
            } => {
                if TWO * positive(*radius)? > size.min_element() {
                    return Err(bad("box radius exceeds half extent"));
                }
                Field::Box(*center, *size * MID - *radius, *radius)
            }
            Capsule { a, b, radius } => {
                let axis = *b - *a;
                Field::Capsule(
                    *a,
                    axis,
                    ONE / positive(axis.length_squared())?,
                    positive(*radius)?,
                )
            }
            Torus {
                center,
                axis,
                major,
                minor,
            } => {
                if positive(*minor)? >= *major {
                    return Err(bad("torus needs major > minor > 0"));
                }
                Field::Torus(*center, unit(*axis)?, *major, *minor)
            }
            SplineTube { knots, axis } => {
                Field::Tube(spline::Tube::new(knots, unit(axis.unwrap_or(V::Y))?)?)
            }
            SplineRidge { knots, axis } => Field::Tube(spline::Tube::new(knots, unit(*axis)?)?),
            MeshSdf { shape } => {
                let mesh = shape.build()?;
                mesh.inspect(
                    crate::fixed::Affine::IDENTITY,
                    crate::fixed::Matrix3::IDENTITY,
                )?;
                let points: Vec<_> = mesh.positions.iter().map(|p| (*p) * num(1000)).collect();
                Field::Mesh(Solid::surface(
                    &points,
                    mesh.triangles.iter().enumerate(),
                    ONE,
                ))
            }
            SmoothUnion { radius, a, b }
            | SmoothIntersect { radius, a, b }
            | SmoothSubtract { radius, a, b } => {
                let kind = match self {
                    SmoothUnion { .. } => Boolean::Union,
                    SmoothIntersect { .. } => Boolean::Intersect,
                    _ => Boolean::Subtract,
                };
                Field::Blend(
                    Box::new(a.compile()?),
                    Box::new(b.compile()?),
                    positive(*radius)?,
                    kind,
                )
            }
            Offset { distance, child } => Field::Offset(*distance, Box::new(child.compile()?)),
            Shell { thickness, child } => {
                Field::Shell(MID * positive(*thickness)?, Box::new(child.compile()?))
            }
            Mirror {
                normal,
                offset,
                child,
            } => Field::Mirror(unit(*normal)?, *offset, Box::new(child.compile()?)),
            Transform {
                translate,
                rotate_deg,
                child,
            } => {
                let [x, y, z] = rotate_deg.to_array().map(Q::to_radians);
                Field::Transform(
                    *translate,
                    Rotation::xyz(x, y, z),
                    Box::new(child.compile()?),
                )
            }
            Bend { profile, child } => {
                if profile.len() < 2 || profile.windows(2).any(|p| p[1].x <= p[0].x) {
                    return Err(bad("bend stations require increasing x"));
                }
                Field::Bend(profile.clone(), Box::new(child.compile()?))
            }
        })
    }
}
// Closest point on a triaxial ellipsoid. The multiplier is monotone on
// [-min(r^2), infinity). At the medial set a shortest axis supplies the
// missing coordinate of the closest point.
fn ellipsoid(p: V, r: V) -> Sample {
    if r.x == r.y && r.x == r.z {
        return Sample(p.length() - r.x, p.normalize_or_zero());
    }
    let rr = r * r;
    let k = rr.min_position();
    let lower = -rr[k];
    let outside = (p / r).length_squared() >= ONE;
    let (mut lo, mut hi) = if outside {
        (ZERO, (r * p).length())
    } else {
        (lower, ZERO)
    };
    let mut v = V::ZERO;
    if !outside && (0..3).all(|i| rr[i] != rr[k] || p[i] == ZERO) {
        for i in 0..3 {
            if rr[i] != rr[k] {
                v[i] = rr[i] * p[i] / (rr[i] + lower)
            }
        }
        let rem = ONE - (v / r).length_squared();
        if rem >= ZERO {
            v[k] = r[k] * rem.sqrt();
            return Sample(-v.distance(p), (v / rr).normalize());
        }
    }
    for _ in 0..55 {
        let m = (lo + hi) * MID;
        if (r * p / (rr + m)).length_squared() > ONE {
            lo = m
        } else {
            hi = m
        }
    }
    let q = rr * p / (rr + hi);
    Sample(
        q.distance(p) * if outside { ONE } else { -ONE },
        (q / rr).normalize(),
    )
}
impl Field {
    fn sample(&self, p: V) -> Sample {
        match self {
            Field::Voxels(grid) => {
                let (d, g) = grid.sample(p);
                Sample(d, g)
            }
            Field::Ellipsoid(c, r) => ellipsoid(p - *c, *r),
            Field::Box(c, h, r) => {
                let d = p - *c;
                let q = d.abs() - *h;
                let v = q.max(V::ZERO);
                let l = v.length();
                if l == ZERO {
                    let k = q.max_position();
                    Sample(q[k] - *r, V::AXES[k] * d[k].signum())
                } else {
                    Sample(l - *r, d.signum() * v / l)
                }
            }
            Field::Capsule(a, d, t, r) => {
                let q = p - *a;
                let v = q - *d * (q.dot(*d) * *t).clamp(ZERO, ONE);
                Sample(v.length() - *r, v.normalize_or_zero())
            }
            Field::Torus(c, axis, major, minor) => {
                let q = p - *c;
                let u = q - *axis * q.dot(*axis);
                let v = q - u
                    .try_normalize()
                    .unwrap_or_else(|| axis.any_orthonormal_vector())
                    * *major;
                Sample(v.length() - *minor, v.normalize_or_zero())
            }
            Field::Tube(t) => t.sample(p),
            Field::Mesh(m) => {
                let (d, n) = m.signed_distance(p);
                Sample(d, n)
            }
            Field::Blend(a, b, r, op) => {
                let x = a.sample(p);
                if let Field::Tube(t) = &**b {
                    match op {
                        Boolean::Union if t.outside(p, x.0 + *r) => return x,
                        Boolean::Subtract if t.outside(p, *r - x.0) => return x,
                        _ => (),
                    }
                }
                match op {
                    Boolean::Union => union(x, b.sample(p), *r),
                    Boolean::Subtract => -union(-x, b.sample(p), *r),
                    Boolean::Intersect => -union(-x, -b.sample(p), *r),
                }
            }
            Field::Offset(d, f) => {
                let Sample(v, n) = f.sample(p);
                Sample(v - *d, n)
            }
            Field::Shell(h, f) => {
                let Sample(v, n) = f.sample(p);
                Sample(v.abs() - *h, n * v.signum())
            }
            Field::Mirror(n, d, f) => {
                let q = p - TWO * (n.dot(p) - *d) * *n;
                let Sample(v, g) = f.sample(q);
                Sample(v, g - TWO * n.dot(g) * *n)
            }
            Field::Transform(t, q, f) => {
                let Sample(v, g) = f.sample(q.inverse(p - *t));
                Sample(v, *q * g)
            }
            Field::Bend(curve, f) => {
                let (y, h) = spline::height(curve, p.x);
                let Sample(d, n) = f.sample(p - V::Y * y);
                Sample(d, n - V::X * h * n.y)
            }
        }
    }
    fn project(&self, mut p: V) -> Result<(V, V)> {
        for _ in 0..18 {
            let Sample(d, g) = self.sample(p);
            let s = g.length_squared();
            if !d.is_finite() || !s.is_finite() || s <= (num(1) / num(1000000000000000000u128)) {
                break;
            }
            if d.abs() < (num(2) / num(10000000u128)) {
                return Ok((p, g / s.sqrt()));
            }
            p -= g * (d / s);
        }
        Err(Error::new(
            "sdf_projection",
            format!(
                "singular gradient or unclosed zero at {p} mm, residual {} mm",
                self.sample(p).0
            ),
        ))
    }
}
pub fn voxels(grid: crate::field_mesh::Volume, dims: [usize; 3]) -> Result<Mesh> {
    let (lo, h, target) = (grid.origin_mm, grid.cell_mm, grid.edge_mm);
    surface::build(&Field::Voxels(grid), lo, dims, h, target)
}
impl Model {
    pub fn build(&self) -> Result<Mesh> {
        let [lo, hi] = self.bounds_mm;
        let h = positive(self.cell_mm)?;
        if (hi - lo).min_element() <= ZERO
            || !lo.is_finite()
            || !hi.is_finite()
            || !((num(8) / num(10))..=TWO).contains(&(self.edge_mm / h))
        {
            return Err(bad(
                "expected increasing bounds and edge_mm / cell_mm in 0.8..2",
            ));
        }
        let dims = ((hi - lo) / h).ceil();
        if !dims.is_finite()
            || dims.max_element() > num(24000000)
            || (dims + ONE).element_product() > num(24000000)
        {
            return Err(bad(format!("grid exceeds 24 million samples: {dims}")));
        }
        let field = self.field.compile()?;
        surface::build(
            &field,
            lo,
            dims.to_array().map(|v| v.int() as usize),
            h,
            self.edge_mm,
        )
    }
}

#[cfg(test)]
mod tests;
