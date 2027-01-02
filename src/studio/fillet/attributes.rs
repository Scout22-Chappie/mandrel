use super::*;

// Singular values of the world-space UV Jacobian. Scale is kept separate
// from anisotropy, so changing the atlas scale does not change the ratio.
fn stretch([a, b, c]: [V3; 3], [p, q, r]: [V2; 3]) -> Option<Q> {
    let (u, v) = (q - p, r - p);
    let (x, y) = (b - a, c - a);
    let j = x * v.y - y * u.y;
    let k = y * u.x - x * v.x;
    let area = j.cross(k).length();
    if area <= ZERO {
        return None;
    }
    let a = j.length_squared();
    let b = k.length_squared();
    let ratio = (a + b + (a - b).hypot(TWO * j.dot(k))) / (TWO * area);
    ratio.is_finite().then_some(ratio)
}

pub(super) fn measure(
    rev: &Revision,
    key: Key,
    g: &Geometry,
    band: &Band,
    first: usize,
) -> Result<Value> {
    let patch = rev.changes.get(&key);
    let extra = patch.map_or(&[][..], |p| p.topology.added.as_slice());
    let n = g.points.len() - extra.len();
    let streams = rev.src()?.attributes(key, n)?;
    let mut result = json!({});
    for (path, s) in streams.iter().filter(|(path, _)| {
        path.starts_with("/attributes/TEXCOORD_") || path.starts_with("/targets/")
    }) {
        let values = |i| s.values(s.edited(i, path, extra, patch));
        let mut max_error = ZERO;
        for id in first..g.points.len() {
            if g.removed.contains(&id) {
                continue;
            }
            let v = &extra[id - n];
            let actual = values(id)?;
            let mut reference = vec![ZERO; actual.len()];
            for (source, w) in v.source.into_iter().zip(v.bary.to_array()) {
                if w != ZERO {
                    for (r, x) in reference.iter_mut().zip(values(source)?) {
                        *r += x * w;
                    }
                }
            }
            for (x, y) in reference.into_iter().zip(actual) {
                max_error = max_error.max((x - y).abs());
            }
        }
        let mut entry =
            json!({"max_interpolation_component_error":max_error,"new_rows":g.points.len()-first});
        if path.starts_with("/attributes/TEXCOORD_") {
            let mut uv = BTreeMap::new();
            let mut worst = None;
            let mut singular = 0usize;
            for &i in &band.faces {
                let face = g.faces[i];
                for id in face {
                    if let std::collections::btree_map::Entry::Vacant(e) = uv.entry(id) {
                        let row = values(id)?;
                        if row.len() != 2 {
                            return Err(Error::new(
                                "fillet_attribute_conflict",
                                "UV stream is not VEC2",
                            ));
                        }
                        e.insert(V2::from_slice(&row));
                    }
                }
                if let Some(x) = stretch(face.map(|v| g.points[v]), face.map(|v| uv[&v])) {
                    worst = worst.max(Some(x));
                } else {
                    singular += 1;
                }
            }
            entry["max_stretch_ratio"] = json!(worst);
            entry["singular_faces"] = json!(singular);
        }
        result[path] = entry;
    }
    Ok(result)
}
