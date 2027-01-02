//! Generate actions from measured defects. Every proposed edit is subsequently
//! passed through the same transaction, attribute transfer and full defect audit.
use super::*;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Policy {
    Fill {
        max_perimeter_mm: Q,
    },
    Orient,
    Weld,
    NormalizeWeights,
    RemoveDuplicateFaces,
    ExtendUv {
        set: usize,
    },
    Relax {
        max_displacement_mm: Q,
    },
    Separate {
        direction: V3,
        clearance_mm: Q,
        max_displacement_mm: Q,
    },
}
fn ambiguous(s: &str) -> Error {
    Error::new("ambiguous_repair", s)
}
fn ring(g: &Geometry, free: &BTreeSet<usize>, max: Q) -> Result<Vec<usize>> {
    if max <= ZERO {
        return Err(bad("max_perimeter_mm must be positive"));
    }
    let directed = g
        .faces
        .iter()
        .flat_map(|&f| edges(f))
        .collect::<BTreeSet<_>>();
    let mut next = BTreeMap::new();
    for &(a, b) in &directed {
        if !directed.contains(&(b, a)) && next.insert(b, a).is_some() {
            return Err(ambiguous("branching boundary"));
        }
    }
    let start = *next.keys().next().ok_or_else(|| bad("no open boundary"))?;
    let mut v = start;
    let mut points = vec![];
    let mut perimeter = ZERO;
    loop {
        if !free.contains(&v) {
            return Err(Error::new(
                "constraint_conflict",
                format!("locked boundary vertex {v}"),
            ));
        }
        points.push(v);
        let q = next
            .remove(&v)
            .ok_or_else(|| ambiguous("incomplete boundary"))?;
        perimeter += g.points[v].distance(g.points[q]);
        v = q;
        if v == start {
            break;
        }
    }
    if !next.is_empty() {
        return Err(ambiguous(
            "multiple boundary loops; specify the intended rim",
        ));
    }
    if perimeter > max {
        return Err(Error::new("repair_budget_exceeded", "boundary perimeter")
            .details(json!({"perimeter_mm":perimeter,"limit_mm":max})));
    }
    Ok(points)
}
fn orient(g: &Geometry, free: &BTreeSet<usize>) -> Result<Vec<usize>> {
    let mut adjacency = BTreeMap::<_, Vec<_>>::new();
    for (i, &f) in g.faces.iter().enumerate() {
        for (a, b) in edges(f) {
            adjacency
                .entry([a.min(b), a.max(b)])
                .or_default()
                .push((i, a < b));
        }
    }
    let mut links = vec![vec![]; g.faces.len()];
    let mut open = vec![false; g.faces.len()];
    for list in adjacency.values() {
        match *list.as_slice() {
            [(a, x), (b, y)] => {
                links[a].push((b, x == y));
                links[b].push((a, x == y));
            }
            [(a, _)] => open[a] = true,
            _ => return Err(ambiguous("resolve nonmanifold edge before orientation")),
        }
    }
    let mut parity = vec![None; g.faces.len()];
    let mut flips = vec![];
    for start in 0..g.faces.len() {
        if parity[start].is_some() {
            continue;
        }
        let mut todo = vec![(start, false)];
        let mut groups = [vec![], vec![]];
        let mut locked = [false; 2];
        let mut closed = true;
        let mut volume = ZERO;
        let origin = g.points[g.faces[start][0]];
        while let Some((face, reverse)) = todo.pop() {
            if let Some(p) = parity[face] {
                if p != reverse {
                    return Err(ambiguous("inconsistent orientation cycle"));
                }
                continue;
            }
            parity[face] = Some(reverse);
            groups[reverse as usize].push(face);
            let f = g.faces[face];
            locked[reverse as usize] |= f.iter().any(|v| !free.contains(v));
            closed &= !open[face];
            volume += normal(&g.points, f).dot(g.points[f[0]] - origin)
                * if reverse { -ONE } else { ONE };
            for &(other, same) in &links[face] {
                todo.push((other, reverse ^ same));
            }
        }
        if groups[1].is_empty() {
            continue;
        }
        let choice = if closed {
            if volume == ZERO {
                return Err(ambiguous("zero signed volume"));
            }
            usize::from(volume > ZERO)
        } else if locked[0] != locked[1] {
            usize::from(locked[0])
        } else if groups[0].len() != groups[1].len() {
            usize::from(groups[1].len() < groups[0].len())
        } else {
            return Err(ambiguous(
                "open component has two equally small orientation repairs",
            ));
        };
        if locked[choice] {
            return Err(Error::new(
                "constraint_conflict",
                "orientation requires a locked face",
            ));
        }
        flips.append(&mut groups[choice]);
    }
    flips.sort_unstable();
    Ok(flips)
}

