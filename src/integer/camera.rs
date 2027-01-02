//! Ray/triangle intersection as a system of linear pixel inequalities.
//! Coordinates in each form are [constant, delta_x, delta_y].
use super::*;
use num_integer::Integer;

type V = [Z; 3];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Perspective {
    eye_nm: Point,
    rotation_xyzw: [i64; 4],
    principal: [i64; 2],
    focal: i64,
    units_per_px: i64,
    clip_nm: [i64; 2],
}
pub(super) struct Projection {
    pub edges: Vec<V>,
    pub numerator: V,
    pub denominator: Z,
}
pub(super) struct Camera {
    lens: Perspective,
    axis: V,
    scalar: Z,
    norm: Z,
    first: V,
    stride: Z,
}
impl Camera {
    pub fn new(lens: Perspective) -> Result<Self> {
        let [near, far] = lens.clip_nm;
        if near < 1 || near >= far || lens.units_per_px <= 0 || lens.focal <= 0 {
            return Err(bad(
                "positive focal and units_per_px, 1 <= near < far required",
            ));
        }
        let [x, y, z, w] = lens.rotation_xyzw.map(Z::from);
        let axis = [x, y, z];
        let norm = dot(&axis, &axis) + &w * &w;
        if norm.is_zero() {
            return Err(bad("nonzero world-to-camera quaternion required"));
        }
        let stride = Z::from(lens.units_per_px) * 2;
        let [u, v] = lens
            .principal
            .map(|p| Z::from(lens.units_per_px) - Z::from(p) * 2);
        let first = [u, v, Z::from(lens.focal) * 2];
        Ok(Self {
            lens,
            axis,
            scalar: w,
            norm,
            first,
            stride,
        })
    }
    fn rotate(&self, p: Point) -> V {
        // Numerator of q (p-eye) conjugate(q), common denominator |q|².
        let v = sub(p, self.lens.eye_nm);
        let c = cross(&self.axis, &v);
        let b = cross(&self.axis, &c);
        std::array::from_fn(|k| &v[k] * &self.norm + (&self.scalar * &c[k] + &b[k]) * 2)
    }
    pub fn project(&self, p: [Point; 3]) -> Option<Projection> {
        let [a, b, c] = p.map(|x| self.rotate(x));
        let normals = [cross(&b, &c), cross(&c, &a), cross(&a, &b)];
        let det = dot(&a, &normals[0]);
        if det.is_zero() {
            return None;
        }
        // Cramer's rule: the three ray coefficients have the same sign
        // as det inside the face. No division by a vertex's eye-space Z.
        let sign = det.signum();
        let mut edges = Vec::with_capacity(5);
        let mut sum: V = std::array::from_fn(|_| Z::zero());
        for n in normals {
            let e = [
                dot(&n, &self.first) * &sign,
                &n[0] * &self.stride * &sign,
                &n[1] * &self.stride * &sign,
            ];
            for k in 0..3 {
                sum[k] += &e[k] * &self.norm;
            }
            edges.push(e);
        }
        // Inverse depth is affine over the image. Smaller 1 - 1/Z is nearer.
        let d = det.abs() * &self.first[2];
        let g = sum.iter().fold(d.clone(), |g, x| g.gcd(x));
        let denominator = d / &g;
        let inv = sum.map(|x| x / &g);
        let [near, far] = self.lens.clip_nm;
        let difference = |scale: i64| {
            [
                &denominator - &inv[0] * scale,
                -&inv[1] * scale,
                -&inv[2] * scale,
            ]
        };
        edges.push(difference(near));
        edges.push(difference(far).map(|v| -v));
        Some(Projection {
            edges,
            numerator: difference(1),
            denominator,
        })
    }
}
pub(super) fn ortho(p: [Point; 3], origin: [i64; 2], step: i64) -> Option<Projection> {
    let [a, b, c] = p;
    let area = model::turn([a[0], a[1]], [b[0], b[1]], [c[0], c[1]]);
    if area.is_zero() {
        return None;
    }
    let [x, y] = origin.map(|o| Z::from(o) * 2i32 + step);
    let scale = area.signum();
    let delta = Z::from(step) * 2i32 * &scale;
    let mut numerator: V = std::array::from_fn(|_| Z::zero());
    let mut edges = Vec::with_capacity(3);
    for (u, v, w) in [(b, c, a), (c, a, b), (a, b, c)] {
        let dx = Z::from(v[0]) - u[0];
        let dy = Z::from(v[1]) - u[1];
        let start =
            (&dx * (&y - Z::from(u[1]) * 2i32) - &dy * (&x - Z::from(u[0]) * 2i32)) * &scale;
        let e = [start, -&dy * &delta, &dx * &delta];
        let z = Z::from(w[2]) - i64::MIN;
        for k in 0..3 {
            numerator[k] += &e[k] * &z;
        }
        edges.push(e);
    }
    Some(Projection {
        edges,
        numerator,
        denominator: area.abs() * 2,
    })
}
pub(super) fn normal([a, b, c]: [Point; 3]) -> [u8; 3] {
    let n = cross(&sub(b, a), &sub(c, a));
    let length2 = dot(&n, &n);
    n.map(|v| {
        let square = &v * &v * 65025i32;
        let q = Z::from(crate::fixed::integer_root(
            (&square / &length2).magnitude(),
            2,
        ));
        let scaled = if v.is_negative() {
            let extra = Z::from(u8::from(&q * &q * &length2 != square));
            -q - extra
        } else {
            q
        };
        ((scaled + 256i32) / 2i32).to_u8().expect("normal code")
    })
}

