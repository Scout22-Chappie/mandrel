use super::*;
impl Revision {
    pub(super) fn indexed_solid(&self, key: Key) -> Result<(crate::contact::Solid, bool)> {
        let src = self.src()?;
        let mut g = src.geometry(key, &self.changes)?;
        let world = src.world(key.node)?;
        for p in &mut g.points {
            *p = world.transform_point3(*p)
        }
        surface(&g.points, &g.faces, key)
    }
    pub(super) fn inspect_defects(&self, key: Key) -> Result<Value> {
        Ok(assembly::Index::new(self, std::iter::once(key))?
            .inspect(self, key, false)?
            .0)
    }
}
pub(super) fn surface(
    points: &[V3],
    faces: &[[usize; 3]],
    key: Key,
) -> Result<(crate::contact::Solid, bool)> {
    if faces.is_empty() {
        return Err(bad("empty assembly surface").details(json!({"key":key})));
    }
    let mut directed = BTreeSet::new();
    for (i, &f) in faces.iter().enumerate() {
        let [a, b, c] = f.map(|v| points[v]);
        let n = (b - a).cross(c - a).length_squared();
        if !n.is_finite() || n <= ZERO {
            return Err(
                Error::new("precision_unverified", "invalid assembly triangle")
                    .details(json!({"key":key,"face":i})),
            );
        }
        directed.extend(edges(f));
    }
    let closed = directed.len() == 3 * faces.len()
        && directed.iter().all(|&(a, b)| directed.contains(&(b, a)));
    Ok((
        crate::contact::Solid::indexed(points, faces.iter().copied().enumerate(), ONE),
        closed,
    ))
}
fn count(d: &Value, name: &str) -> usize {
    if name == "self_hit" {
        usize::from(!d[name].is_null())
    } else {
        d[name].as_array().unwrap().len()
    }
}
impl Session {
    pub(super) fn repair(&mut self, defect: &str, action: glb::Edit) -> Result<Value> {
        use glb::Edit::*;
        let key = self
            .current
            .region
            .as_ref()
            .ok_or_else(|| bad("select a repair region"))?
            .key;
        if !matches!(
            (defect, &action),
            ("coincident_pairs", Weld { .. } | MergeEdges { .. })
                | (
                    "degenerate" | "self_hit" | "penetration",
                    RepairPositions { .. }
                )
                | ("flipped", FlipFaces { .. })
                | ("boundary", Fill { .. } | Bridge { .. } | AddFace { .. })
                | (
                    "nonmanifold",
                    SeparateEdge { .. } | SeparateFan { .. } | RemoveDuplicateFaces { .. }
                )
                | ("degenerate_uv", RepairUv { .. })
                | ("invalid_weights", RepairWeights { .. })
        ) {
            return Err(bad("explicit matching defect and repair strategy required"));
        }
        let before = self.current.inspect_defects(key)?;
        if count(&before, defect) == 0 {
            return Err(bad(format!("no {defect} to repair")));
        }
        let edit = self.mesh_edit(action)?;
        let after = self.current.inspect_defects(key)?;
        if count(&after, defect) >= count(&before, defect) {
            return Err(
                Error::new("repair_failed", format!("no reduction in {defect}")).details(after),
            );
        }
        for k in [
            "degenerate",
            "nonmanifold",
            "self_hit",
            "flipped",
            "penetration",
            "invalid_weights",
            "degenerate_uv",
        ] {
            if count(&after, k) > count(&before, k) {
                return Err(
                    Error::new("repair_failed", format!("repair introduced {k}")).details(after),
                );
            }
        }
        Ok(
            json!({"key":key,"defect":defect,"before":before,"after":after,"edit":edit,"remaining":count(&after,defect)}),
        )
    }
}