impl Revision {
    pub(super) fn repair_action(&self, defect: &str, policy: Policy) -> Result<(Value, Option<Q>)> {
        let region = self
            .region
            .as_ref()
            .ok_or_else(|| bad("select repair region"))?;
        let key = region.key;
        let src = self.src()?;
        let audit = self.inspect_defects(key)?;
        let mut g = src.geometry(key, &self.changes)?;
        let world = src.world(key.node)?;
        for p in &mut g.points {
            *p = world.transform_point3(*p);
        }
        let free = &region.free;
        let mut budget = None;
        let action = match (defect, policy) {
            ("boundary", Policy::Fill { max_perimeter_mm }) => {
                json!({"kind":"fill","ring":ring(&g,free,max_perimeter_mm)?})
            }
            ("flipped", Policy::Orient) => json!({"kind":"flip_faces","faces":orient(&g,free)?}),
            ("invalid_weights", Policy::NormalizeWeights) => {
                let ids = audit["invalid_weights"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| &r["vertex"])
                    .collect::<Vec<_>>();
                json!({"kind":"repair_weights","vertices":ids})
            }
            ("coincident_pairs", Policy::Weld) => {
                let pairs = audit[defect].as_array().unwrap();
                if pairs.len() != 1 {
                    return Err(ambiguous(
                        "one exact coincident pair required; a seam may be intentional",
                    ));
                }
                json!({"kind":"weld","keep":pairs[0][0],"remove":pairs[0][1],"tolerance_mm":ZERO})
            }
            ("nonmanifold", Policy::RemoveDuplicateFaces) => {
                let mut seen = BTreeSet::new();
                let mut remove = vec![];
                for (i, &[a, b, c]) in g.faces.iter().enumerate() {
                    if !seen.insert([a, b, c].min([b, c, a]).min([c, a, b])) {
                        remove.push(i);
                    }
                }
                if remove.is_empty() {
                    return Err(ambiguous(
                        "no oriented duplicate; supply a fan or edge partition",
                    ));
                }
                json!({"kind":"remove_duplicate_faces","faces":remove})
            }
            ("degenerate_uv", Policy::ExtendUv { set }) => {
                let values = src.extend_uv(key, &self.changes, &g, free, set)?;
                json!({"kind":"repair_uv","set":set,"values":values})
            }
            (
                "degenerate",
                Policy::Relax {
                    max_displacement_mm,
                },
            ) => {
                let ids = audit[defect]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|v| g.faces[v.as_u64().unwrap() as usize])
                    .filter(|i| free.contains(i))
                    .collect::<BTreeSet<_>>();
                if ids.len() != 1 {
                    return Err(ambiguous(
                        "select only the defective station and lock its neighbours",
                    ));
                }
                let id = *ids.first().unwrap();
                let neighbours = g
                    .faces
                    .iter()
                    .filter(|f| f.contains(&id))
                    .flatten()
                    .copied()
                    .filter(|&v| v != id)
                    .collect::<BTreeSet<_>>();
                let q = neighbours.iter().map(|&i| g.points[i]).sum::<V3>() / num(neighbours.len());
                budget = Some(max_displacement_mm);
                json!({"kind":"repair_positions","world_mm":[[id,q]]})
            }
            (
                "self_hit" | "penetration",
                Policy::Separate {
                    direction,
                    clearance_mm,
                    max_displacement_mm,
                },
            ) => {
                let axis = direction
                    .try_normalize()
                    .ok_or_else(|| bad("nonzero separation direction required"))?;
                if clearance_mm <= ZERO || free.is_empty() {
                    return Err(bad("positive clearance and movable vertices required"));
                }
                if g.faces.iter().any(|f| {
                    f.iter().any(|i| free.contains(i)) && !f.iter().all(|i| free.contains(i))
                }) {
                    return Err(ambiguous(
                        "separation requires complete connected components",
                    ));
                }
                let min = free
                    .iter()
                    .map(|&i| axis.dot(g.points[i]))
                    .fold(Q::MAX, Q::min);
                let mut max = -Q::MAX;
                if defect == "self_hit" {
                    for (i, p) in g.points.iter().enumerate() {
                        if !free.contains(&i) && !g.removed.contains(&i) {
                            max = max.max(axis.dot(*p));
                        }
                    }
                } else {
                    for pair in audit[defect].as_array().unwrap() {
                        let other: Key =
                            serde_json::from_value(pair["keys"][1].clone()).map_err(bad)?;
                        let matrix = src.world(other.node)?;
                        let obstacle = src.geometry(other, &self.changes)?;
                        for (i, p) in obstacle.points.iter().enumerate() {
                            if !obstacle.removed.contains(&i) {
                                max = max.max(axis.dot(matrix.transform_point3(*p)));
                            }
                        }
                    }
                }
                if !max.is_finite() || max < min {
                    return Err(ambiguous("no stationary overlapping support interval"));
                }
                // Reserve one FLOAT rounding interval, then check actual stored displacement.
                let delta = axis
                    * (max - min
                        + clearance_mm
                        + num(4) * (ONE / num(1 << 23)) * (min.abs() + max.abs() + clearance_mm));
                budget = Some(max_displacement_mm);
                let updates = free
                    .iter()
                    .map(|&i| (i, g.points[i] + delta))
                    .collect::<Vec<_>>();
                json!({"kind":"repair_positions","world_mm":updates})
            }
            _ => return Err(bad("policy does not match the requested defect")),
        };
        if budget.is_some_and(|x| x <= ZERO) {
            return Err(bad("max_displacement_mm must be positive"));
        }
        Ok((action, budget))
    }
    pub(super) fn displacement(&self, before: &Revision) -> Result<Q> {
        let key = before.region.as_ref().unwrap().key;
        let old = before.src()?.geometry(key, &before.changes)?;
        let new = self.src()?.geometry(key, &self.changes)?;
        let world = before.src()?.world(key.node)?;
        Ok(old
            .points
            .iter()
            .zip(new.points)
            .map(|(&a, b)| world.transform_vector3(a - b).length())
            .fold(ZERO, Q::max))
    }
}
