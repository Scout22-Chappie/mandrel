//! Independent angle reference. Reduce to [-pi,pi] and evaluate the
//! power series with signed decimal integers, truncating each term.
pub const UNIT: i128 = 1_000_000_000_000_000_000;
pub fn turn(n: i128, d: i128) -> [i128; 2] {
    let r = n.rem_euclid(d);
    let t = if r * 2 > d { r - d } else { r };
    let x = t * 6_283_185_307_179_586_477 / d;
    let mut terms = [UNIT, 0];
    let mut term = UNIT;
    for i in 1..=38 {
        term = term * x / (UNIT * i);
        terms[i as usize % 2] += if i & 2 == 0 { term } else { -term };
    }
    terms
}
#[test]
fn pi_quadrants_and_periods() {
    for i in -20..=20 {
        let p = turn(i, 4);
        assert_eq!(p, turn(i + 4, 4));
        let sign = if i & 2 == 0 { 1 } else { -1 };
        for j in 0..2 {
            let expected = if i & 1 == j { sign * UNIT } else { 0 };
            assert!((p[j as usize] - expected).abs() < 64);
        }
    }
}
