use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::Mesh,
};
use serde::Deserialize;

fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_field", e.to_string())
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub origin_mm: V3,
    pub cell_mm: Q,
    pub edge_mm: Q,
    samples: Vec<Vec<Vec<Q>>>,
}
impl Volume {
    pub fn build(&self) -> Result<Mesh> {
        let s = &self.samples;
        if !self.origin_mm.is_finite()
            || self.cell_mm <= ZERO
            || !((q(8) / q(10))..=TWO).contains(&(self.edge_mm / self.cell_mm))
            || s.len() < 3
            || s[0].len() < 3
            || s[0][0].len() < 3
        {
            return Err(bad("invalid voxel dimensions or spacing"));
        }
        let dims = [s[0][0].len() - 1, s[0].len() - 1, s.len() - 1];
        if s.iter().any(|z| {
            z.len() != dims[1] + 1
                || z.iter()
                    .any(|y| y.len() != dims[0] + 1 || y.iter().any(|x| !x.is_finite()))
        }) || !s.iter().flatten().flatten().any(|&v| v < ZERO)
        {
            return Err(bad("expected rectangular signed volume"));
        }
        crate::sdf::voxels(self.clone(), dims)
    }
    pub fn sample(&self, p: V3) -> (Q, V3) {
        let grid = (p - self.origin_mm) / self.cell_mm;
        let s = &self.samples;
        let mut d = ZERO;
        let mut g = V3::ZERO;
        let dims = [s[0][0].len(), s[0].len(), s.len()];
        // Extend the outermost trilinear cell for Newton iterates at the boundary.
        let b = std::array::from_fn::<_, 3, _>(|i| {
            (grid[i].floor().int().max(0) as usize).min(dims[i] - 2)
        });
        let t = grid - V3::from_array(b.map(q));
        for k in 0..8 {
            let o = [k & 1, (k >> 1) & 1, k >> 2];
            let f = s[b[2] + o[2]][b[1] + o[1]][b[0] + o[0]];
            let sign = V3::from_array(o.map(|i| TWO * q(i) - ONE));
            let w = (t - V3::splat(MID)) * sign + V3::splat(MID);
            d += (w.x * w.y * w.z) * f;
            g += sign * V3::new(w.y * w.z, w.z * w.x, w.x * w.y) * f;
        }
        (d, g / self.cell_mm)
    }
}
