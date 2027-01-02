//! Each joint owns six oriented quad ports. Replace paired ports with
//! four strips, retaining one closed vertex fan even at fork junctions.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::Mesh,
    subdiv::Cage,
};
use serde::Deserialize;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Skeleton {
    nodes: Vec<Node>,
    levels: u8,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    position: V3,
    radius: Q,
    eccentricity: Option<V3>,
    parent: Option<usize>,
}
impl Skeleton {
    pub fn build(&self) -> Result<Mesh> {
        let invalid = |i| {
            Error::new(
                "invalid_skeleton",
                format!(
                    "node {i}: expected positive radii, earlier parent and distinct free ports"
                ),
            )
        };
        if self.nodes.len() < 2 {
            return Err(invalid(0));
        }
        let mut points = vec![];
        let mut faces = vec![];
        let mut ports = vec![[true; 6]; self.nodes.len()];
        let ring = |i: usize, k: usize| {
            [
                [0, 4, 6, 2],
                [1, 3, 7, 5],
                [0, 1, 5, 4],
                [2, 6, 7, 3],
                [0, 2, 3, 1],
                [4, 5, 7, 6],
            ][k]
                .map(|v| i * 8 + v)
        };
        for (i, n) in self.nodes.iter().enumerate() {
            let radii = n.eccentricity.unwrap_or(V3::splat(ONE)) * n.radius;
            if !n.position.is_finite()
                || !radii.is_finite()
                || radii.min_element() <= ZERO
                || n.radius <= ZERO
                || (i == 0) != n.parent.is_none()
            {
                return Err(invalid(i));
            }
            for j in 0..8 {
                points.push(
                    n.position
                        + radii
                            * V3::from_array(
                                [j & 1, (j >> 1) & 1, j >> 2].map(|v| TWO * q(v) - ONE),
                            ),
                );
            }
            if let Some(p) = n.parent {
                if p >= i {
                    return Err(invalid(i));
                }
                let d = n.position - self.nodes[p].position;
                let a = (0..3)
                    .max_by_key(|&i| (d[i].abs(), std::cmp::Reverse(i)))
                    .unwrap();
                let k = a * 2 + usize::from(d[a] > ZERO);
                if !ports[p][k] || !ports[i][k ^ 1] {
                    return Err(invalid(i));
                }
                ports[p][k] = false;
                ports[i][k ^ 1] = false;
                let x = ring(p, k);
                let y = x.map(|v| i * 8 + ((v % 8) ^ (1 << a)));
                if (points[y[0]] - points[x[0]])[a] * d[a] <= ZERO {
                    return Err(invalid(i));
                }
                for j in 0..4 {
                    let h = (j + 1) % 4;
                    faces.push((faces.len() as u32, vec![x[j], x[h], y[h], y[j]]));
                }
            }
        }
        for (i, mask) in ports.iter().enumerate() {
            for (k, &free) in mask.iter().enumerate() {
                if free {
                    faces.push((faces.len() as u32, ring(i, k).to_vec()));
                }
            }
        }
        let mesh = Cage::generated(points, faces, self.levels, vec![], vec![]).build()?;
        crate::edit::intersections(&mesh)?;
        Ok(mesh)
    }
}
