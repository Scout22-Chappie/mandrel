//--- Copyright (C) 2025 Saki Komikado <komietty@gmail.com>,
//--- This Source Code Form is subject to the terms of the Mozilla Public License v.2.0.

#![allow(clippy::too_many_arguments)]
#![allow(clippy::cast_abs_to_unsigned)]
#![allow(unused_braces)]

mod boolean03;
mod boolean45;
mod common;
mod manifold;
mod simplification;
mod triangulation;
mod values;

use crate::csg::boolean03::boolean03;
use crate::csg::boolean45::boolean45;
pub use crate::csg::common::*;
pub use crate::csg::manifold::Manifold;
use crate::csg::manifold::*;
use crate::csg::simplification::simplify_topology;
use crate::csg::triangulation::triangulate;
use crate::csg::values::*;

pub trait Data:
    Clone
    + Send
    + Sync
    + std::fmt::Debug
    + PartialEq
    + Default
    + std::ops::Add<Output = Self>
    + std::ops::Mul<Real, Output = Self>
{
}
impl<T> Data for T where
    T: Clone
        + Send
        + Sync
        + std::fmt::Debug
        + PartialEq
        + Default
        + std::ops::Add<Output = T>
        + std::ops::Mul<Real, Output = T>
{
}

/// Why a Boolean gives no manifold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BooleanError {
    /// The result has no faces, which a manifold cannot hold.
    Empty,
    /// The result could not be built.
    Failed(String),
}

impl From<String> for BooleanError {
    fn from(e: String) -> Self {
        BooleanError::Failed(e)
    }
}

impl std::fmt::Display for BooleanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BooleanError::Empty => write!(f, "the result is empty"),
            BooleanError::Failed(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for BooleanError {}

/// A source triangle reference retained by a Boolean operation.
/// See [`compute_boolean_with_sources`] for coplanar simplification semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceSource {
    /// 0 for the first operand, 1 for the second.
    pub operand: usize,
    /// Triangle index in the operand's original constructor input.
    pub triangle: usize,
}

/// Compute a Boolean and return one source reference per result face, in face order.
///
/// The operand is 0 for `mp` and 1 for `mq`. Triangle indices refer to the original
/// constructor input, before degenerate triangles are removed and faces sorted.
/// Simplification may merge coplanar triangles: the reference identifies a source
/// plane, not necessarily a triangle containing the entire result face. `None`
/// means no input reference was retained. Sources refer to the immediate operands,
/// not recursively to operands of earlier Boolean operations.
pub fn compute_boolean_with_sources<S: Data>(
    mp: &Manifold<S>,
    mq: &Manifold<S>,
    op: OpType,
) -> Result<(Manifold<S>, Vec<Option<FaceSource>>), BooleanError> {
    let eps = mp.eps.max(mq.eps);
    let tol = mp.tol.max(mq.tol);

    let b03 = boolean03(mp, mq, &op);
    let mut b45 = boolean45(mp, mq, &b03, &op);
    let mut trg = triangulate(mp, mq, &b45, eps)?;
    let mut val = annotate(&mut trg.hs, &b45.ps, &trg.rs, mp, mq, eps);

    simplify_topology(
        &mut trg.hs,
        &mut b45.ps,
        &mut trg.ns,
        &mut trg.rs,
        &mut val,
        b45.nv_from_p,
        b45.nv_from_q,
        eps,
    );

    let refs = trg
        .hs
        .chunks(3)
        .zip(&trg.rs)
        .filter(|(hs, _)| hs[0].pair().is_some())
        .map(|(_, r)| *r)
        .collect::<Vec<_>>();

    cleanup_unused_verts(&mut b45.ps, &mut trg.hs);

    if trg.hs.is_empty() {
        return Err(BooleanError::Empty);
    }

    let result = Manifold::new_impl(b45.ps, trg.hs, val, Some(eps), Some(tol))?;
    let sources = result
        .original_idx
        .iter()
        .map(|&f| {
            let r = refs.get(f)?;
            let operand = match r.mid {
                0 => mp,
                1 => mq,
                _ => return None,
            };
            let triangle = *operand.original_idx.get(r.fid)?;
            Some(FaceSource {
                operand: r.mid,
                triangle,
            })
        })
        .collect();
    Ok((result, sources))
}

#[cfg(test)]
mod fixed_tests {
    use super::*;
    use crate::fixed::{ONE, Q, ZERO, q};
    #[test]
    fn predicate_resolves_subnanometre_areas() {
        for k in [0, 20, 70, 105] {
            let unit = Q(ONE.0 >> k);
            let p = Vec2::new(q(8192), q(-2048));
            let a = p + Vec2::X * unit;
            let b = p + Vec2::Y * unit;
            assert_eq!(is_ccw_2d(&p, &a, &b, ZERO), 1);
            assert_eq!(is_ccw_2d(&p, &b, &a, ZERO), -1);
            assert_eq!(is_ccw_2d(&p, &a, &b, unit * q(2)), 0);
            assert_eq!(is_ccw_2d(&p, &p, &b, ZERO), 0);
        }
    }
    #[test]
    fn integer_cuts_survive_reindexing_and_far_translation() {
        fn cube(origin: Vec3, scale: Q, flip: bool) -> Manifold {
            let mut p: Vec<_> = (0..8)
                .map(|i| origin + Vec3::new(q(i & 1), q(i >> 1 & 1), q(i >> 2)) * scale)
                .collect();
            let mut f = vec![
                [0, 2, 3],
                [0, 3, 1],
                [4, 5, 7],
                [4, 7, 6],
                [0, 1, 5],
                [0, 5, 4],
                [2, 6, 7],
                [2, 7, 3],
                [0, 4, 6],
                [0, 6, 2],
                [1, 3, 7],
                [1, 7, 5],
            ];
            if flip {
                f.reverse();
                p.reverse();
                for t in &mut f {
                    *t = t.map(|i| 7 - i);
                    t.rotate_left(1);
                }
            }
            Manifold::new(
                &p.into_iter().flat_map(Vec3::to_array).collect::<Vec<_>>(),
                f.as_flattened(),
            )
            .unwrap()
        }
        let mut state = 0x9be963a45u64;
        for k in 0..8 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let a = q(1 + state % 7) / q(8);
            let b = q(1 + (state >> 3) % 7) / q(8);
            let c = q(1 + (state >> 6) % 7) / q(8);
            let base = if k % 2 == 0 {
                Vec3::ZERO
            } else {
                Vec3::new(q(1u64 << 52), q(-(1i64 << 48)), q(7))
            };
            let left = cube(base, ONE, k % 3 == 0);
            let right = cube(base + Vec3::new(a, b, c), ONE, k % 3 != 0);
            let shared = (ONE - a) * (ONE - b) * (ONE - c);
            for (op, want) in [
                (OpType::Add, q(2) - shared),
                (OpType::Intersect, shared),
                (OpType::Subtract, ONE - shared),
            ] {
                let (mesh, sources) = compute_boolean_with_sources(&left, &right, op).unwrap();
                assert!(mesh.is_manifold());
                assert!(
                    sources
                        .iter()
                        .all(|s| s.is_some_and(|f| f.operand < 2 && f.triangle < 12))
                );
                let volume = mesh
                    .hs
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|tri| {
                        let [a, b, c] = [0, 1, 2].map(|i| mesh.ps[tri[i].tail] - base);
                        a.dot(b.cross(c))
                    })
                    .sum::<Q>();
                assert_eq!(volume, q(6) * want);
            }
        }
    }
}
