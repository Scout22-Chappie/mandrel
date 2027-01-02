use super::*;
use heal::{Audit, DeltaPolicy, Thresholds};

pub(super) struct Check {
    pub(super) audits: Vec<Audit>,
    pub(super) report: Value,
    pub(super) gap: Option<Q>,
    volume: Option<Q>,
    area: Q,
}

impl Assembly {
    pub(super) fn check(
        &self,
        rev: &Revision,
        c: &Value,
        prior: Option<&Check>,
        index: &assembly::Index,
    ) -> Result<Check> {
        let thresholds: Thresholds = serde_json::from_value(
            json!({"max_edge_mm":c["max_edge_mm"],"max_aspect":c["max_aspect_ratio"]}),
        )
        .map_err(bad)?;
        let mut audits = vec![];
        let mut report = vec![];
        let mut area = ZERO;
        let mut valid = true;
        let peers = assembly::Index::from_keys(rev, self.ranges.iter().map(|r| r.key).collect())?;
        for (i, r) in self.ranges.iter().enumerate() {
            // Check mutual chart containment separately. Outside objects see
            // the sewn shell, not a collection of open material pieces.
            let check = Audit::measure_using(rev, r.key, &thresholds, || {
                Ok(peers.inspect(rev, r.key, false)?.0)
            })?;
            if let Some(old) = prior {
                trial::audit(&old.audits[i], &check)?;
            }
            let mut summary = trial::summary(&check);
            valid &= summary["degenerate_faces"] == 0;
            summary["key"] = json!(r.key);
            report.push(summary);
            audits.push(check);
        }
        let g = &self.g;
        let parity = if self.ranges[0].transform.mirrored {
            -ONE
        } else {
            ONE
        };
        let mut canonical = BTreeMap::new();
        let mut directed = BTreeSet::new();
        let mut signed = ZERO;
        let origin = g.points[g.faces[0][0]];
        for &face in &g.faces {
            let ids = face.map(|i| *canonical.entry(g.points[i]).or_insert(i));
            directed.extend(edges(ids));
            let [a, b, d] = face.map(|i| g.points[i] - origin);
            let normal = (b - a).cross(d - a);
            signed += a.dot(normal);
            area += normal.length();
        }
        signed = signed * parity / num(6);
        area *= MID;
        if !area.is_finite() || !signed.is_finite() {
            return Err(Error::new(
                "fillet_precision_exceeded",
                "joint area or volume overflow",
            ));
        }
        let closed = valid
            && directed.len() == g.faces.len() * 3
            && directed.iter().all(|&(a, b)| directed.contains(&(b, a)));
        let mut gap = None;
        let mut hit = None;
        let mut wall = None;
        if valid {
            let tree = crate::contact::Solid::indexed(
                &g.points,
                g.faces.iter().copied().enumerate(),
                parity,
            );
            hit = tree.self_hit_indexed(|i| g.faces[i].map(|v| canonical[&g.points[v]]));
            if prior.is_some()
                && let Some(faces) = hit
            {
                return Err(
                    Error::new("fillet_self_intersection", "joint faces intersect")
                        .details(json!({"faces":faces,"primitive_ranges":self.ranges})),
                );
            }
            let contacts = index.query(rev, self.ranges[0].key, &tree, closed, true)?;
            gap = contacts.gap;
            if prior.is_some() {
                contacts.enforce(parameter(c, "min_clearance_mm", ZERO)?)?;
            }
            if let Some(limit) = c.get("min_wall_mm") {
                let limit = scalar(limit)?;
                if !closed || signed <= ZERO || hit.is_some() {
                    return Err(Error::new(
                        "precision_unverified",
                        "min_wall_mm requires a closed outward joint surface",
                    ));
                }
                let mut shortest = Q::MAX;
                for i in 0..g.faces.len() {
                    let distance =
                        tree.wall_chord(i, parity, |f| g.faces[f].map(|v| g.points[v]))?;
                    shortest = shortest.min(distance);
                    if prior.is_some() && distance < limit {
                        return Err(Error::new("fillet_topology_invalid", "joint wall too thin")
                            .details(json!({"face":i,"distance_mm":distance,"minimum_mm":limit})));
                    }
                }
                wall = Some(shortest);
            }
        }
        if prior.is_some() && closed && signed < ZERO {
            return Err(Error::new(
                "fillet_topology_invalid",
                "joint surface has inward winding",
            ));
        }
        let volume = (closed && signed != ZERO && hit.is_none()).then(|| signed.abs());
        let report = json!({"primitives":report,"area_mm2":area,"volume_mm3":volume,"self_hit":hit,"self_intersections":usize::from(hit.is_some()),"minimum_sampled_wall_mm":wall,"max_seam_gap_mm":self.seam_gap});
        Ok(Check {
            audits,
            report,
            gap,
            volume,
            area,
        })
    }

