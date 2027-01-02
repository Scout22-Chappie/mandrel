//! Each POSITION component is stored in metres, in its own node's lattice.
//! Only compensate for its last-bit rounding, never for a modelling gap.
use super::*;
use reconstruction::Plan;

pub(super) struct Transform {
    world: Affine,
    inverse: Affine,
    radius: V3,
    pub(super) mirrored: bool,
}

impl Transform {
    pub(super) fn new(world: Affine) -> Self {
        // Half a metre-stream ULP in local mm, propagated through each
        // matrix row, plus at most three half-ULPs for the rounded products.
        let ulp = Q::ULP;
        let radius = V3::from_array(std::array::from_fn(|i| {
            world
                .basis
                .0
                .iter()
                .map(|v| v[i].abs() * (num(500) * ulp))
                .sum::<Q>()
                + num(3) * ulp
        }));
        Self {
            world,
            inverse: world.inverse(),
            radius,
            mirrored: world.basis.determinant() < ZERO,
        }
    }
    fn stored(&self, p: V3) -> V3 {
        self.world
            .transform_point3(self.inverse.transform_point3(p) / num(1000) * num(1000))
    }
}

impl Assembly {
    pub(super) fn cross_node(&self) -> bool {
        self.ranges
            .iter()
            .any(|r| r.key.node != self.ranges[0].key.node)
    }
    pub(super) fn raw_point(&self, i: usize) -> V3 {
        self.raw.get(&i).copied().unwrap_or(self.g.points[i])
    }
    pub(super) fn convexity(&self, band: &Band) -> &'static str {
        let sign = detection::convexity(&self.g, band);
        match (self.ranges[0].transform.mirrored, sign) {
            (true, "convex") => "concave",
            (true, "concave") => "convex",
            _ => sign,
        }
    }
    pub(super) fn join_seams(&mut self) -> Result<()> {
        let radius = self
            .ranges
            .iter()
            .fold(V3::ZERO, |r, part| r.max(part.transform.radius));
        let limit = radius * TWO;
        // Bucket two coordinates, range-query the third. The bucket is wider
        // than the search interval, including for negative raw coordinates.
        let bits = 257u32 - limit.x.max(limit.y).max(limit.z).0.leading_zeros();
        let cells = |v: Q, r: Q| {
            let a = (v - r).0 >> bits;
            let b = (v + r).0 >> bits;
            std::iter::once(a).chain((a != b).then_some(b))
        };
        let mut index = BTreeMap::new();
        let mut copies = BTreeMap::new();
        for (part, r) in self.ranges.iter().enumerate() {
            for id in r.first_vertex..r.first_vertex + r.vertex_count {
                if self.g.removed.contains(&id) {
                    continue;
                }
                let p = self.g.points[id];
                let mut match_point = None;
                let mut direct = false;
                for x in cells(p.x, limit.x) {
                    for y in cells(p.y, limit.y) {
                        let lo = (x, y, p.z - limit.z, 0usize);
                        let hi = (x, y, p.z + limit.z, usize::MAX);
                        for (&(_, _, _, j), &k) in index.range(lo..=hi) {
                            let other: &Range = &self.ranges[k];
                            if other.key.node == r.key.node {
                                continue;
                            }
                            let stored = self.raw_point(j);
                            if r.transform.world == other.transform.world && p != stored {
                                continue;
                            }
                            let d = p - stored;
                            let delta = V3::new(d.x.abs(), d.y.abs(), d.z.abs());
                            let bound = r.transform.radius + other.transform.radius;
                            if delta.max(bound) != bound {
                                continue;
                            }
                            let q = self.g.points[j];
                            direct |= q == stored;
                            if match_point.replace(q).is_some_and(|prior| prior != q)
                                || copies
                                    .insert((other.key.node, q), stored)
                                    .is_some_and(|prior| prior != stored)
                                || copies
                                    .insert((r.key.node, q), p)
                                    .is_some_and(|prior| prior != p)
                            {
                                return Err(conflict(
                                    "ambiguous cross-node seam at storage precision",
                                )
                                .details(json!({"key":r.key,"vertex":id-r.first_vertex})));
                            }
                            // Squared Q distances this small underflow. L1 is
                            // a conservative bound even at a single raw bit.
                            self.seam_gap = self.seam_gap.max(delta.x + delta.y + delta.z);
                        }
                    }
                }
                if let Some(q) = match_point
                    && q != p
                {
                    if !direct {
                        return Err(conflict(
                            "transitive storage rounding cannot certify a shared seam",
                        )
                        .details(json!({"key":r.key,"vertex":id-r.first_vertex})));
                    }
                    self.raw.insert(id, p);
                    self.g.points[id] = q;
                }
                index.insert((p.x.0 >> bits, p.y.0 >> bits, p.z, id), part);
            }
        }
        Ok(())
    }
    // Signed permutations and nested scales often have an exact common
    // lattice. Round each axis once on the coarsest chart, not independently
    // on both sides. For general rotations keep the design target and audit
    // the actual per-node round trip in join_seams.
    fn common(&self, p: V3, parts: &[usize]) -> V3 {
        let mut q = p;
        let mut scale = V3::ZERO;
        for &i in parts {
            let t = &self.ranges[i].transform;
            let v = t.stored(p);
            for k in 0..3 {
                if t.radius[k] > scale[k] {
                    scale[k] = t.radius[k];
                    q[k] = v[k];
                }
            }
        }
        if q.is_finite()
            && parts
                .iter()
                .all(|&i| self.ranges[i].transform.stored(q) == q)
        {
            q
        } else {
            p
        }
    }
    pub(super) fn align_projection(&self, positions: &mut BTreeMap<V3, V3>) {
        if !self.cross_node() {
            return;
        }
        let mut owners = BTreeMap::<V3, Vec<usize>>::new();
        for (k, r) in self.ranges.iter().enumerate() {
            for id in r.first_vertex..r.first_vertex + r.vertex_count {
                let p = self.g.points[id];
                if positions.contains_key(&p) && !self.g.removed.contains(&id) {
                    let parts = owners.entry(p).or_default();
                    if parts.last() != Some(&k) {
                        parts.push(k);
                    }
                }
            }
        }
        for (p, parts) in owners {
            if parts.len() > 1
                && let Some(target) = positions.get_mut(&p)
                && *target != p
            {
                *target = self.common(*target, &parts);
            }
        }
    }
    pub(super) fn prepare_plans(&self, plans: &mut [Plan]) {
        if !self.cross_node() {
            return;
        }
        let mut first = BTreeMap::new();
        let mut shared = BTreeMap::<V3, Vec<usize>>::new();
        for (i, plan) in plans.iter().enumerate() {
            for &p in plan.moved.values().chain(plan.added.iter().map(|v| &v.0)) {
                if let Some(j) = first.insert(p, i)
                    && i != j
                {
                    shared.entry(p).or_insert_with(|| vec![j]).push(i);
                }
            }
        }
        let aligned: BTreeMap<_, _> = shared
            .into_iter()
            .map(|(p, parts)| (p, self.common(p, &parts)))
            .collect();
        for (r, plan) in self.ranges.iter().zip(plans) {
            for v in plan
                .moved
                .values_mut()
                .chain(plan.added.iter_mut().map(|v| &mut v.0))
            {
                if let Some(&q) = aligned.get(v) {
                    *v = q;
                }
            }
            if r.transform.mirrored != self.ranges[0].transform.mirrored {
                for tri in &mut plan.triangles {
                    tri.swap(1, 2);
                }
                // Sources need not be triangles (a split may depend on a
                // previously added row); keep each weight paired with its ID.
                for (_, ids, weights) in &mut plan.added {
                    ids.swap(1, 2);
                    weights.swap(1, 2);
                }
            }
        }
    }
}
