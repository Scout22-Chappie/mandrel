use super::*;

// A cubic span can be explicitly Bezier, or use Catmull-Rom handles.
#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Knot {
    at: V,
    radius: Q,
    #[serde(default = "one")]
    flat: Q,
    incoming: Option<V>,
    outgoing: Option<V>,
}
fn one() -> Q {
    ONE
}
struct Span {
    a: V,
    b: V,
    c: V,
    d: V,
    r: Q,
    dr: Q,
    f: Q,
    df: Q,
    lo: V,
    hi: V,
    lower: Q,
    outer: Q,
}
pub(super) struct Tube {
    spans: Vec<Span>,
    axis: V,
    lo: V,
    hi: V,
    scale: Q,
}
impl Tube {
    pub fn new(knots: &[Knot], axis: V) -> Result<Self> {
        if knots.len() < 2
            || knots.windows(2).any(|w| w[0].at == w[1].at)
            || knots
                .iter()
                .any(|k| !(ZERO < k.flat && k.flat <= ONE && k.radius > ZERO))
        {
            return Err(bad(
                "tube needs distinct knots, positive radius and 0 < flat <= 1",
            ));
        }
        let mut spans = vec![];
        let mut lo = V::splat(Q::MAX);
        let mut hi = -lo;
        let mut scale = ONE;
        for (i, w) in knots.windows(2).enumerate() {
            let a = w[0].at;
            let z = w[1].at;
            let u = w[0]
                .outgoing
                .unwrap_or_else(|| a + (z - knots[i.saturating_sub(1)].at) / num(6));
            let v = w[1]
                .incoming
                .unwrap_or_else(|| z - (knots[(i + 2).min(knots.len() - 1)].at - a) / num(6));
            let outer = w[0].radius.max(w[1].radius);
            let lower = w[0].flat.min(w[1].flat);
            let min = a.min(u).min(v).min(z);
            let max = a.max(u).max(v).max(z);
            spans.push(Span {
                a,
                b: num(3) * (u - a),
                c: num(3) * (a - TWO * u + v),
                d: z - a + num(3) * (u - v),
                r: w[0].radius,
                dr: w[1].radius - w[0].radius,
                f: w[0].flat,
                df: w[1].flat - w[0].flat,
                lo: min,
                hi: max,
                lower,
                outer,
            });
            lo = lo.min(min - outer);
            hi = hi.max(max + outer);
            scale = scale.min(lower);
        }
        Ok(Self {
            spans,
            axis,
            lo,
            hi,
            scale,
        })
    }
    pub fn outside(&self, p: V, limit: Q) -> bool {
        let d = (self.lo - p).max(p - self.hi).max(V::ZERO);
        d.length_squared() * self.scale * self.scale > limit.max(ZERO).powi(2)
    }
    pub fn sample(&self, p: V) -> Sample {
        let mut best = Sample(Q::MAX, V::ZERO);
        for span in &self.spans {
            let gap = (span.lo - p).max(p - span.hi).max(V::ZERO).length() - span.outer;
            if gap * if gap > ZERO { span.lower } else { ONE } >= best.0 {
                continue;
            }
            span.eval(p, self.axis, &mut best);
        }
        best
    }
}
impl Span {
    fn eval(&self, p: V, n: V, best: &mut Sample) {
        // Differentiate the swept spheroid envelope with respect to its
        // station. At a minimizing station the remaining gradient in world
        // space is just the partial derivative with the station held fixed.
        let at = |t: Q| {
            let q = p - self.a - t * (self.b + t * (self.c + t * self.d));
            let tangent = self.b + t * (TWO * self.c + t * num(3) * self.d);
            let m = t * t * (num(3) - TWO * t);
            let dm = num(6) * t * (ONE - t);
            let r = self.r + self.dr * m;
            let f = self.f + self.df * m;
            let z = n.dot(q);
            let xy = q - z * n;
            let len = (xy.length_squared() * f * f + z * z).sqrt();
            let g = if len > ZERO {
                (xy * f * f + z * n) / len
            } else {
                V::ZERO
            };
            let slope = -g.dot(tangent) + dm * (self.df * (g.dot(xy) / f - r) - f * self.dr);
            (Sample(len - r * f, g), slope)
        };
        let (a, mut dl) = at(ZERO);
        if a.0 < best.0 {
            *best = a
        }
        for k in 1..=6 {
            let mut l = num(k - 1) / num(6);
            let mut h = num(k) / num(6);
            let (b, dh) = at(h);
            if k == 6 && b.0 < best.0 {
                *best = b
            }
            if dl <= ZERO && dh >= ZERO {
                let (mut left, mut right) = (dl, dh);
                for _ in 0..22 {
                    let t = if right - left > (num(1) / num(10000000000000000u128)) {
                        l + (h - l)
                            * (-left / (right - left)).clamp(num(12) / num(100), num(88) / num(100))
                    } else {
                        (l + h) * MID
                    };
                    let (s, d) = at(t);
                    if s.0 < best.0 {
                        *best = s
                    }
                    if d.abs() < (num(1) / num(10000000000u128))
                        || h - l < (num(1) / num(10000000000u128))
                    {
                        break;
                    }
                    if d > ZERO {
                        h = t;
                        right = d
                    } else {
                        l = t;
                        left = d
                    }
                }
            }
            dl = dh;
        }
    }
}
pub(super) fn height(p: &[U], x: Q) -> (Q, Q) {
    if x <= p[0].x {
        return (p[0].y, ZERO);
    }
    if x >= p[p.len() - 1].x {
        return (p[p.len() - 1].y, ZERO);
    }
    let i = p.partition_point(|v| v.x < x) - 1;
    let slope = |i: usize| {
        if i == 0 || i + 1 == p.len() {
            return ZERO;
        }
        let a = p[i] - p[i - 1];
        let b = p[i + 1] - p[i];
        if a.y * b.y <= ZERO {
            return ZERO;
        }
        TWO / (a.x / a.y + b.x / b.y)
    };
    let v = p[i + 1] - p[i];
    let t = (x - p[i].x) / v.x;
    let a = slope(i) * v.x;
    let b = slope(i + 1) * v.x;
    let c = num(3) * v.y - TWO * a - b;
    let d = a + b - TWO * v.y;
    (
        p[i].y + t * (a + t * (c + t * d)),
        (a + t * (TWO * c + num(3) * d * t)) / v.x,
    )
}
