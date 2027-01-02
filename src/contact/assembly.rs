//! Top-level BVH over world bounds. Leaves retain input ordinals so the
//! caller can restore source order before reporting the first failing pair.
use super::{Box3, Node, Q, ZERO};

#[derive(Default)]
pub(crate) struct BroadPhase {
    bounds: Vec<Box3>,
    order: Vec<usize>,
    nodes: Vec<Node>,
}

impl BroadPhase {
    pub(crate) fn new(bounds: Vec<Box3>) -> Self {
        let n = bounds.len();
        let mut tree = Self {
            bounds,
            order: (0..n).collect(),
            nodes: Vec::new(),
        };
        if n > 0 {
            tree.split(0, n);
        }
        tree
    }
    fn split(&mut self, start: usize, end: usize) -> usize {
        let slice = &mut self.order[start..end];
        let bounds = Box3::from_points(
            slice
                .iter()
                .flat_map(|&i| [self.bounds[i].min, self.bounds[i].max]),
        );
        let id = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            faces: start..end,
            children: None,
        });
        if slice.len() > 4 {
            let axis = bounds.extent().max_position();
            let half = slice.len() / 2;
            slice.select_nth_unstable_by_key(half, |&i| (self.bounds[i].min[axis], i));
            let m = start + half;
            self.nodes[id].children = Some([self.split(start, m), self.split(m, end)]);
        }
        id
    }
    pub(crate) fn visit<E>(
        &self,
        target: Box3,
        mut limit2: Q,
        mut leaf: impl FnMut(usize, Q) -> Result<Q, E>,
    ) -> Result<(), E> {
        if !self.nodes.is_empty() {
            self.walk(0, target, &mut limit2, &mut leaf)?;
        }
        Ok(())
    }
    fn walk<E>(
        &self,
        id: usize,
        target: Box3,
        limit2: &mut Q,
        leaf: &mut impl FnMut(usize, Q) -> Result<Q, E>,
    ) -> Result<(), E> {
        let node = &self.nodes[id];
        if node.bounds.dist2(target) > *limit2 {
            return Ok(());
        }
        if let Some([mut a, mut b]) = node.children {
            if *limit2 != ZERO
                && self.nodes[b].bounds.dist2(target) < self.nodes[a].bounds.dist2(target)
            {
                std::mem::swap(&mut a, &mut b);
            }
            self.walk(a, target, limit2, leaf)?;
            self.walk(b, target, limit2, leaf)?;
        } else {
            for &i in &self.order[node.faces.clone()] {
                if self.bounds[i].dist2(target) <= *limit2 {
                    *limit2 = leaf(i, *limit2)?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn following(&self, i: usize, padding: Q, limit2: Q, out: &mut Vec<usize>) {
        let mut b = self.bounds[i];
        let delta = crate::fixed::V3::splat(padding);
        b.min -= delta;
        b.max += delta;
        let Ok(()) = self.visit(b, limit2, |j, limit| {
            if j > i {
                out.push(j);
            }
            Ok::<_, std::convert::Infallible>(limit)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::{ONE, V3, q};

    #[test]
    fn fillet_mirrored_shared_vertex_preserves_true_contact_classification() {
        use crate::contact::Solid;
        let [x, y, z] = V3::AXES;
        let mut points = [-z, -x - z, V3::ZERO, x - y / q(20) - z, x - y / q(20)];
        let faces = [[0, 2, 1], [3, 4, 2]];
        let hit = |p: &[V3], sign| {
            Solid::indexed(p, faces.into_iter().enumerate(), sign).self_hit_indexed(|i| faces[i])
        };
        for sign in [ONE, -ONE] {
            assert_eq!(hit(&points, sign), None);
        }
        // The opposite edge now cuts through the interior of the first
        // triangle. Sharing the origin alone must not suppress this hit.
        points[3] = (-x - z) / q(4) + y;
        points[4] = (-x - z * q(2)) / q(4) - y;
        for sign in [ONE, -ONE] {
            assert_eq!(hit(&points, sign), Some([0, 1]));
        }
    }
    #[test]
    fn fillet_assembly_bounds_match_all_pairs_with_ties_and_diagonal_gaps() {
        let parts = (0..129)
            .map(|i| {
                let min = V3::new(q(i % 7), q(i * 11 % 23), q(i * 3 % 9));
                Box3 {
                    min,
                    max: min + V3::new(q(1 + i % 2), q(1 + i % 3), q(1 + i % 7)),
                }
            })
            .collect::<Vec<_>>();
        let index = BroadPhase::new(parts.clone());
        let mut pairs = Vec::new();
        for i in 0..parts.len() {
            for (pad, limit) in [(ZERO, ZERO), (ONE, ZERO), (ZERO, q(2))] {
                let expected = (i + 1..parts.len())
                    .filter(|&j| {
                        let a = parts[i];
                        let b = parts[j];
                        let sep = (a.min - b.max).max(b.min - a.max) - V3::splat(pad);
                        sep.max(V3::ZERO).length_squared() <= limit
                    })
                    .collect::<Vec<_>>();
                pairs.clear();
                index.following(i, pad, limit, &mut pairs);
                pairs.sort_unstable();
                assert_eq!(pairs, expected);
            }
        }
    }
}
