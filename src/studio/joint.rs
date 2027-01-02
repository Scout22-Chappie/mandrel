//! Scaled, rank-revealing least squares in the linearized equality nullspace.
//! Pivot columns by residual norm, maintaining the corresponding change of
//! basis in parameter space. No normal equations or singular matrix inverse.
use crate::error::{Error, Result};
use crate::fixed::{ONE, Q, TWO, ZERO, q};

fn dot(a: &[Q], b: &[Q]) -> Q {
    a.iter().zip(b).map(|(x, y)| *x * *y).sum()
}
fn subtract(a: &mut [Q], b: &[Q], k: Q) {
    for (x, y) in a.iter_mut().zip(b) {
        *x -= k * *y;
    }
}
fn reject(v: &mut [Q], basis: &[Vec<Q>]) {
    for _ in 0..2 {
        for b in basis {
            let k = dot(v, b);
            subtract(v, b, k);
        }
    }
}

pub(super) struct Solution {
    pub delta: Vec<Q>,
    pub rank: usize,
    pub constrained: usize,
    pub predicted_rms: Q,
}
pub(super) fn solve(
    mut columns: Vec<Vec<Q>>,
    equalities: &[Vec<Q>],
    residual: &[Q],
) -> Result<Solution> {
    if columns.is_empty()
        || residual.is_empty()
        || columns.len() != equalities.len()
        || columns.iter().any(|col| col.len() != residual.len())
        || equalities
            .iter()
            .any(|col| col.len() != equalities[0].len())
    {
        return Err(Error::new(
            "constraint_conflict",
            "empty or inconsistent joint equation dimensions",
        ));
    }
    let rank_threshold = ONE / q(1u64 << 52);
    let n = columns.len();
    let invalid = || {
        Error::new(
            "precision_unverified",
            "joint system exceeds fixed-point range",
        )
    };
    if columns
        .iter()
        .flatten()
        .chain(residual)
        .any(|x| !x.is_finite())
    {
        return Err(invalid());
    }
    let mut basis = vec![];
    for row in 0..equalities[0].len() {
        let mut v: Vec<Q> = equalities.iter().map(|c| c[row]).collect::<Vec<_>>();
        let norm = dot(&v, &v).sqrt();
        if !norm.is_finite() {
            return Err(invalid());
        }
        if norm == ZERO {
            continue;
        }
        reject(&mut v, &basis);
        let length = dot(&v, &v).sqrt();
        if !length.is_finite() {
            return Err(invalid());
        }
        if length > norm * rank_threshold.sqrt() {
            for x in &mut v {
                *x /= length;
            }
            basis.push(v);
            if basis.len() == n {
                break;
            }
        }
    }
    // J (I - Q Q^T), applied in place to each row.
    let mut directions = Vec::new();
    for i in 0..n {
        let mut v = vec![ZERO; n];
        v[i] = ONE;
        reject(&mut v, &basis);
        directions.push(v);
    }
    for b in &basis {
        let mut projection = vec![ZERO; residual.len()];
        for (col, &v) in columns.iter().zip(b) {
            subtract(&mut projection, col, -v);
        }
        for (col, &v) in columns.iter_mut().zip(b) {
            subtract(col, &projection, v);
        }
    }
    let mut largest = ZERO;
    for v in &columns {
        let norm = dot(v, v);
        if !norm.is_finite() {
            return Err(invalid());
        }
        largest = largest.max(norm);
    }
    let mut rank = 0;
    let mut delta = vec![ZERO; n];
    let mut error = residual.to_vec();
    while rank < n - basis.len() {
        let pivot = (rank..n)
            .max_by(|&a, &b| dot(&columns[a], &columns[a]).cmp(&dot(&columns[b], &columns[b])))
            .unwrap();
        let square = dot(&columns[pivot], &columns[pivot]);
        if !square.is_finite() {
            return Err(invalid());
        }
        if square <= largest * rank_threshold {
            break;
        }
        let len = square.sqrt();
        columns.swap(rank, pivot);
        directions.swap(rank, pivot);
        let (first, rest) = columns[rank..].split_first_mut().unwrap();
        let (d, others) = directions[rank..].split_first_mut().unwrap();
        for v in first.iter_mut().chain(d.iter_mut()) {
            *v /= len;
        }
        let k = dot(first, &error);
        subtract(&mut delta, d, k);
        subtract(&mut error, first, k);
        for (col, change) in rest.iter_mut().zip(others) {
            for _ in 0..2 {
                let k = dot(first, col);
                subtract(col, first, k);
                subtract(change, d, k);
            }
        }
        rank += 1;
    }
    if delta.iter().any(|x| !x.is_finite()) || !dot(&error, &error).is_finite() {
        return Err(Error::new(
            "constraint_conflict",
            "nonfinite joint linearization",
        ));
    }
    Ok(Solution {
        delta,
        rank,
        constrained: basis.len(),
        predicted_rms: (TWO * dot(&error, &error) / q(error.len())).sqrt(),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_rank_deficient_and_hard_tangent() {
        let solve_case =
            |a: Vec<Q>, b: Vec<Q>, e: Vec<Vec<Q>>| solve(vec![a, b], &e, &[q(3), -q(4)]).unwrap();
        let none = vec![vec![], vec![]];
        let s = solve_case(vec![TWO, ZERO], vec![ONE, ONE], none.clone());
        assert_eq!(s.rank, 2);
        assert!(s.predicted_rms < (q(1) / q(1000000000000u128)));
        assert!(
            (s.delta[0] + (q(35) / q(10))).abs() < (q(1) / q(1000000000000u128))
                && (s.delta[1] - q(4)).abs() < (q(1) / q(1000000000000u128))
        );
        let tied = solve_case(vec![ONE, ZERO], vec![ZERO, ONE], vec![vec![ONE], vec![ONE]]);
        assert_eq!((tied.rank, tied.constrained), (1, 1));
        assert!((tied.delta[0] + tied.delta[1]).abs() < (q(1) / q(1000000000000u128)));
        assert!((tied.delta[1] - (q(35) / q(10))).abs() < (q(1) / q(1000000000000u128)));
        let s = solve_case(vec![TWO, ONE], vec![q(4), TWO], none);
        assert_eq!(s.rank, 1);
        let locked = solve_case(
            vec![ONE, ZERO],
            vec![ZERO, ONE],
            vec![vec![ONE, ZERO], vec![ZERO, ONE]],
        );
        assert_eq!(locked.rank, 0);
    }
}
