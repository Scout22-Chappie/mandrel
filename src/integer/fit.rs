//! Joint constrained translations. The exact KKT system has integer entries.
//! Free multipliers on redundant equations do not imply free geometry.
use super::*;
use num_integer::Integer;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fit {
    movable: BTreeMap<String, Freedom>,
    constraints: Vec<Constraint>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Freedom {
    axes: [bool; 3],
    max_displacement_nm: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Term {
    part_id: String,
    vertex: usize,
    axis: Point,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Constraint {
    terms: Vec<Term>,
    target_nm: i64,
    weight: Option<i64>,
}
type Slot = (String, usize);

fn eliminate(mut rows: Vec<Vec<Z>>, n: usize) -> Result<Vec<Z>> {
    let m = rows.len();
    let mut pivots = vec![None; m];
    let mut rank = 0;
    for (j, pivot) in pivots.iter_mut().enumerate() {
        let Some(k) = (rank..m)
            .filter(|&i| !rows[i][j].is_zero())
            .min_by_key(|&i| rows[i][j].bits())
        else {
            continue;
        };
        rows.swap(rank, k);
        let p = rows[rank].clone();
        for (i, r) in rows.iter_mut().enumerate() {
            if i == rank || r[j].is_zero() {
                continue;
            }
            let gcd = p[j].gcd(&r[j]);
            let (a, b) = (&p[j] / &gcd, &r[j] / gcd);
            let mut scale = Z::zero();
            for (x, y) in r.iter_mut().zip(&p) {
                *x = &*x * &a - y * &b;
                scale = scale.gcd(x);
            }
            if scale > Z::from(1) {
                for x in r {
                    *x /= &scale;
                }
            }
        }
        *pivot = Some(rank);
        rank += 1;
    }
    if rows[rank..].iter().any(|r| !r[m].is_zero()) {
        return Err(Error::new(
            "constraint_conflict",
            "inconsistent hard equalities",
        ));
    }
    let mut result = vec![];
    for j in 0..n {
        let unobserved = || {
            Error::new(
                "unobservable",
                format!("translation variable {j} is not uniquely determined"),
            )
        };
        let row = &rows[pivots[j].ok_or_else(unobserved)?];
        if pivots
            .iter()
            .enumerate()
            .any(|(k, p)| p.is_none() && !row[k].is_zero())
        {
            return Err(unobserved());
        }
        if !(&row[m] % &row[j]).is_zero() {
            return Err(Error::new(
                "off_lattice",
                format!("unique optimum for variable {j} is fractional"),
            )
            .details(json!({"numerator":row[m].to_string(),"denominator":row[j].to_string()})));
        }
        result.push(&row[m] / &row[j]);
    }
    Ok(result)
}
impl Constraint {
    fn residual(&self, asset: &Asset) -> Result<Z> {
        let mut r = -Z::from(self.target_nm);
        for term in &self.terms {
            let v = asset
                .parts
                .iter()
                .find(|p| p.id == term.part_id)
                .and_then(|p| p.vertices_nm.get(term.vertex))
                .ok_or_else(|| {
                    bad(format!("invalid observation vertex {}", term.vertex)).part(&term.part_id)
                })?;
            r += dot(&vector(*v), &vector(term.axis));
        }
        Ok(r)
    }
}
impl Fit {
    pub(super) fn apply(&self, asset: &mut Asset) -> Result<Value> {
        let mut slots = Vec::<Slot>::new();
        for (id, f) in &self.movable {
            if f.max_displacement_nm < 0
                || !asset.parts.iter().any(|m| &m.id == id)
                || !f.axes.contains(&true)
            {
                return Err(
                    bad("require existing movable part, free axis and nonnegative budget").part(id),
                );
            }
            for (k, &movable) in f.axes.iter().enumerate() {
                if movable {
                    slots.push((id.clone(), k));
                }
            }
        }
        let n = slots.len();
        let m = n + self
            .constraints
            .iter()
            .filter(|r| r.weight.is_none())
            .count();
        if n == 0 || self.constraints.is_empty() {
            return Err(bad("empty fit"));
        }
        if m > 96 || self.constraints.len() > 4096 {
            return Err(limit(
                "maximum 96 unknowns including multipliers and 4096 constraints",
            ));
        }
        let mut system = vec![vec![Z::zero(); m + 1]; m];
        let mut hard = n;
        let mut before = vec![];
        for eq in &self.constraints {
            if eq.terms.is_empty()
                || eq.weight.is_some_and(|w| w <= 0)
                || eq.terms.iter().any(|t| t.axis == [0; 3])
            {
                return Err(bad(
                    "nonempty observation with nonzero axes and positive soft weight required",
                ));
            }
            let r = eq.residual(asset)?;
            before.push(r.to_string());
            let mut coeff = vec![Z::zero(); n];
            for t in &eq.terms {
                for (j, (id, k)) in slots.iter().enumerate() {
                    if *id == t.part_id {
                        coeff[j] += t.axis[*k];
                    }
                }
            }
            if let Some(w) = eq.weight {
                for (j, a) in coeff.iter().enumerate().filter(|(_, a)| !a.is_zero()) {
                    let q = a * w;
                    for (k, b) in coeff.iter().enumerate() {
                        system[j][k] += &q * b;
                    }
                    system[j][m] -= &q * &r;
                }
            } else {
                for (j, v) in coeff.into_iter().enumerate() {
                    system[hard][j] = v.clone();
                    system[j][hard] = v;
                }
                system[hard][m] = -r;
                hard += 1;
            }
        }
        let deltas = eliminate(system, n)?;
        let mut updates = BTreeMap::<String, Point>::new();
        for ((id, k), x) in slots.into_iter().zip(deltas) {
            updates.entry(id.clone()).or_insert([0; 3])[k] = x.to_i64().ok_or_else(|| {
                Error::new("coordinate_overflow", "translation outside domain").part(&id)
            })?;
        }
        for m in &mut asset.parts {
            if let Some(&offset) = updates.get(&m.id) {
                m.transform(&Edit {
                    part_id: m.id.clone(),
                    matrix: [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
                    offset_nm: offset,
                    divisor: 1,
                    max_displacement_nm: Some(self.movable[&m.id].max_displacement_nm),
                })
                .map_err(|e| e.part(&m.id))?;
            }
        }
        let mut after = vec![];
        let mut loss = Z::zero();
        for (i, eq) in self.constraints.iter().enumerate() {
            let r = eq.residual(asset)?;
            if let Some(w) = eq.weight {
                loss += &r * &r * w;
            } else if !r.is_zero() {
                return Err(Error::new(
                    "constraint_conflict",
                    format!("stored hard residual at {i}"),
                ));
            }
            after.push(r.to_string());
        }
        Ok(
            json!({"translations_nm":updates,"residuals_before":before,"residuals_after":after,"weighted_squared_error":loss.to_string()}),
        )
    }
}
