//! Integer profile extrusion and exact directed assembly clearance.
use super::*;
use num_integer::Integer;
type P = [i64; 2];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Prism {
    id: String,
    rgb: [u8; 3],
    ring_nm: Vec<P>,
    z_nm: [i64; 2],
}
pub(super) fn turn(a: P, b: P, c: P) -> Z {
    (Z::from(b[0]) - a[0]) * (Z::from(c[1]) - a[1])
        - (Z::from(b[1]) - a[1]) * (Z::from(c[0]) - a[0])
}
fn between(a: P, b: P, p: P) -> bool {
    (0..2).all(|i| (a[i].min(b[i])..=a[i].max(b[i])).contains(&p[i]))
}
fn intersects(a: P, b: P, c: P, d: P) -> bool {
    let [s, t, u, v] = [turn(a, b, c), turn(a, b, d), turn(c, d, a), turn(c, d, b)];
    (s.is_zero() && between(a, b, c))
        || (t.is_zero() && between(a, b, d))
        || (u.is_zero() && between(c, d, a))
        || (v.is_zero() && between(c, d, b))
        || ((s * t).is_negative() && (u * v).is_negative())
}
impl Prism {
    pub(super) fn build(self) -> Result<Mesh> {
        let mut p = self.ring_nm;
        let n = p.len();
        if n > 4096 {
            return Err(limit("ring exceeds 4096 corners").part(&self.id));
        }
        if n < 3 || self.z_nm[1] <= self.z_nm[0] || p.iter().collect::<BTreeSet<_>>().len() != n {
            return Err(bad("unique ring and positive height required").part(&self.id));
        }
        let mut area = Z::zero();
        for i in 0..n {
            let a = p[i];
            let b = p[(i + 1) % n];
            let c = p[(i + 2) % n];
            if turn(a, b, c).is_zero() && !between(a, c, b) {
                return Err(bad("backtracking boundary").part(&self.id));
            }
            area += turn([0, 0], a, b);
            for j in i + 2..n {
                if (j + 1) % n != i && intersects(a, b, p[j], p[(j + 1) % n]) {
                    return Err(bad(format!("intersecting edges {i}, {j}")).part(&self.id));
                }
            }
        }
        if area.is_zero() {
            return Err(bad("zero area").part(&self.id));
        }
        if area.is_negative() {
            p.reverse();
        }
        let mut faces = Vec::with_capacity(4 * n - 4);
        let mut ids = (0..n).collect::<Vec<_>>();
        while ids.len() > 2 {
            let m = ids.len();
            let mut ear = None;
            for k in 0..m {
                let tri = [ids[(k + m - 1) % m], ids[k], ids[(k + 1) % m]];
                let [a, b, c] = tri.map(|j| p[j]);
                if !turn(a, b, c).is_positive() {
                    continue;
                }
                if ids.iter().any(|&j| {
                    !tri.contains(&j)
                        && !turn(a, b, p[j]).is_negative()
                        && !turn(b, c, p[j]).is_negative()
                        && !turn(c, a, p[j]).is_negative()
                }) {
                    continue;
                }
                ear = Some((k, tri));
                break;
            }
            let (k, [a, b, c]) = ear.ok_or_else(|| bad("no legal ear").part(&self.id))?;
            faces.extend([[c, b, a], [n + a, n + b, n + c]]);
            ids.remove(k);
        }
        for i in 0..n {
            let j = (i + 1) % n;
            faces.extend([[i, j, j + n], [i, j + n, i + n]]);
        }
        let vertices_nm = self
            .z_nm
            .into_iter()
            .flat_map(|z| p.iter().map(move |&[x, y]| [x, y, z]))
            .collect();
        Ok(Mesh {
            id: self.id,
            rgb: self.rgb,
            vertices_nm,
            faces,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Separate {
    part_id: String,
    direction: Point,
    clearance_nm: i64,
    max_displacement_nm: i64,
}
fn support(a: &Asset, id: &str, n: &[Z; 3]) -> Result<Z> {
    let project = |p: &Point| dot(n, &vector(*p));
    let (part, other) = (
        a.parts
            .iter()
            .find(|m| m.id == id)
            .ok_or_else(|| bad("absent moving part").part(id))?,
        a.parts
            .iter()
            .filter(|m| m.id != id)
            .flat_map(|m| &m.vertices_nm)
            .map(project)
            .max()
            .ok_or_else(|| bad("no stationary obstacle").part(id))?,
    );
    Ok(part.vertices_nm.iter().map(project).min().unwrap() - other)
}
impl Separate {
    pub(super) fn apply(&self, a: &mut Asset) -> Result<Value> {
        let id = &self.part_id;
        let axis = vector(self.direction);
        let gcd = axis.iter().fold(Z::zero(), |g, x| g.gcd(x));
        if gcd.is_zero() || self.clearance_nm < 0 || self.max_displacement_nm < 0 {
            return Err(bad("nonzero axis and nonnegative clearance and budget required").part(id));
        }
        let n = axis.map(|v| v / &gcd);
        let norm = dot(&n, &n);
        let square = &norm * self.clearance_nm * self.clearance_nm;
        let root = Z::from(crate::fixed::integer_root(square.magnitude(), 2));
        let required = if &root * &root == square {
            root
        } else {
            root + 1
        };
        let before = support(a, id, &n)?;
        let steps = (&required - &before).div_ceil(&norm).max(Z::zero());
        let displacement = &steps * &steps * &norm;
        if displacement > Z::from(self.max_displacement_nm) * self.max_displacement_nm {
            return Err(Error::new("displacement_exceeded","no directed separation within budget").part(id)
                .details(json!({"required_nm2":displacement.to_string(),"budget_nm":self.max_displacement_nm})));
        }
        let m = a.parts.iter_mut().find(|m| m.id == *id).unwrap();
        for p in &mut m.vertices_nm {
            for i in 0..3 {
                p[i] = (&steps * &n[i] + p[i])
                    .to_i64()
                    .ok_or_else(|| Error::new("coordinate_overflow", "separation").part(id))?;
            }
        }
        let after = support(a, id, &n)?;
        if after < required {
            return Err(Error::new("clearance_failed", "stored separation too small").part(id));
        }
        Ok(
            json!({"part_id":id,"before_dot_nm":before.to_string(),"after_dot_nm":after.to_string(),
            "axis":n.map(|v|v.to_string()),"norm_squared":norm.to_string(),"peak_nm2":displacement.to_string()}),
        )
    }
}

/// Curved solids are sampled in Q127.128 nanometres. Quantization is
/// explicit, with a caller-supplied Euclidean error budget in picometres.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Solid {
    id: String,
    rgb: [u8; 3],
    max_error_pm: u32,
    #[serde(deserialize_with = "read_shape")]
    shape: Shape,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Shape {
    ParametricSurface {
        control_nm: Vec<Vec<crate::fixed::V3>>,
        #[serde(deserialize_with = "read_thickness")]
        thickness_nm: crate::parametric::Thickness,
        tolerance_nm: i64,
        #[serde(default = "crate::parametric::cubic")]
        degree_u: usize,
        #[serde(default = "crate::parametric::cubic")]
        degree_v: usize,
        knots_u: Option<Vec<crate::fixed::Q>>,
        knots_v: Option<Vec<crate::fixed::Q>>,
        weights: Option<Vec<Vec<crate::fixed::Q>>>,
    },
    Ffd {
        #[serde(deserialize_with = "read_shape")]
        source: Box<Shape>,
        displacements_nm: Vec<Vec<Vec<crate::fixed::V3>>>,
    },
    Heightfield {
        grid_nm: crate::relief::Height,
    },
    Frustum {
        radius_nm: i64,
        top_radius_nm: i64,
        height_nm: i64,
        segments: u32,
        wall_nm: Option<i64>,
    },
    Sphere {
        radius_nm: i64,
        segments: u32,
        rings: u32,
    },
    Lathe {
        profile_nm: Vec<crate::lathe::ProfilePoint>,
        segments: u32,
        fillet_segments: u32,
    },
    Cylinder {
        radius_nm: i64,
        height_nm: i64,
        segments: u32,
        wall_nm: Option<i64>,
        bevel_nm: Option<crate::bevel::Bevel>,
        socket_nm: Option<crate::bevel::Socket>,
    },
    Prism {
        ring_nm: Vec<P>,
        height_nm: i64,
        bevel_nm: Option<crate::bevel::Bevel>,
    },
}
// Dispatch scalar and control net directly on the integral wire grammar.
fn read_thickness<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<crate::parametric::Thickness, D::Error> {
    use crate::parametric::Thickness;
    let input::Wire(v) = input::Wire::deserialize(d)?;
    if v.is_array() {
        input::decode(v).map(Thickness::Grid)
    } else {
        input::decode(v).map(Thickness::Uniform)
    }
    .map_err(serde::de::Error::custom)
}

// Internally tagged serde derives buffer arbitrary numeric variants. Dispatch
// from the integer parser's object instead, including nested lattice sources.
fn read_shape<'de, D: serde::Deserializer<'de>, T: serde::de::DeserializeOwned>(
    d: D,
) -> std::result::Result<T, D::Error> {
    use serde::de::Error;
    let input::Wire(Value::Object(mut fields)) = input::Wire::deserialize(d)? else {
        return Err(D::Error::custom("expected shape object"));
    };
    let Some(Value::String(tag)) = fields.remove("type") else {
        return Err(D::Error::custom("expected shape type"));
    };
    input::decode(Value::Object(
        [(tag, Value::Object(fields))].into_iter().collect(),
    ))
    .map_err(D::Error::custom)
}
impl Shape {
    fn construct(self) -> Result<crate::stock::Surface> {
        use crate::{
            bevel,
            fixed::{V2, q},
            lathe, stock,
        };
        match self {
            Self::ParametricSurface {
                control_nm,
                thickness_nm,
                tolerance_nm,
                degree_u,
                degree_v,
                knots_u,
                knots_v,
                weights,
            } => crate::parametric::Patch {
                control: control_nm,
                thickness: thickness_nm,
                tolerance: q(tolerance_nm),
                degree_u,
                degree_v,
                knots_u,
                knots_v,
                weights,
            }
            .build(),
            Self::Ffd {
                source,
                displacements_nm,
            } => {
                let mut shape = source.construct()?;
                crate::parametric::deform(&mut shape, &displacements_nm)?;
                Ok(shape)
            }
            Self::Heightfield { grid_nm } => grid_nm.build(),
            Self::Frustum {
                radius_nm,
                top_radius_nm,
                height_nm,
                segments,
                wall_nm,
            } => stock::frustum(
                q(radius_nm),
                q(top_radius_nm),
                q(height_nm),
                segments,
                wall_nm.map(q),
            ),
            Self::Sphere {
                radius_nm,
                segments,
                rings,
            } => stock::sphere(q(radius_nm), segments, rings),
            Self::Lathe {
                profile_nm,
                segments,
                fillet_segments,
            } => lathe::build(&profile_nm, segments, fillet_segments),
            Self::Cylinder {
                radius_nm,
                height_nm,
                segments,
                wall_nm,
                bevel_nm,
                socket_nm,
            } => bevel::cylinder(
                q(radius_nm),
                q(height_nm),
                segments,
                wall_nm.map(q),
                bevel_nm,
                socket_nm,
            ),
            Self::Prism {
                ring_nm,
                height_nm,
                bevel_nm,
            } => {
                let p = ring_nm
                    .into_iter()
                    .map(|[a, b]| V2::new(q(a), q(b)))
                    .collect::<Vec<_>>();
                stock::positive("height_nm", q(height_nm))?;
                let caps = stock::triangulate(&p)?;
                match bevel_nm {
                    Some(b) => bevel::prism(&p, q(height_nm), b, false),
                    None => stock::extrude(&p, q(height_nm), &caps),
                }
            }
        }
    }
}
impl Solid {
    pub(super) fn build(self) -> Result<Mesh> {
        let surface = self.shape.construct().map_err(|e| e.part(&self.id))?;
        quantize(
            self.id,
            self.rgb,
            surface.positions,
            surface.triangles.into_iter().map(|t| t.indices),
            self.max_error_pm,
        )
    }
}

pub(crate) fn quantize(
    id: String,
    rgb: [u8; 3],
    positions: Vec<crate::fixed::V3>,
    triangles: impl ExactSizeIterator<Item = [u32; 3]>,
    max_error_pm: u32,
) -> Result<Mesh> {
    use crate::fixed::{MID, Q, V3, ZERO, q};
    let fail = |msg: String| bad(msg).part(&id);
    let mut vertices_nm = Vec::with_capacity(positions.len());
    let mut unique = BTreeSet::new();
    let mut worst = Z::zero();
    for (i, p) in positions.iter().enumerate() {
        let mut v = [0; 3];
        let mut error = Z::zero();
        for (x, a) in v.iter_mut().zip(p.to_array()) {
            if !a.is_finite() {
                return Err(fail(format!("vertex {i}: arithmetic overflow")));
            }
            let n = (a.abs() + MID).int();
            *x = i64::try_from(if a < ZERO { -n } else { n })
                .map_err(|_| fail(format!("vertex {i}: outside nanometre range")))?;
            let residual = Z::from_signed_bytes_le(&(a - q(*x)).0.to_le_bytes());
            error += &residual * &residual;
        }
        worst = worst.max(error);
        if !unique.insert(v) {
            return Err(fail(format!("vertex {i}: coincident after quantization")));
        }
        vertices_nm.push(v);
    }
    if worst * 1_000_000u32 > (Z::from(max_error_pm).pow(2) << 256usize) {
        return Err(fail(format!(
            "vertex quantization exceeds {} pm",
            max_error_pm
        )));
    }
    let mut faces = Vec::with_capacity(triangles.len());
    for (i, t) in triangles.enumerate() {
        let f = t.map(|i| i as usize);
        let raw = |p: V3| {
            p.to_array()
                .map(|x: Q| Z::from_signed_bytes_le(&x.0.to_le_bytes()))
        };
        let [a, b, c] = f.map(|j| positions[j]);
        let [u, v, w] = f.map(|j| vertices_nm[j]);
        if dot(
            &cross(&raw(b - a), &raw(c - a)),
            &cross(&sub(v, u), &sub(w, u)),
        ) <= Z::zero()
        {
            return Err(fail(format!(
                "face {i}: collapsed or inverted during quantization"
            )));
        }
        faces.push(f);
    }
    Ok(Mesh {
        id,
        rgb,
        vertices_nm,
        faces,
    })
}
