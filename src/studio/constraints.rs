//! Constraints are world-space quantities evaluated on stored positions.
use super::*;
use crate::fixed::*;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rule {
    pub key: Key,
    pub vertices: Vec<usize>,
    pub tolerance: Q,
    pub condition: Condition,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Condition {
    Fixed { world_mm: V3 },
    Plane { normal: V3, offset_mm: Q },
    Symmetry { normal: V3, offset_mm: Q },
    Length { mm: Q },
    Radius { center_mm: V3, mm: Q },
    Volume { mm3: Q },
    Gap { other: Key, min_mm: Q },
    EqualDistance,
    Parallel,
    Perpendicular,
    Tangent,
    CurvatureContinuity,
    Concentric,
}
impl Rule {
    fn geometry(&self, rev: &Revision, key: Key) -> Result<(Geometry, Vec<V3>)> {
        let src = rev.src()?;
        let world = src.world(key.node)?;
        let g = src.geometry(key, &rev.changes)?;
        let points = g
            .points
            .iter()
            .map(|&p| world.transform_point3(p))
            .collect();
        Ok((g, points))
    }
    fn residual(&self, rev: &Revision) -> Result<Q> {
        let (g, world) = self.geometry(rev, self.key)?;
        let points = self
            .vertices
            .iter()
            .map(|&i| {
                if g.removed.contains(&i) {
                    return Err(bad("constraint vertex removed"));
                }
                world
                    .get(i)
                    .copied()
                    .ok_or_else(|| bad("unknown constraint vertex"))
            })
            .collect::<Result<Vec<_>>>()?;
        let unit = |v: V3| {
            v.try_normalize()
                .ok_or_else(|| bad("zero constraint direction"))
        };
        let result = match (&self.condition, points.as_slice()) {
            (Condition::Fixed { world_mm }, [p]) => p.distance(*world_mm),
            (Condition::Plane { normal, offset_mm }, p) if !p.is_empty() => {
                let n = unit(*normal)?;
                p.iter()
                    .map(|q| (n.dot(*q) - *offset_mm).abs())
                    .fold(ZERO, Q::max)
            }
            (Condition::Symmetry { normal, offset_mm }, [p, q]) => {
                let n = unit(*normal)?;
                (*p - TWO * n * (n.dot(*p) - *offset_mm)).distance(*q)
            }
            (Condition::Length { mm }, [p, q]) if *mm > ZERO => (p.distance(*q) - *mm).abs(),
            (Condition::Radius { center_mm, mm }, p) if *mm > ZERO && !p.is_empty() => p
                .iter()
                .map(|q| (q.distance(*center_mm) - *mm).abs())
                .fold(ZERO, Q::max),
            (Condition::Volume { mm3 }, []) if *mm3 > ZERO => {
                (blockout::solid_at(&g, &world)? - *mm3).abs()
            }
            (Condition::Gap { other, min_mm }, []) if *other != self.key && *min_mm >= ZERO => {
                let (b, other_points) = self.geometry(rev, *other)?;
                blockout::solid_at(&g, &world)?;
                blockout::solid_at(&b, &other_points)?;
                let solid = |g: &Geometry, coords: &[V3]| {
                    crate::contact::Solid::indexed(coords, g.faces.iter().copied().enumerate(), ONE)
                };
                let (distance, _, penetration) =
                    solid(&g, &world).posed_contact(&solid(&b, &other_points), true, true);
                if penetration {
                    return Err(Error::new("constraint_conflict", "interpenetrating parts"));
                }
                (*min_mm - distance).max(ZERO)
            }
            (Condition::EqualDistance, [a, b, c, d]) => (a.distance(*b) - c.distance(*d)).abs(),
            (Condition::Concentric, [a, b, c, d]) => ((*a + *b) * MID).distance((*c + *d) * MID),
            (Condition::Parallel, [a, b, c, d]) => unit(*a - *b)?.cross(unit(*c - *d)?).length(),
            (Condition::Perpendicular, [a, b, c, d]) => unit(*a - *b)?.dot(unit(*c - *d)?).abs(),
            (Condition::Tangent, [a, b, c]) => unit(*b - *a)?.distance(unit(*c - *b)?),
            (Condition::CurvatureContinuity, [a, b, c, d, e]) => {
                let du = *c - *b;
                let dv = *d - *c;
                let curvature = |u: V3, v: V3| {
                    v.reject_from_normalized(u.normalize()) * (TWO / q(3)) / u.length_squared()
                };
                let angle = unit(du)?.distance(unit(dv)?);
                if angle > (q(1) / q(10000000u128)) {
                    return Err(Error::new(
                        "constraint_conflict",
                        "curvature join requires equal tangent directions",
                    ));
                }
                curvature(du, *a - TWO * *b + *c).distance(curvature(dv, *c - TWO * *d + *e))
            }
            _ => return Err(bad("invalid constraint parameters or arity")),
        };
        if !result.is_finite() || self.tolerance < ZERO {
            return Err(bad("invalid constraint residual or tolerance"));
        }
        Ok(result)
    }
}
impl Revision {
    pub(super) fn check_constraints(&self) -> Result<Value> {
        let mut results = BTreeMap::new();
        for (id, rule) in &self.view.constraints {
            let residual = rule.residual(self).map_err(|e| e.part(id))?;
            if residual > rule.tolerance {
                return Err(Error::new(
                    "constraint_conflict",
                    format!("{id} residual exceeds tolerance"),
                )
                .part(id)
                .details(json!({"constraint":id,"residual":residual,"tolerance":rule.tolerance})));
            }
            results.insert(id, residual);
        }
        Ok(json!(results))
    }
}

// Signed smooth equality coordinates for the native parameter tangent space.
// Inequalities (clearance, thickness and edit bounds) are enforced on the
// stored candidate, not approximated by a penalty in the objective.
impl Revision {
    pub(super) fn equality_coordinates(&self) -> Result<Vec<Q>> {
        use Condition::*;
        let mut out = Vec::new();
        for rule in self.view.constraints.values() {
            if matches!(rule.condition, Gap { .. } | CurvatureContinuity) {
                continue;
            }
            let (g, world) = rule.geometry(self, rule.key)?;
            let p = rule.vertices.iter().map(|&i| world[i]).collect::<Vec<_>>();
            match &rule.condition {
                Fixed { world_mm } => out.extend((p[0] - *world_mm).to_array()),
                Plane { normal, offset_mm } => {
                    out.extend(p.iter().map(|x| normal.normalize().dot(*x) - *offset_mm))
                }
                Symmetry { normal, offset_mm } => {
                    let n = normal.normalize();
                    out.extend((p[0] - TWO * n * (n.dot(p[0]) - *offset_mm) - p[1]).to_array());
                }
                Length { mm } => out.push(p[0].distance(p[1]) - *mm),
                Volume { mm3 } => out.push(blockout::solid_at(&g, &world)? - *mm3),
                Radius { center_mm, mm } => {
                    out.extend(p.iter().map(|x| x.distance(*center_mm) - *mm))
                }
                EqualDistance => out.push(p[0].distance(p[1]) - p[2].distance(p[3])),
                Concentric => out.extend(((p[0] + p[1] - p[2] - p[3]) * MID).to_array()),
                Parallel => out.extend(
                    (p[0] - p[1])
                        .normalize()
                        .cross((p[2] - p[3]).normalize())
                        .to_array(),
                ),
                Perpendicular => out.push((p[0] - p[1]).normalize().dot((p[2] - p[3]).normalize())),
                Tangent => {
                    out.extend(((p[1] - p[0]).normalize() - (p[2] - p[1]).normalize()).to_array())
                }
                Gap { .. } | CurvatureContinuity => unreachable!(),
            }
        }
        if !out.iter().all(|x| x.is_finite()) {
            return Err(Error::new(
                "constraint_conflict",
                "degenerate equality direction",
            ));
        }
        Ok(out)
    }
}
