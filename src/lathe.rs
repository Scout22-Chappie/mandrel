//! Rotate a simple, counter-clockwise meridian around local +Y. A profile
//! either closes through one axis edge or runs around a through bore.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    stock::{Surface, count},
};
use serde::Deserialize;

#[derive(Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePoint {
    pub r: Q,
    pub y: Q,
    #[serde(default)]
    pub fillet: Q,
    // The outgoing edge is an optical surface of revolution whose sphere
    // center is on the axis. One end of the meridian must be its pole.
    #[serde(default)]
    pub spherical: bool,
}

#[derive(Clone, Copy)]
pub struct Corner {
    pub entry: V2,
    pub exit: V2,
    pub center: V2,
    pub turn: Q,
    pub trim: Q,
}

impl Corner {
    pub fn new(prev: V2, p: V2, next: V2, radius: Q, index: usize) -> Result<Self> {
        let a = (p - prev).normalize();
        let b = (next - p).normalize();
        let turn = a.perp_dot(b).atan2(a.dot(b));
        if !turn.is_finite() || a.perp_dot(b) == ZERO {
            return Err(Error::new(
                "invalid_polygon",
                format!("point {index} is repeated or collinear"),
            ));
        }
        let trim = radius * (turn.abs() * MID).tan();
        let entry = p - a * trim;
        let exit = p + b * trim;
        let center = entry + a.perp() * radius * turn.signum();
        Ok(Self {
            entry,
            exit,
            center,
            turn,
            trim,
        })
    }
}

// Each band keeps distinct incoming/outgoing normals at unrounded corners.
struct Band {
    a: V2,
    b: V2,
    na: V2,
    nb: V2,
    disk: bool,
}
fn arc(out: &mut Vec<Band>, corner: Corner, steps: u32, disk: bool) {
    let mut a = corner.entry;
    let normal = |p: V2| (p - corner.center).normalize() * corner.turn.signum();
    for k in 1..=steps {
        let angle = corner.turn * q(k) / q(steps);
        let b = if k == steps {
            corner.exit
        } else {
            corner.center + V2::from_angle(angle).rotate(corner.entry - corner.center)
        };
        out.push(Band {
            a,
            b,
            na: normal(a),
            nb: normal(b),
            disk,
        });
        a = b;
    }
}

fn meridian(profile: &[ProfilePoint], steps: u32) -> Result<Vec<Band>> {
    let len = profile.len();
    if !(3..=1024).contains(&len) {
        return Err(Error::new(
            "invalid_profile",
            "expected 3..=1024 profile points",
        ));
    }
    let p: Vec<_> = profile.iter().map(|q| V2::new(q.r, q.y)).collect();
    let solid = p[0].x == ZERO;
    let mut corners = Vec::new();
    for (i, q) in profile.iter().enumerate() {
        let pole = solid && (i == 0 || i == len - 1);
        if !p[i].is_finite()
            || !q.fillet.is_finite()
            || q.fillet < ZERO
            || (pole && (q.r != ZERO || q.fillet != ZERO))
            || (!pole && q.r <= ZERO)
        {
            return Err(Error::new(
                "invalid_profile",
                format!(
                    "profile[{i}]: finite (r,y), fillet >= 0 and r > 0 required; only the first and last points may form an unfilleted axis pair"
                ),
            ));
        }
        let prev = (i + len - 1) % len;
        corners.push(Corner::new(p[prev], p[i], p[(i + 1) % len], q.fillet, i)?);
    }
    simple_loop(&p)?;
    let mut bands = Vec::new();
    for i in 0..len {
        let j = (i + 1) % len;
        let a = corners[i].exit;
        let b = corners[j].entry;
        let disk = a.x == ZERO || b.x == ZERO;
        if corners[i].trim + corners[j].trim >= (p[j] - p[i]).length() {
            return Err(Error::new(
                "invalid_fillet",
                format!("fillet cuts consume profile edge {i}-{j}"),
            ));
        }
        if profile[i].spherical {
            if !disk
                || a.x == b.x
                || a.y == b.y
                || profile[i].fillet != ZERO
                || profile[j].fillet != ZERO
            {
                return Err(Error::new(
                    "invalid_profile",
                    format!(
                        "spherical edge {i}-{j} requires one pole, distinct heights and no endpoint fillets"
                    ),
                ));
            }
            let center = V2::new(
                ZERO,
                (b.length_squared() - a.length_squared()) / (TWO * (b.y - a.y)),
            );
            let (u, v) = (a - center, b - center);
            if u.y * v.y < ZERO {
                return Err(Error::new(
                    "invalid_profile",
                    format!("spherical edge {i}-{j} extends beyond the equator"),
                ));
            }
            let turn = u.perp_dot(v).atan2(u.dot(v));
            arc(
                &mut bands,
                Corner {
                    entry: a,
                    exit: b,
                    center,
                    turn,
                    trim: ZERO,
                },
                steps,
                true,
            );
        } else if a.x > ZERO || b.x > ZERO {
            let normal = -(b - a).normalize().perp();
            bands.push(Band {
                a,
                b,
                na: normal,
                nb: normal,
                disk,
            });
        }
        if profile[j].fillet > ZERO {
            arc(&mut bands, corners[j], steps, false);
        }
    }
    let mut boundary: Vec<_> = bands.iter().map(|band| band.a).collect();
    if solid {
        boundary.push(p[len - 1]);
    }
    if boundary
        .iter()
        .enumerate()
        .any(|(i, q)| q.x <= ZERO && !(solid && (i == 0 || i + 1 == boundary.len())))
    {
        return Err(Error::new(
            "invalid_fillet",
            "rounded profile touches or crosses the axis",
        ));
    }
    // Arc chords can hit a nonadjacent edge even when all individual cuts fit.
    simple_loop(&boundary)?;
    Ok(bands)
}

