//! Matched rings along local Y. A closed cubic interpolant or eight
//! tangent arc/line spans define the circumferential direction. Monotone
//! Hermite interpolation in the other direction keeps planar bearing lands.
use crate::fixed::*;
use crate::{
    assembly::Anchor,
    error::{Error, Result},
    mesh::{Mesh, count},
};
#[derive(Clone, Copy)]
struct Sample {
    point: V2,
    normal: V2,
}
use serde::Deserialize;

#[derive(Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Station {
    y: Q,
    #[serde(default)]
    center: V2,
    #[serde(default)]
    twist_deg: Q,
    size: Option<V2>,
    radius: Option<Q>,
    points: Option<Vec<V2>>,
}

impl Station {
    pub fn anchor(&self, sign: Q) -> Anchor {
        let axis = V2::from_angle(self.twist_deg.to_radians());
        Anchor {
            origin: V3::new(self.center.x, self.y, self.center.y),
            normal: (V3::Y * sign),
            tangent: V3::new(axis.x, ZERO, axis.y),
        }
    }

    fn point(&self, p: V2) -> V2 {
        self.center + V2::from_angle(self.twist_deg.to_radians()).rotate(p)
    }
    fn ring(&self, k: usize) -> Result<Vec<Sample>> {
        if !self.y.is_finite() || !self.center.is_finite() || !self.twist_deg.is_finite() {
            return Err(Error::new(
                "invalid_loft",
                "expected finite y, center and angle",
            ));
        }
        let mut out = Vec::new();
        let mut add = |point: V2, normal: V2| {
            out.push(Sample {
                point: self.point(point),
                normal: V2::from_angle(self.twist_deg.to_radians()).rotate(normal),
            });
        };
        match (&self.points, self.size, self.radius) {
            (None, Some(size), Some(r))
                if size.is_finite() && r > ZERO && TWO * r < size.min_element() =>
            {
                let h = size * MID - V2::splat(r);
                let corners = [h, V2::new(-h.x, h.y), -h, V2::new(h.x, -h.y)];
                let axes = [V2::X, V2::Y, -V2::X, -V2::Y];
                for i in 0..4 {
                    let next = (i + 1) % 4;
                    for j in 0..k {
                        let n = axes[i].rotate(V2::from_angle(RIGHT * q(j) / q(k)));
                        add(corners[i] + r * n, n);
                    }
                    for j in 0..k {
                        let n = axes[next];
                        add(corners[i].lerp(corners[next], q(j) / q(k)) + r * n, n);
                    }
                }
            }
            (Some(points), None, None)
                if (3..=64).contains(&points.len()) && points.iter().all(|p| p.is_finite()) =>
            {
                simple_loop(points)?;
                let m = points.len();
                for i in 0..m {
                    let [a, b, c, d] = [i + m - 1, i, i + 1, i + 2].map(|j| points[j % m]);
                    let s = MID * (c - a);
                    let t = MID * (d - b);
                    for j in 0..k {
                        let (p, v) = cubic(b, c, s, t, q(j) / q(k));
                        add(p, -v.perp().normalize());
                    }
                }
            }
            _ => {
                return Err(Error::new(
                    "invalid_loft",
                    "section needs size and positive radius < width divided by two, or 3..64 ordered spline points",
                ));
            }
        }
        Ok(out)
    }
}

// Position and exact derivative in local parameter t.
fn cubic(p: V2, end: V2, a: V2, b: V2, t: Q) -> (V2, V2) {
    let c = q(3) * (end - p) - TWO * a - b;
    let d = a + b - TWO * (end - p);
    (
        p + t * (a + t * (c + t * d)),
        a + t * (TWO * c + t * q(3) * d),
    )
}