    pub(super) fn delta(
        before: &Check,
        after: &Check,
        prior: &Revision,
        next: &Revision,
        regions: &[Region],
        c: &Value,
    ) -> Result<Value> {
        let (limits, distance) = trial::budget(c)?;
        // Area and volume belong to the joined skin, not its open charts.
        let mut component = c.get("budget").cloned().unwrap_or_else(|| json!({}));
        component
            .as_object_mut()
            .unwrap()
            .remove("max_volume_change_mm3");
        component
            .as_object_mut()
            .unwrap()
            .remove("max_area_change_mm2");
        component["max_displacement_mm"] = json!(distance);
        let local = serde_json::from_value(component).map_err(bad)?;
        let mut parts = vec![];
        let mut moved = 0;
        let mut displacement = ZERO;
        let mut topology = false;
        let mut deforming = false;
        let mut uv = 0u64;
        let mut weights = 0u64;
        let mut material = false;
        let names = [
            "added_vertices",
            "removed_vertices",
            "added_faces",
            "removed_faces",
        ];
        let mut counts = [0u64; 4];
        let mut scoped = prior.clone();
        for ((region, a), b) in regions.iter().zip(&before.audits).zip(&after.audits) {
            let key = region.key;
            scoped.region = Some(region.clone());
            for saved in prior
                .selections
                .values()
                .chain(&prior.view.regions)
                .filter(|r| r.key == key)
            {
                for t in &saved.thickness {
                    t.check(&b.g.points, next.src()?.world(key.node)?)?;
                }
            }
            let policy = DeltaPolicy::fillet(
                key,
                &local,
                c["allow_deforming_topology"] == true,
                c["allow_drop_attributes"] == true,
            );
            let mut d = policy.diff(&scoped, next, a, b).map_err(|e| {
                let excess = e
                    .details
                    .as_ref()
                    .and_then(|d| d.pointer("/actual/max_displacement_mm"))
                    .is_some_and(|v| scalar(v).is_ok_and(|x| x > distance));
                let code = if excess {
                    "fillet_displacement_exceeded"
                } else if e.code == "repair_budget_exceeded" {
                    "fillet_budget_exceeded"
                } else {
                    "fillet_attribute_conflict"
                };
                Error::new(code, e.message.clone()).details(json!({"key":key,"error":e}))
            })?;
            if d["removed_vertices"] != 0 {
                for (flag, prefix) in [
                    ("preserve_uv", "/attributes/TEXCOORD_"),
                    ("preserve_skin", "/attributes/WEIGHTS_"),
                    ("preserve_morph", "/targets/"),
                ] {
                    if c[flag] == true
                        && d["attributes"]["streams"]
                            .as_object()
                            .unwrap()
                            .keys()
                            .any(|p| p.starts_with(prefix))
                    {
                        return Err(conflict("protected source rows would be lost")
                            .details(json!({"key":key,"flag":flag})));
                    }
                }
            }
            for (total, name) in counts.iter_mut().zip(names) {
                *total += d[name].as_u64().unwrap();
            }
            topology |= d["topology_changed"] == true;
            deforming |= d["attributes"]["deforming"] == true;
            uv += d["attributes"]["uv_rows_changed"].as_u64().unwrap();
            weights += d["attributes"]["weight_rows_changed"].as_u64().unwrap();
            material |= d["attributes"]["material_changed"] == true;
            displacement = displacement.max(scalar(&d["max_displacement_mm"])?);
            let n = d["scope"]["moved_vertices"].as_array().unwrap().len();
            moved += n;
            d["key"] = json!(key);
            d["moved_vertices"] = json!(n);
            parts.push(d);
        }
        let area = after.area - before.area;
        let volume = before.volume.zip(after.volume).map(|(a, b)| b - a);
        let mut delta = json!({"primitives":parts,"moved_vertices":moved,"topology_changed":topology,"area_change_mm2":area,"volume_change_mm3":volume,"max_displacement_mm":displacement,"attributes":{"deforming":deforming,"uv_rows_changed":uv,"weight_rows_changed":weights,"material_changed":material}});
        let mut exceeded = false;
        for (name, total) in names.into_iter().zip(counts) {
            delta[name] = json!(total);
            exceeded |= total > c["budget"][format!("max_{name}")].as_u64().unwrap_or(0);
        }
        let volume_limit = c["budget"]
            .get("max_volume_change_mm3")
            .map(scalar)
            .transpose()?;
        if exceeded
            || area.abs() > parameter(&c["budget"], "max_area_change_mm2", Q::MAX)?
            || volume_limit.is_some_and(|limit| volume.is_none_or(|d| d.abs() > limit))
        {
            return Err(Error::new(
                "fillet_budget_exceeded",
                "combined changes exceed budget or volume is unavailable",
            )
            .details(json!({"actual":delta,"expected":limits})));
        }
        Ok(delta)
    }
}