impl Projection {
    // Replace pixel x with (2*x + 1 - factor)/(2*factor), likewise y.
    pub fn subdivide(&mut self, factor: u32) {
        let f = i64::from(factor);
        for [a, x, y] in self
            .edges
            .iter_mut()
            .chain(std::iter::once(&mut self.numerator))
        {
            *a = &*a * (2 * f) + (&*x + &*y) * (1 - f);
            *x *= 2;
            *y *= 2;
        }
        self.denominator *= 2 * f;
    }
}

pub(super) struct DepthPlane {
    pub form: V,
    pub divisor: Z,
}
impl DepthPlane {
    // Encode only the GPU-selected primitive. Its rational depth is recovered
    // from the unrounded plane rather than the quantized comparison key.
    pub fn code(
        &self,
        x: usize,
        y: usize,
        perspective: bool,
        [near, far]: [i64; 2],
    ) -> Result<u16> {
        let [base, dx, dy] = &self.form;
        let value = base + dx * x + dy * y;
        let (n, d) = if perspective {
            (self.divisor.clone(), &self.divisor - value)
        } else {
            (value + &self.divisor * i64::MIN, self.divisor.clone())
        };
        let offset = &n - &d * near;
        let span = &d * (Z::from(far) - near);
        if offset.is_negative() || offset > span {
            return Err(Error::new(
                "depth_out_of_range",
                format!("visible pixel ({x},{y}) outside depth_nm"),
            ));
        }
        Ok(((offset * 131070i32 + &span) / (span * 2i32))
            .to_u16()
            .expect("depth code"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normals_clipping_and_signed_depth() {
        let a = [0, 0, 0];
        let b = [1, 0, 0];
        let c = [0, 1, 0];
        assert_eq!(normal([a, b, c]), [128, 128, 255]);
        assert_eq!(normal([a, c, b]), [128, 128, 0]);
        let p = ortho([[0, 0, -5], [4, 0, 3], [0, 4, -5]], [0, 0], 1).unwrap();
        let d = DepthPlane {
            form: p.numerator,
            divisor: p.denominator,
        };
        assert_eq!(d.code(0, 0, false, [-4, 2]).unwrap(), 0);
        assert_eq!(d.code(3, 0, false, [-4, 2]).unwrap(), 65535);
        assert_eq!(
            d.code(0, 0, false, [-3, 2]).unwrap_err().code,
            "depth_out_of_range"
        );
    }
    #[test]
    fn reject_degenerate_lens() {
        let make = |q, clip, focal| {
            Camera::new(Perspective {
                eye_nm: [0; 3],
                principal: [10, 20],
                units_per_px: 1,
                focal,
                clip_nm: clip,
                rotation_xyzw: q,
            })
        };
        let id = [0, 0, 0, 1];
        assert!(make([0; 4], [1, 2], 1).is_err());
        assert!(make(id, [0, 2], 1).is_err());
        assert!(make(id, [2, 2], 1).is_err());
        assert!(make(id, [1, 2], 0).is_err());
        assert!(make(id, [1, 2], 1).is_ok());
    }
}