fn slope(a: Q, b: Q, h: Q, k: Q) -> Q {
    if a * b <= ZERO {
        ZERO
    } else {
        q(3) * (h + k) / ((h + TWO * k) / a + (k + TWO * h) / b)
    }
}
pub fn build(stations: &[Station], segments: u32, steps: u32) -> Result<Mesh> {
    if !(2..=128).contains(&stations.len()) || stations.windows(2).any(|p| p[0].y >= p[1].y) {
        return Err(Error::new(
            "invalid_loft",
            "expected 2..128 stations in increasing y order",
        ));
    }
    count("loft segments", segments, 2)?;
    count("loft steps", steps, 2)?;
    let k = segments as usize;
    let strips = stations[0].points.as_ref().map_or(8, Vec::len);
    if strips * k > 1024
        || steps > 128
        || stations
            .iter()
            .any(|p| p.points.as_ref().map(Vec::len) != stations[0].points.as_ref().map(Vec::len))
    {
        return Err(Error::new(
            "invalid_loft",
            "profiles must match, with at most 1024 samples/ring and 128 steps/span",
        ));
    }
    let mut rings = Vec::new();
    for (i, s) in stations.iter().enumerate() {
        rings.push(s.ring(k).map_err(|mut e| {
            e.message = format!("section {i}: {}", e.message);
            e
        })?);
    }
    let last = rings.len() - 1;
    let n = k * strips;
    let delta = |i: usize| stations[i + 1].y - stations[i].y;
    let secant = |i: usize, j: usize| (rings[i + 1][j].point - rings[i][j].point) / delta(i);
    let velocity = |i: usize, j: usize| {
        if i == 0 {
            return secant(0, j);
        }
        if i == last {
            return secant(i - 1, j);
        }
        let (a, b, h, l) = (secant(i - 1, j), secant(i, j), delta(i - 1), delta(i));
        V2::new(slope(a.x, b.x, h, l), slope(a.y, b.y, h, l))
    };
    let mut m = Mesh::default();
    let mut normals = Vec::new();
    let mut positions = Vec::new();
    let mut rows = Vec::new();
    for i in 0..last {
        let h = delta(i);
        for t in 0..=steps {
            if t == 0 && i > 0 {
                continue;
            }
            let u = q(t) / q(steps);
            let y = stations[i].y + u * h;
            let mut contour = Vec::with_capacity(n);
            for j in 0..n {
                let (a, b) = (rings[i][j], rings[i + 1][j]);
                let (p, v) = cubic(
                    a.point,
                    b.point,
                    h * velocity(i, j),
                    h * velocity(i + 1, j),
                    u,
                );
                let normal = a.normal.lerp(b.normal, u).normalize();
                let ns = V3::new(normal.x, -normal.dot(v) / h, normal.y).normalize();
                if !ns.is_finite() {
                    return Err(Error::new(
                        "invalid_loft",
                        format!("singular tangent on section {i}, sample {j}"),
                    ));
                }
                normals.push(ns);
                contour.push(p);
                positions.push(V3::new(p.x, y, p.y));
            }
            simple_loop(&contour).map_err(|e| {
                Error::new("invalid_loft", format!("span {i} step {t}: {}", e.message))
            })?;
            rows.push(contour);
        }
    }
    let index = |r: usize, j: usize| r * n + j % n;
    // Resolve the motion of a shrinking shoulder in the moving strip frame.
    // Tangential motion shifts its center, only the perpendicular component
    // of the displacement contributes to UV height.
    // Split each quadrant into two. Restart long wandering ribbons at
    // station boundaries so empty space in the chart does not eat density.
    let band = steps as usize * 4;
    let bands = ((last * steps as usize).div_ceil(band)) as u32;
    let mut chart = 2;
    for step in 0..strips {
        let divisions = if stations[0].size.is_some() && step % 2 == 0 {
            2
        } else {
            1
        };
        for j in 0..divisions {
            let first = step * k + j * k / divisions;
            let k = (j + 1) * k / divisions - j * k / divisions;
            let mut center = V2::ZERO;
            let mut prev = Vec::new();
            for (r, points) in rows.iter().enumerate() {
                let mut arc = vec![ZERO];
                let mut advance = V2::ZERO;
                for j in first..first + k {
                    arc.push(*arc.last().unwrap() + points[j].distance(points[(j + 1) % n]));
                    if r > 0 {
                        let [a, b, c, d] = [
                            index(r - 1, j),
                            index(r - 1, j + 1),
                            index(r, j),
                            index(r, j + 1),
                        ]
                        .map(|i| positions[i]);
                        let transverse = ((b - a) + (d - c)).normalize();
                        let step = ((c - a) + (d - b)) * MID;
                        advance += V2::new(step.dot(transverse), step.cross(transverse).length());
                    }
                }
                center += advance / q(k);
                let midpoint = arc[k] * MID;
                let uv: Vec<_> = arc
                    .iter()
                    .map(|d| center + V2::new(*d - midpoint, ZERO))
                    .collect();
                if r > 0 {
                    for j in 0..k {
                        let ids = [
                            index(r - 1, first + j),
                            index(r, first + j),
                            index(r, first + j + 1),
                            index(r - 1, first + j + 1),
                        ];
                        let tex = [prev[j], uv[j], uv[j + 1], prev[j + 1]];
                        for t in [[0, 1, 2], [0, 2, 3]] {
                            m.mapped(
                                t.map(|i| ids[i] as u32),
                                t.map(|i| normals[ids[i]]),
                                chart + ((r - 1) / band) as u32,
                                t.map(|i| tex[i]),
                            );
                            m.triangles.last_mut().unwrap().panel = (step + 1) as u8;
                        }
                    }
                }
                prev = uv;
            }
            chart += bands;
        }
    }
    m.positions = positions;
    for (s, row, sign) in [(0, 0, -ONE), (last, rows.len() - 1, ONE)] {
        crate::cut::cap(&mut m, (row * n) as u32, n as u32, stations[s].y, sign)?;
    }
    m.ports = Some([stations[0].anchor(-ONE), stations[last].anchor(ONE)]);
    Ok(m)
}
