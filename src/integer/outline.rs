//! Recover the outline of a projected triangle union, including holes.
//! Subtract exactly those portions whose outward side is occupied.
use super::*;
use std::cmp::Ordering;

type P = [i64; 2];
type Tri = [P; 3];
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    part_id: String,
    reference: Vec<[P; 2]>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Contract {
    source: PathBuf,
    origin_nm: P,
    step_nm: i64,
    units_per_px: i64,
    limit_units: i64,
    parts: Vec<Target>,
}
#[derive(Clone)]
struct Fraction(Z, Z);
impl Fraction {
    fn cmp(&self, b: &Self) -> Ordering {
        (&self.0 * &b.1).cmp(&(&b.0 * &self.1))
    }
    fn zero() -> Self {
        Self(Z::zero(), 1.into())
    }
    fn one() -> Self {
        Self(1.into(), 1.into())
    }
}
fn edges([a, b, c]: Tri) -> [[P; 2]; 3] {
    [[a, b], [b, c], [c, a]]
}
fn triangles(m: &Mesh) -> Vec<Tri> {
    let mut set = BTreeSet::new();
    for f in &m.faces {
        let mut t = f.map(|i| {
            let [x, y, _] = m.vertices_nm[i];
            [x, y]
        });
        t.sort_unstable();
        let area = model::turn(t[0], t[1], t[2]);
        if area.is_zero() {
            continue;
        }
        if area.is_negative() {
            t.swap(1, 2);
        }
        set.insert(t);
    }
    set.into_iter().collect()
}
fn overlap(a: Tri, b: Tri) -> bool {
    for (p, q) in [(a, b), (b, a)] {
        if edges(p)
            .iter()
            .any(|&[u, v]| q.iter().all(|&r| model::turn(u, v, r).is_negative()))
        {
            return false;
        }
    }
    true
}
fn clip([a, b]: [P; 2], t: Tri) -> Option<(Fraction, Fraction)> {
    let (mut lo, mut hi) = (Fraction::zero(), Fraction::one());
    for [p, q] in edges(t) {
        let left = model::turn(p, q, a);
        let right = model::turn(p, q, b);
        if left.is_zero() && right.is_zero() {
            // Coincident edges. Equal directions have the same interior.
            let k = usize::from(a[0] == b[0]);
            if (p[k] < q[k]) == (a[k] < b[k]) {
                return None;
            }
        } else if left.is_negative() && right.is_negative() {
            return None;
        } else if left.is_negative() {
            let bound = Fraction(-&left, right - &left);
            if bound.cmp(&lo).is_gt() {
                lo = bound;
            }
        } else if right.is_negative() {
            let bound = Fraction(left.clone(), left - right);
            if bound.cmp(&hi).is_lt() {
                hi = bound;
            }
        }
    }
    lo.cmp(&hi).is_lt().then_some((lo, hi))
}
fn project(c: &Contract, edge: [P; 2], t: &Fraction) -> Result<P> {
    let mut p = [0; 2];
    let divisor = &t.1 * c.step_nm;
    for (k, x) in p.iter_mut().enumerate() {
        let n = ((Z::from(edge[0][k]) - c.origin_nm[k]) * &t.1
            + (Z::from(edge[1][k]) - edge[0][k]) * &t.0)
            * c.units_per_px;
        if !(&n % &divisor).is_zero() {
            return Err(Error::new(
                "inconclusive",
                "projected boundary off the specified pixel lattice",
            ));
        }
        *x = (n / &divisor)
            .to_i64()
            .ok_or_else(|| limit("projected coordinate outside integer domain"))?;
    }
    Ok(p)
}
fn outline(c: &Contract, tri: &[Tri]) -> Result<Vec<[P; 2]>> {
    let mut result = BTreeSet::new();
    let mut intervals = vec![];
    for &face in tri {
        for edge in edges(face) {
            intervals.clear();
            for &t in tri {
                if face != t
                    && let Some(i) = clip(edge, t)
                {
                    intervals.push(i);
                }
            }
            intervals.sort_unstable_by(|a, b| a.0.cmp(&b.0));
            let mut end = Fraction::zero();
            let mut store = |a: &Fraction, b: &Fraction| -> Result<()> {
                result.insert([project(c, edge, a)?, project(c, edge, b)?]);
                Ok(())
            };
            for (lo, hi) in &intervals {
                if end.cmp(lo).is_lt() {
                    store(&end, lo)?;
                }
                if hi.cmp(&end).is_gt() {
                    end = hi.clone();
                }
            }
            if end.cmp(&Fraction::one()).is_lt() {
                store(&end, &Fraction::one())?;
            }
        }
    }
    Ok(result.into_iter().collect())
}
pub(super) fn check(c: Contract) -> Result<Value> {
    if c.step_nm <= 0
        || c.units_per_px <= 0
        || c.limit_units < 0
        || c.limit_units > c.units_per_px / 2
    {
        return Err(bad("invalid scale or limit"));
    }
    let a: Asset = read(&c.source)?;
    a.inspect()?;
    let expected = c.parts.iter().map(|p| &p.part_id).collect::<BTreeSet<_>>();
    if c.parts.len() != expected.len() || expected != a.parts.iter().map(|p| &p.id).collect() {
        return Err(Error::new(
            "part_set_mismatch",
            "require exactly one target for every part",
        ));
    }
    let sets = a.parts.iter().map(triangles).collect::<Vec<_>>();
    let n = sets.iter().map(Vec::len).sum::<usize>();
    if n > 2000 {
        return Err(limit("more than 2000 unique projected triangles"));
    }
    for (i, t) in sets.iter().enumerate() {
        if t.is_empty() {
            return Err(Error::new("inconclusive", "edge-on part").part(&a.parts[i].id));
        }
        for (j, other) in sets.iter().enumerate().take(i) {
            if t.iter().any(|&x| other.iter().any(|&y| overlap(x, y))) {
                return Err(Error::new(
                    "inconclusive",
                    format!("projection touches or overlaps {}", a.parts[j].id),
                )
                .part(&a.parts[i].id));
            }
        }
    }
    let mut results = vec![];
    let mut passed = true;
    for (m, t) in a.parts.iter().zip(&sets) {
        let reference = &c
            .parts
            .iter()
            .find(|p| p.part_id == m.id)
            .unwrap()
            .reference;
        let candidate = outline(&c, t).map_err(|e| e.part(&m.id))?;
        let test = curve::Contract {
            units_per_px: c.units_per_px,
            limit_units: c.limit_units,
            reference: reference.clone(),
            candidate: candidate.clone(),
        };
        let record = match curve::check(test) {
            Ok(r) => r,
            Err(e) if e.code == "curve_limit_exceeded" => {
                passed = false;
                *e.details.unwrap()
            }
            Err(e) => return Err(e.part(&m.id)),
        };
        let mut part = json!({"part_id":m.id,"boundary":candidate});
        part["distance"] = record;
        results.push(part);
    }
    let mut report =
        json!({"scope":"orthographic_outline","source":c.source,"within_limit":passed});
    report["parts"] = Value::Array(results);
    if !passed {
        return Err(Error::new("curve_limit_exceeded", "outline coverage gap").details(report));
    }
    Ok(report)
}