pub fn build(profile: &[ProfilePoint], segments: u32, steps: u32) -> Result<Surface> {
    count("segments", segments, 3)?;
    if !(1..=64).contains(&steps) {
        return Err(Error::new(
            "invalid_count",
            "fillet_segments must be 1..=64",
        ));
    }
    let bands = meridian(profile, steps)?;
    let mut mesh = Surface::default();
    let dirs: Vec<_> = (0..segments).map(|k| radial(k, segments)).collect();
    let mut rings = Vec::new();
    let mut points = Vec::new();
    for p in bands
        .iter()
        .map(|s| s.a)
        .chain((profile[0].r == ZERO).then(|| bands.last().unwrap().b))
    {
        let start = points.len() as u32;
        let axis = V3::Y * p.y;
        if p.x == ZERO {
            points.push(axis);
        } else {
            points.extend(dirs.iter().map(|&d| axis + d * p.x));
        }
        rings.push(start);
    }
    if profile[0].r != ZERO {
        rings.push(0);
    }
    // Adjacent bands of similar circumference share one arc-length chart.
    // Planar caps include the entire spherical section, with no polar seam.
    let mut first = 0;
    let straight = |s: &Band| s.na.y == ZERO && s.nb.y == ZERO;
    let mut key = 0;
    while first < bands.len() {
        let start = &bands[first];
        let mut end = first + 1;
        let (mut lo, mut hi) = (start.a.x.min(start.b.x), start.a.x.max(start.b.x));
        let planar = start.disk || hi > lo * (q(16) / q(10));
        if start.disk {
            while end < bands.len()
                && bands[end].disk
                && bands[end].a.x != ZERO
                && (bands[end].b.x - bands[end].a.x).signum() == (start.b.x - start.a.x).signum()
            {
                end += 1;
            }
        } else if !planar {
            while end < bands.len() && !bands[end].disk && straight(start) == straight(&bands[end])
            {
                let r = bands[end].b.x;
                if hi.max(r) > lo.min(r) * (q(145) / q(100)) {
                    break;
                }
                lo = lo.min(r);
                hi = hi.max(r);
                end += 1;
            }
        }
        let sectors = if planar || segments < 12 { 1 } else { 4 };
        let stride = (lo + hi) * (PI / q(segments)).sin();
        let mut v = ZERO;
        for k in first..end {
            let band = &bands[k];
            let next_v = v + band.a.distance(band.b);
            let [base, top] = [rings[k], rings[k + 1]];
            for i in 0..segments {
                let j = (i + 1) % segments;
                let col = |idx: u32, p: V2| if p.x == ZERO { 0 } else { idx };
                let indices = [
                    base + col(i, band.a),
                    top + col(i, band.b),
                    top + col(j, band.b),
                    base + col(j, band.a),
                ];
                let avg = (dirs[i as usize] + dirs[j as usize]).normalize();
                let n = |normal: V2, idx: u32, p: V2| {
                    let d = if p.x == ZERO { avg } else { dirs[idx as usize] };
                    d * normal.x + V3::Y * normal.y
                };
                let ns = [
                    n(band.na, i, band.a),
                    n(band.nb, i, band.b),
                    n(band.nb, j, band.b),
                    n(band.na, j, band.a),
                ];
                let sector = i * sectors / segments;
                let uv = if planar {
                    indices.map(|idx| {
                        let p = points[idx as usize];
                        V2::new(p.x, p.z)
                    })
                } else {
                    let u = q(i - (sector * segments).div_ceil(sectors));
                    [
                        V2::new(u * stride, v),
                        V2::new(u * stride, next_v),
                        V2::new((u + ONE) * stride, next_v),
                        V2::new((u + ONE) * stride, v),
                    ]
                };
                let mut emit = |s: [usize; 3]| {
                    mesh.mapped(
                        s.map(|q| indices[q]),
                        s.map(|q| ns[q]),
                        key + sector,
                        s.map(|q| uv[q]),
                    );
                    mesh.triangles.last_mut().unwrap().machined = band.a.x != band.b.x
                        && band.a.y != band.b.y
                        && ((band.na == band.nb && !band.disk) || (steps == 1 && !band.disk));
                };
                if band.b.x != ZERO {
                    emit([0, 1, 2]);
                }
                if band.a.x != ZERO {
                    emit([0, 2, 3]);
                }
            }
            v = next_v;
        }
        key += sectors;
        first = end;
    }
    mesh.positions = points;
    Ok(mesh)
}
