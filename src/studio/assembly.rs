//! Immutable outside primitives for a single edit or preview. Participants
//! are never cached: each trial must test its own encoded geometry.
use super::*;
use crate::{
    contact::{BroadPhase, Solid},
    scene::Bounds,
};
use std::sync::OnceLock;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Index {
    keys: Vec<Key>,
    spatial: BroadPhase,
    solids: Vec<OnceLock<(Solid, bool)>>,
    window_overlap: Option<bool>,
}
#[derive(Default)]
pub(super) struct Contacts {
    pub gap: Option<Q>,
    pub hits: Vec<Value>,
    pub tested: usize,
}
impl Contacts {
    pub(super) fn enforce(&self, minimum: Q) -> Result<()> {
        if !self.hits.is_empty() {
            return Err(Error::new(
                "fillet_self_intersection",
                "repair penetrates another primitive",
            )
            .details(json!({"locations":self.hits})));
        }
        if let Some(measured) = self.gap
            && measured < minimum
        {
            return Err(
                Error::new("fillet_radius_too_large", "assembly clearance violated")
                    .details(json!({"measured_mm":measured,"minimum_mm":minimum})),
            );
        }
        Ok(())
    }
}

// Ignore accessor min/max metadata: it may be stale after a sparse edit or
// user export. An affine image of a box is bounded by its eight corners.
fn world_bounds(
    rev: &Revision,
    key: Key,
    shared: &mut BTreeMap<(usize, usize), Bounds>,
) -> Result<Bounds> {
    let src = rev.src()?;
    let (mesh, _) = src.binding(key)?;
    let binding = (mesh, key.primitive);
    let local = if let Some(b) = shared.get(&binding) {
        *b
    } else {
        let (positions, _) = src.triangle_streams(key)?;
        let first = positions.position_mm(0)?;
        let mut b = Bounds {
            min: first,
            max: first,
        };
        for i in 1..positions.count {
            let p = positions.position_mm(i)?;
            b.min = b.min.min(p);
            b.max = b.max.max(p);
        }
        shared.insert(binding, b);
        b
    };
    let mut b = local;
    if let Some(change) = rev.changes.get(&key) {
        for p in change
            .positions
            .values()
            .copied()
            .chain(change.topology.added.iter().map(|v| v.point))
        {
            b.min = b.min.min(p);
            b.max = b.max.max(p);
        }
    }
    transformed(b, src.world(key.node)?, key)
}
fn transformed(b: Bounds, world: Affine, key: Key) -> Result<Bounds> {
    if world == Affine::IDENTITY {
        return Ok(b);
    }
    let mut out = Bounds {
        min: V3::splat(Q::MAX),
        max: V3::splat(-Q::MAX),
    };
    for mask in 0..8 {
        let p = world.transform_point3(V3::from_array(std::array::from_fn(|k| {
            if mask & (1 << k) == 0 {
                b.min[k]
            } else {
                b.max[k]
            }
        })));
        if !p.is_finite() {
            return Err(
                Error::new("precision_unverified", "assembly bounds overflow")
                    .details(json!({"key":key})),
            );
        }
        out.min = out.min.min(p);
        out.max = out.max.max(p);
    }
    Ok(out)
}
impl Index {
    pub(super) fn new(rev: &Revision, active: impl Iterator<Item = Key>) -> Result<Self> {
        let selected: BTreeSet<_> = active.collect();
        let keys = blockout::keys(rev.src()?)?
            .into_iter()
            .filter(|k| !selected.contains(k))
            .collect();
        Self::from_keys(rev, keys)
    }
    pub(super) fn from_keys(rev: &Revision, keys: Vec<Key>) -> Result<Self> {
        let mut shared = BTreeMap::new();
        let bounds = keys
            .iter()
            .map(|&k| world_bounds(rev, k, &mut shared))
            .collect::<Result<_>>()?;
        Ok(Self {
            spatial: BroadPhase::new(bounds),
            solids: (0..keys.len()).map(|_| OnceLock::new()).collect(),
            keys,
            window_overlap: None,
        })
    }
    // Include the entire source shell, not only the window: a distant
    // enclosed part can violate containment even without triangle contact.
    pub(super) fn bind_window_world(&mut self, target: Bounds) {
        let mut overlap = false;
        let Ok(()) = self.spatial.visit(target, ZERO, |_, _| {
            overlap = true;
            Ok::<_, std::convert::Infallible>(ZERO)
        });
        self.window_overlap = Some(overlap);
    }
    pub(super) fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub(super) fn query(
        &self,
        rev: &Revision,
        key: Key,
        solid: &Solid,
        closed: bool,
        nearest: bool,
    ) -> Result<Contacts> {
        let mut hits = Vec::new();
        let mut tested = 0;
        let mut best = Q::MAX;
        self.spatial.visit(
            solid.bounds(),
            if nearest { Q::MAX } else { ZERO },
            |i, limit| -> Result<Q> {
                let other = self.keys[i];
                if other == key {
                    return Ok(limit);
                }
                let cell = &self.solids[i];
                let (tree, is_closed) = match cell.get() {
                    Some(entry) => entry,
                    None => {
                        let entry = rev.indexed_solid(other)?;
                        cell.get_or_init(|| entry)
                    }
                };
                let (d2, points, hit) = solid.contact_squared(tree, closed, *is_closed);
                tested += 1;
                if hit {
                    hits.push((
                        other,
                        json!({"keys":[key,other],"distance_mm":d2.sqrt(),"witness_mm":points}),
                    ));
                }
                best = best.min(if hit { ZERO } else { d2 });
                // Keep checking all overlapping boxes even after gap zero: a
                // harmless touching face must not mask a penetrating neighbour.
                Ok(limit.min(best))
            },
        )?;
        hits.sort_unstable_by_key(|(key, _)| *key);
        Ok(Contacts {
            gap: (nearest && tested > 0).then(|| best.sqrt()),
            hits: hits.into_iter().map(|(_, v)| v).collect(),
            tested,
        })
    }
    pub(super) fn inspect(
        &self,
        rev: &Revision,
        key: Key,
        nearest: bool,
    ) -> Result<(Value, Option<Q>)> {
        let mut d = rev.defects(key)?;
        let mut measurement = Contacts::default();
        if !self.keys.is_empty() && d["degenerate"] == json!([]) {
            let (tree, closed) = rev.indexed_solid(key)?;
            measurement = self.query(rev, key, &tree, closed, nearest)?;
        }
        d["penetration"] = Value::Array(measurement.hits);
        Ok((d, measurement.gap))
    }
    pub(super) fn protect_seams(
        &self,
        before: &Revision,
        after: &Revision,
        keys: &[Key],
    ) -> Result<()> {
        let nodes: BTreeSet<_> = keys.iter().map(|k| k.node).collect();
        if self.window_overlap == Some(false) || !self.keys.iter().any(|k| nodes.contains(&k.node))
        {
            return Ok(());
        }
        let mut displaced = BTreeSet::new();
        let mut lost = BTreeSet::new();
        let edge = |p: V3, q: V3| if p < q { (p, q) } else { (q, p) };
        for &k in keys {
            let old = overview::world_geometry(before, k)?;
            let new = overview::world_geometry(after, k)?;
            for (i, &p) in old.points.iter().enumerate() {
                if !old.removed.contains(&i)
                    && (new.removed.contains(&i) || new.points.get(i) != Some(&p))
                {
                    displaced.insert(p);
                }
            }
            if old.faces != new.faces {
                for (i, &f) in old.faces.iter().enumerate() {
                    if new.faces.get(i) != Some(&f) {
                        for (a, b) in edges(f) {
                            lost.insert(edge(old.points[a], old.points[b]));
                        }
                    }
                }
                for (a, b) in new.faces.iter().flat_map(|&f| edges(f)) {
                    if lost.is_empty() {
                        break;
                    }
                    lost.remove(&edge(new.points[a], new.points[b]));
                }
            }
        }
        if displaced.is_empty() && lost.is_empty() {
            return Ok(());
        }
        let domain = Bounds::from_points(
            displaced
                .iter()
                .copied()
                .chain(lost.iter().flat_map(|&(p, q)| [p, q])),
        );
        self.spatial.visit(domain, ZERO, |i, _| -> Result<Q> {
            let other = self.keys[i];
            if nodes.contains(&other.node) {
                let g = overview::world_geometry(before, other)?;
                for (face, &f) in g.faces.iter().enumerate() {
                    for (a, b) in edges(f) {
                        if displaced.contains(&g.points[a])
                            || lost.contains(&edge(g.points[a], g.points[b]))
                        {
                            return Err(Error::new(
                                "fillet_attribute_conflict",
                                "unlisted material primitive shares a changed vertex or split edge",
                            )
                            .details(json!({"key":other,"face":face,"edge":[a,b]})));
                        }
                    }
                }
            }
            Ok(ZERO)
        })
    }
    pub(super) fn validate_local(
        &self,
        before: &Revision,
        after: &Revision,
        keys: &[Key],
        c: &Value,
    ) -> Result<Value> {
        let minimum = c
            .get("min_clearance_mm")
            .map(Q::deserialize)
            .transpose()
            .map_err(bad)?;
        if minimum.is_some_and(|m| m <= ZERO) {
            return Err(bad("positive min_clearance_mm required"));
        }
        if self.keys.is_empty() {
            if minimum.is_some() {
                return Err(Error::new(
                    "precision_unverified",
                    "min_clearance_mm requires an outside primitive",
                ));
            }
            return Ok(Value::Null);
        }
        self.protect_seams(before, after, keys)?;
        let measure = |rev: &Revision| -> Result<Contacts> {
            if minimum.is_none() && self.window_overlap == Some(false) {
                return Ok(Contacts::default());
            }
            let (tree, closed) = if keys.len() == 1 {
                rev.indexed_solid(keys[0])?
            } else {
                joined(rev, keys)?
            };
            self.query(rev, keys[0], &tree, closed, minimum.is_some())
        };
        let post = measure(after)?;
        post.enforce(minimum.unwrap_or(ZERO))?;
        let prior = if minimum.is_some() {
            measure(before)?
        } else {
            Contacts::default()
        };
        Ok(
            json!({"primitives":self.keys.len(),"narrow_phase_pairs":post.tested,"before_clearance_mm":prior.gap,"clearance_mm":post.gap,"penetrations":post.hits}),
        )
    }
}

fn joined(rev: &Revision, keys: &[Key]) -> Result<(Solid, bool)> {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    let mut positions = BTreeMap::new();
    let g = fillet::joined_geometry(rev, keys)?;
    for f in g.faces {
        faces.push(f.map(|v| {
            *positions.entry(g.points[v]).or_insert_with(|| {
                points.push(g.points[v]);
                points.len() - 1
            })
        }));
    }
    super::repair::surface(&points, &faces, keys[0])
}
