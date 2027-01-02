//! Rolling-ball bevels on prisms. The contour tangent points at a convex
//! corner converge to a single cap vertex. Reentrant corners grow instead.
use crate::{
    error::{Error, Result},
    fixed::*,
    lathe::{self, Corner, ProfilePoint},
    stock::{Surface, positive, triangulate},
};

use serde::Deserialize;

#[derive(Clone, Copy)]
pub struct Bevel {
    pub radius: Q,
    pub segments: u32,
}
impl<'de> Deserialize<'de> for Bevel {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Input {
            radius: Q,
            segments: Option<u32>,
            tolerance: Option<Q>,
        }
        let Input {
            radius,
            segments,
            tolerance,
        } = Input::deserialize(d)?;
        let segments = match (segments, tolerance) {
            (Some(n), None) => n,
            (None, Some(e)) if e > ZERO && radius > ZERO => {
                // Sagitta r*(1-cos(theta/2)), quarter-circle rolling profile.
                let n = if e >= radius {
                    ONE
                } else {
                    ((RIGHT * MID) / (ONE - e / radius).acos()).ceil()
                };
                if n > q(64) {
                    return Err(D::Error::custom("bevel tolerance requires >64 segments"));
                }
                n.int() as u32
            }
            _ => {
                return Err(D::Error::custom(
                    "bevel requires segments or positive tolerance, exclusively",
                ));
            }
        };
        Ok(Self { radius, segments })
    }
}
impl Bevel {
    fn check(self, height: Q) -> Result<()> {
        positive("bevel.radius", self.radius)?;
        if TWO * self.radius >= height || !(1..=64).contains(&self.segments) {
            return Err(Error::new(
                "invalid_bevel",
                format!("expected 2 * radius < height {height} and 1..=64 segments"),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Socket {
    radius: Q,
    depth: Q,
    chamfer: Q,
}
pub fn cylinder(
    radius: Q,
    height: Q,
    n: u32,
    wall: Option<Q>,
    bevel: Option<Bevel>,
    socket: Option<Socket>,
) -> Result<Surface> {
    positive("radius", radius)?;
    positive("height", height)?;
    if let Some(b) = bevel {
        b.check(height)?;
    }
    let cut = bevel.map_or(ZERO, |b| b.radius);
    let hole = match wall {
        Some(w) => {
            positive("wall", w)?;
            if w >= radius || w <= TWO * cut {
                return Err(Error::new(
                    "invalid_bevel",
                    "wall must exceed both cuts and be smaller than radius",
                ));
            }
            radius - w
        }
        None if cut >= radius => {
            return Err(Error::new(
                "invalid_bevel",
                "bevel consumes the cylinder cap",
            ));
        }
        None => ZERO,
    };
    let h = height * MID;
    let profile = [(hole, -h), (radius, -h), (radius, h), (hole, h)].map(|(r, y)| ProfilePoint {
        r,
        y,
        fillet: if r == ZERO { ZERO } else { cut },
        spherical: false,
    });
    let mut mesh = lathe::build(&profile, n, bevel.map_or(1, |b| b.segments))?;
    if let Some(s) = socket {
        positive("socket.radius", s.radius)?;
        positive("socket.depth", s.depth)?;
        positive("socket.chamfer", s.chamfer)?;
        if wall.is_some()
            || !n.is_multiple_of(6)
            || s.radius + s.chamfer >= radius - cut
            || s.depth >= height
            || s.chamfer >= s.depth
        {
            return Err(Error::new(
                "invalid_socket",
                "expected a solid cylinder with segments divisible by 6, mouth inside flat cap and chamfer < depth < height",
            ));
        }
        hex_socket(&mut mesh, n, s, h);
    }
    Ok(mesh)
}

// Replace the upper disk fan with a rim, chamfer, six flat walls and a
// blind floor. Each flat shares its endpoints with the adjoining flat.
fn hex_socket(mesh: &mut Surface, n: u32, s: Socket, h: Q) {
    let disk = mesh.charts.last().unwrap().0;
    let keep = mesh.triangles.len() - n as usize;
    mesh.triangles.truncate(keep);
    mesh.charts.truncate(keep);
    mesh.positions.pop();
    let outer = mesh.positions.len() as u32 - n;
    let side = n / 6;
    let phase = |k| radial(k % 6, 6);
    for (r, y) in [
        (s.radius + s.chamfer, h),
        (s.radius, h - s.chamfer),
        (s.radius, h - s.depth),
    ] {
        for k in 0..n {
            let a = k / side;
            let d = phase(a).lerp(phase(a + 1), q(k % side) / q(side));
            mesh.positions.push(d * r + V3::Y * y);
        }
    }
    let pole = mesh.positions.len() as u32;
    mesh.positions.push(V3::Y * (h - s.depth));
    let plane = |v: V3| V2::new(v.x, v.z);
    for i in 0..n {
        let j = (i + 1) % n;
        let inner = -(phase(i / side) + phase(i / side + 1)).normalize();
        for band in 0..3 {
            let first = outer + n * band;
            let indices = [first + i, first + n + i, first + n + j, first + j];
            let pos = indices.map(|v| mesh.positions[v as usize]);
            let normal = match band {
                0 => V3::Y,
                1 => (pos[1] - pos[0]).cross(pos[2] - pos[0]).normalize(),
                _ => inner,
            };
            let uv = if band < 2 {
                pos.map(plane)
            } else {
                let u = s.radius * q(i) / q(side);
                let v = s.radius * q(i + 1) / q(side);
                [
                    V2::new(u, ZERO),
                    V2::new(u, s.depth - s.chamfer),
                    V2::new(v, s.depth - s.chamfer),
                    V2::new(v, ZERO),
                ]
            };
            for f in [[0, 1, 2], [0, 2, 3]] {
                mesh.mapped(
                    f.map(|k| indices[k]),
                    [normal; 3],
                    disk + u32::from(band == 2),
                    f.map(|k| uv[k]),
                );
                mesh.triangles.last_mut().unwrap().machined = band == 1;
            }
        }
        let ids = [pole, outer + 3 * n + j, outer + 3 * n + i];
        mesh.mapped(
            ids,
            [V3::Y; 3],
            disk + 2,
            ids.map(|k| plane(mesh.positions[k as usize])),
        );
    }
}

struct Sample {
    center: V2,
    normal: V2,
    convex: bool,
    first: bool,
}
impl Sample {
    fn at(&self, r: Q, cos: Q) -> V2 {
        self.center + self.normal * r * if self.convex { cos } else { cos - TWO }
    }
}

pub fn prism(points: &[V2], height: Q, b: Bevel, machining: bool) -> Result<Surface> {
    b.check(height)?;
    let r = b.radius;
    let steps = b.segments as usize;
    let n = points.len();
    let p = |i: usize| points[i % n];
    let corners: Vec<_> = (0..n)
        .map(|i| Corner::new(p(i + n - 1), p(i), p(i + 1), r, i))
        .collect::<Result<_>>()?;
    let mut samples = Vec::new();
    let mut cols = Vec::new();
    let mut groups = Vec::new();
    // Carry stock subdivisions through every bevel row. A short-radius
    // blend should never fan across the entire length of a plate.
    let longest = (0..n).map(|i| p(i).distance(p(i + 1))).fold(height, Q::max);
    let pitch = (r * q(16) / q(steps)).min(longest / q(16));
    for (i, c) in corners.iter().enumerate() {
        cols.push(samples.len());
        if (c.trim + corners[(i + 1) % n].trim) >= p(i).distance(p(i + 1)) {
            return Err(Error::new(
                "invalid_bevel",
                format!("rounds consume contour edge {i}"),
            ));
        }
        let start = -(p(i) - p(i + n - 1)).normalize().perp();
        for k in 0..=steps {
            let normal = if k == steps {
                -(p(i + 1) - p(i)).normalize().perp()
            } else {
                V2::from_angle(c.turn * q(k) / q(steps)).rotate(start)
            };
            samples.push(Sample {
                center: c.center,
                normal,
                convex: c.turn > crate::fixed::ZERO,
                first: k == 0,
            });
        }
        if machining {
            let last = samples.last().unwrap();
            let normal = last.normal;
            let a = last.at(r, ZERO);
            let b = corners[(i + 1) % n];
            let end = if b.turn > crate::fixed::ZERO {
                b.center
            } else {
                b.center - TWO * r * normal
            };
            let slices = (a.distance(end) / pitch).ceil();
            if !slices.is_finite() || slices > q(4096) {
                return Err(Error::new(
                    "invalid_bevel",
                    "edge requires more than 4096 bevel intervals",
                ));
            }
            let slices = slices.int() as u32;
            for k in 1..slices {
                samples.push(Sample {
                    center: a.lerp(end, q(k) / q(slices)),
                    normal,
                    convex: true,
                    first: true,
                });
            }
        }
        groups.resize(samples.len(), i * 4 / n);
    }
    let outline: Vec<_> = samples.iter().map(|s| s.at(r, ONE)).collect();
    simple_loop(&outline)?;
    let m = samples.len();
    let mut perimeter = vec![ZERO];
    for i in 0..m {
        perimeter.push(perimeter[i] + outline[i].distance(outline[(i + 1) % m]));
    }
    let mut mesh = Surface::default();
    let mut ids = Vec::new();
    let mut normals = Vec::new();
    let mut lengths = Vec::new();
    let flat = height * MID - r;
    let vertical = if machining {
        (flat * TWO / pitch).ceil()
    } else {
        ONE
    };
    if !vertical.is_finite() || vertical > q(4096) {
        return Err(Error::new(
            "invalid_bevel",
            "side requires more than 4096 bevel intervals",
        ));
    }
    let vertical = vertical.int() as usize;
    let last = steps * 2 + vertical;
    for row in 0..=last {
        let pole = row == 0 || row == last;
        let sign = if row <= steps { -ONE } else { ONE };
        let k = row.abs_diff(row.clamp(steps, steps + vertical));
        let angle = RIGHT * q(k) / q(steps);
        let (sin, cos) = if pole { (ONE, ZERO) } else { angle.sin_cos() };
        let axis = if row > steps && row < steps + vertical {
            flat * (TWO * q(row - steps) / q(vertical) - ONE)
        } else {
            sign * flat
        };
        let y = axis + sign * r * sin;
        lengths.push(axis + sign * angle * r);
        let mut cap = Vec::new();
        let start = mesh.positions.len() as u32;
        for sample in &samples {
            if !pole || !sample.convex || sample.first {
                let q = sample.at(r, cos);
                mesh.positions.push(V3::new(q.x, y, q.y));
                if pole {
                    cap.push(q);
                }
            }
            ids.push(mesh.positions.len() as u32 - 1);
            let d = sample.normal * cos;
            normals.push(V3::new(d.x, sign * sin, d.y));
        }
        if pole && machining {
            mesh.machining_caps.push((start, cap.len() as u32, y, sign));
        } else if pole {
            for mut face in triangulate(&cap)? {
                if row == last {
                    face.swap(1, 2);
                }
                mesh.mapped(
                    face.map(|k| k + start),
                    [V3::Y * sign; 3],
                    u32::from(row == last),
                    face.map(|k| cap[k as usize]),
                );
            }
        }
    }
    for row in 0..last {
        let near_cap = row < steps.div_ceil(2) || row >= last - steps.div_ceil(2);
        for i in 0..m {
            let a = row * m + i;
            let b = row * m + (i + 1) % m;
            let corners = [a, a + m, b + m, b];
            let index = corners.map(|k| ids[k]);
            let ns = corners.map(|k| normals[k]);
            let (key, uv) = if near_cap {
                (
                    u32::from(row > steps),
                    index.map(|k| {
                        let p = mesh.positions[k as usize];
                        V2::new(p.x, p.z)
                    }),
                )
            } else {
                // Break the perimeter at pairs of opposite corners. Long,
                // thin CNC plates should not limit the entire atlas scale.
                let group = groups[i];
                let col = cols[(group * n).div_ceil(4)];
                let u = perimeter[i] - perimeter[col];
                let s = perimeter[i + 1] - perimeter[col];
                let (v, t) = (lengths[row], lengths[row + 1]);
                (
                    2 + group as u32,
                    [V2::new(u, v), V2::new(u, t), V2::new(s, t), V2::new(s, v)],
                )
            };
            for tri in [[0, 1, 2], [0, 2, 3]] {
                let f = tri.map(|k| index[k]);
                if f[0] == f[2] || f[1] == f[2] || f[0] == f[1] {
                    continue;
                }
                let machined = steps == 1 && (near_cap || !samples[(i + 1) % m].first);
                let normal = if machined {
                    let [x, y, z] = f.map(|k| mesh.positions[k as usize]);
                    [(y - x).cross(z - x).normalize(); 3]
                } else {
                    tri.map(|k| ns[k])
                };
                mesh.mapped(f, normal, key, tri.map(|k| uv[k]));
                mesh.triangles.last_mut().unwrap().machined = machined;
            }
        }
    }
    Ok(mesh)
}
