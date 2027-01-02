use crate::fixed::*;
use crate::{
    error::{Error, Result},
    stock::Surface,
};
use serde::Deserialize;
use std::path::PathBuf;

fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_field", e.to_string())
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Height {
    size: V2,
    thickness: Q,
    amplitude: Q,
    samples: Option<Vec<Vec<Q>>>,
    image: Option<PathBuf>,
    bend_radius: Option<Q>,
}
fn read_image(path: &PathBuf) -> Result<Vec<Vec<Q>>> {
    use crate::texel::{Image, Sample, UNIT};
    let img = Image::decode(&std::fs::read(path).map_err(|e| Error::file(path, e))?)?;
    if img.n != 1 {
        return Err(bad("height requires grayscale PNG or R EXR"));
    }
    let mut data = Vec::with_capacity(img.h as usize);
    for (y, row) in img.pixels.chunks_exact(img.w as usize).enumerate().rev() {
        let mut line = Vec::with_capacity(row.len());
        for (x, p) in row.iter().enumerate() {
            line.push(match img.kind {
                Sample::Unorm8 => q(p[0]) / q(255),
                Sample::Unorm16 => q(p[0]) / q(65535),
                kind => {
                    q(kind
                        .fixed(p[0])
                        .ok_or_else(|| bad(format!("height ({x},{y}) outside Q31.32")))?)
                        / q(UNIT)
                }
            });
        }
        data.push(line)
    }
    Ok(data)
}
impl Height {
    pub fn build(&self) -> Result<Surface> {
        let png;
        let rows = match (&self.samples, &self.image) {
            (Some(v), None) => v,
            (None, Some(path)) => {
                png = read_image(path)?;
                &png
            }
            _ => return Err(bad("expected samples or image")),
        };
        if !self.size.is_finite()
            || self.size.min_element() <= ZERO
            || !self.thickness.is_finite()
            || self.thickness <= ZERO
            || !self.amplitude.is_finite()
            || rows.len() < 2
            || rows[0].len() < 2
            || rows.iter().any(|r| {
                r.len() != rows[0].len()
                    || r.iter()
                        .any(|&v| !v.is_finite() || v * self.amplitude + self.thickness <= ZERO)
            })
            || self
                .bend_radius
                .is_some_and(|r| !r.is_finite() || r <= self.thickness || self.size.x / r >= TAU)
        {
            return Err(bad(
                "expected positive closed relief and rectangular samples",
            ));
        }
        let (nx, ny) = (rows[0].len(), rows.len());
        let mut mesh = Surface::default();
        let mut coords = vec![];
        let mut world = vec![];
        for (j, row) in rows.iter().enumerate() {
            for (i, &v) in row.iter().enumerate() {
                let p = self.size * (V2::new(q(i) / q(nx - 1), q(j) / q(ny - 1)) - V2::splat(MID));
                for z in [v * self.amplitude, -self.thickness] {
                    coords.push(p.extend(z));
                    world.push(if let Some(r) = self.bend_radius {
                        let (s, c) = (p.x / r).sin_cos();
                        V3::new((r + z) * s, p.y, (r + z) * c - r)
                    } else {
                        p.extend(z)
                    });
                }
            }
        }
        let mut quad = |a, b, c, d, key| {
            for t in [[a, b, c], [a, c, d]] {
                let [p, q, r] = t.map(|i: u32| world[i as usize]);
                let n = (q - p).cross(r - p).normalize();
                mesh.mapped(
                    t,
                    [n; 3],
                    key,
                    t.map(|i| {
                        let v = coords[i as usize];
                        match key {
                            0 | 1 => v.truncate(),
                            2 | 3 => V2::new(v.x, v.z),
                            _ => V2::new(v.y, v.z),
                        }
                    }),
                );
            }
        };
        for j in 0..ny - 1 {
            for i in 0..nx - 1 {
                let a = ((j * nx + i) * 2) as u32;
                let b = a + 2;
                let d = a + 2 * nx as u32;
                let c = d + 2;
                quad(a, b, c, d, 0);
                quad(a + 1, d + 1, c + 1, b + 1, 1);
                if j == 0 {
                    quad(b, a, a + 1, b + 1, 2)
                }
                if j + 2 == ny {
                    quad(d, c, c + 1, d + 1, 3)
                }
                if i == 0 {
                    quad(a, d, d + 1, a + 1, 4)
                }
                if i + 2 == nx {
                    quad(c, b, b + 1, c + 1, 5)
                }
            }
        }
        mesh.positions = world;
        Ok(mesh)
    }
}
