//! Continuous two-sided polyline distance decision on an integer pixel lattice.
//! No square roots are approximated. Each interval endpoint is (p ± √q)/d.
use super::*;
use std::cmp::Ordering::{self, Equal, Greater, Less};
#[derive(Clone)]
struct Root {
    p: Z,
    q: Z,
    d: Z,
    minus: bool,
}

fn sign(a: &Z, b: &Z, q: &Z) -> Ordering {
    // Sign of a+b√q. Only square when terms have opposite signs.
    if q.is_zero() || b.is_zero() {
        return a.cmp(&Z::zero());
    }
    let s = b.cmp(&Z::zero());
    if a.is_zero() || a.is_negative() == b.is_negative() {
        return s;
    }
    match (a * a).cmp(&(b * b * q)) {
        Equal => Equal,
        Less => s,
        Greater => s.reverse(),
    }
}
impl Root {
    fn scalar(k: i64) -> Self {
        Self {
            p: k.into(),
            q: Z::zero(),
            d: 1.into(),
            minus: false,
        }
    }
    fn compare(&self, r: &Self) -> Ordering {
        // Multiply by both positive denominators. Compare p ± √a to ±√b.
        let p = &self.p * &r.d - &r.p * &self.d;
        let a = &self.q * &r.d * &r.d;
        let b = &r.q * &self.d * &self.d;
        let k = Z::from(if self.minus { -1 } else { 1 });
        let left = sign(&p, &k, &a);
        let right = if b.is_zero() {
            Equal
        } else if r.minus {
            Less
        } else {
            Greater
        };
        if left != right {
            return left.cmp(&right);
        }
        let squared = sign(&(&p * &p + &a - b), &(p * k * 2), &a);
        if left == Less {
            squared.reverse()
        } else {
            squared
        }
    }
    fn evidence(&self) -> Value {
        json!({"p":self.p.to_string(),"minus":self.minus,"q":self.q.to_string(),"d":self.d.to_string()})
    }
}
type Interval = (Root, Root);
fn roots(p: Z, q: Z, d: Z) -> Interval {
    debug_assert!(d.is_positive() && !q.is_negative());
    (
        Root {
            p: p.clone(),
            q: q.clone(),
            d: d.clone(),
            minus: true,
        },
        Root {
            p,
            q,
            d,
            minus: false,
        },
    )
}
type P = [i64; 2];
type V = [Z; 2];
fn delta(a: P, b: P) -> V {
    [Z::from(a[0]) - b[0], Z::from(a[1]) - b[1]]
}
fn inner(a: &V, b: &V) -> Z {
    &a[0] * &b[0] + &a[1] * &b[1]
}
fn det(a: &V, b: &V) -> Z {
    &a[0] * &b[1] - &a[1] * &b[0]
}
fn sq(x: Z) -> Z {
    &x * &x
}
fn capsule([a, b]: [P; 2], [s, t]: [P; 2], r2: &Z, out: &mut Vec<Interval>) {
    let u = delta(b, a);
    let v = delta(t, s);
    let w = delta(a, s);
    let uu = inner(&u, &u);
    let vv = inner(&v, &v);
    for center in [s, t] {
        let h = delta(center, a);
        let q = r2 * &uu - sq(det(&h, &u));
        if !q.is_negative() {
            out.push(roots(inner(&h, &u), q, uu.clone()));
        }
    }
    // Intersect |cross(w+xu,v)|² <= r² vv with 0 <= dot(w+xu,v) <= vv.
    let k = det(&u, &v);
    let c = det(&w, &v);
    let mut span = if k.is_zero() {
        if sq(c) > r2 * &vv {
            return;
        }
        (Root::scalar(0), Root::scalar(1))
    } else {
        roots(-c * k.signum(), r2 * &vv, k.abs())
    };
    let j = inner(&u, &v);
    let d = inner(&w, &v);
    if j.is_zero() {
        if d.is_negative() || d > vv {
            return;
        }
    } else {
        let (low, high) = if j.is_positive() {
            (-&d, vv - d)
        } else {
            (&d - vv, d)
        };
        let bound = |p| Root {
            p,
            q: Z::zero(),
            d: j.abs(),
            minus: false,
        };
        let l = bound(low);
        let h = bound(high);
        if l.compare(&span.0) == Greater {
            span.0 = l;
        }
        if h.compare(&span.1) == Less {
            span.1 = h;
        }
    }
    if span.0.compare(&span.1) != Greater {
        out.push(span);
    }
}
fn gaps(src: &[[P; 2]], dst: &[[P; 2]], r2: &Z) -> Vec<Value> {
    let mut result = vec![];
    let mut intervals = vec![];
    let one = Root::scalar(1);
    for (i, &s) in src.iter().enumerate() {
        intervals.clear();
        for &t in dst {
            capsule(s, t, r2, &mut intervals);
        }
        intervals.sort_unstable_by(|a, b| a.0.compare(&b.0));
        let mut end = Root::scalar(0);
        let mut record = |left: &Root, right: &Root| {
            let mut gap = json!({"segment":i});
            gap["from"] = left.evidence();
            gap["to"] = right.evidence();
            result.push(gap);
        };
        for (lo, hi) in &intervals {
            if lo.compare(&one) == Greater {
                break;
            }
            if lo.compare(&end) == Greater {
                record(&end, lo);
            }
            if hi.compare(&end) == Greater {
                end = hi.clone();
            }
            if end.compare(&one) != Less {
                break;
            }
        }
        if end.compare(&one) == Less {
            record(&end, &one);
        }
    }
    result
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contract {
    pub(super) units_per_px: i64,
    pub(super) limit_units: i64,
    pub(super) reference: Vec<[P; 2]>,
    pub(super) candidate: Vec<[P; 2]>,
}
pub(super) fn check(c: Contract) -> Result<Value> {
    if c.units_per_px <= 0 || c.limit_units < 0 || c.limit_units > c.units_per_px / 2 {
        return Err(bad(
            "require units_per_px > 0 and 0 <= 2 * limit_units <= units_per_px",
        ));
    }
    for list in [&c.reference, &c.candidate] {
        if list.is_empty() || list.iter().any(|[a, b]| a == b) {
            return Err(bad("empty or degenerate curve"));
        }
    }
    if c.reference.len().saturating_mul(c.candidate.len()) > 4_000_000 {
        return Err(limit("more than four million segment pairs"));
    }
    let r2 = sq(c.limit_units.into());
    let forward = gaps(&c.reference, &c.candidate, &r2);
    let reverse = gaps(&c.candidate, &c.reference, &r2);
    let pass = forward.is_empty() && reverse.is_empty();
    let mut report = json!({"scope":"submitted_segments","units_per_px":c.units_per_px,"limit_units":c.limit_units,
        "within_limit":pass});
    report["reference_gaps"] = Value::Array(forward);
    report["candidate_gaps"] = Value::Array(reverse);
    if !pass {
        return Err(Error::new("curve_limit_exceeded", "continuous coverage gap").details(report));
    }
    Ok(report)
}
