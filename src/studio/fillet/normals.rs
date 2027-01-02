//! Fillet shading is an instance-local attribute edit, never a position edit.
use super::*;
use glb::stream::Stream;

const NORMAL: &str = "/attributes/NORMAL";
const TANGENT: &str = "/attributes/TANGENT";

fn conflict(key: impl Into<Option<Key>>, vertex: Option<usize>, reason: &str) -> Error {
    let key = key.into();
    Error::new("fillet_attribute_conflict", reason).details(json!({
        "key":key,"vertex":vertex,"stage":"normal_frame","reason":reason,
        "suggestion":"check the selected shading groups, tangent handedness and morph targets"
    }))
}

pub(super) fn available(current: &Revision, key: Key) -> Result<bool> {
    let (_, primitive) = current.src()?.binding(key)?;
    Ok(primitive["attributes"].get("NORMAL").is_some())
}

struct Streams<'a> {
    map: BTreeMap<String, Stream<'a>>,
    patch: Option<&'a Patch>,
    world: Affine,
}

impl<'a> Streams<'a> {
    fn read(current: &'a Revision, key: Key) -> Result<Self> {
        let src = current.src()?;
        let count = src.triangle_streams(key)?.0.count;
        let map = src.attributes(key, count)?;
        map.get(NORMAL)
            .ok_or_else(|| conflict(key, None, "missing NORMAL stream"))?
            .continuous(3)?;
        if let Some(t) = map.get(TANGENT) {
            t.continuous(4)?;
        }
        Ok(Self {
            map,
            patch: current.changes.get(&key),
            world: src.world(key.node)?,
        })
    }

    fn values(&self, name: &str, id: usize) -> Result<Vec<Q>> {
        let stream = &self.map[name];
        let added = self.patch.map_or(&[][..], |p| p.topology.added.as_slice());
        stream.values(stream.edited(id, name, added, self.patch))
    }
}

pub(super) fn world_normals(current: &Revision, key: Key) -> Result<Option<Vec<V3>>> {
    if !available(current, key)? {
        return Ok(None);
    }
    let streams = Streams::read(current, key)?;
    let count = streams.map[NORMAL].count + streams.patch.map_or(0, |p| p.topology.added.len());
    let to_world = streams.world.basis.inverse().transpose();
    let mut normals = vec![V3::ZERO; count];
    for (id, n) in normals.iter_mut().enumerate() {
        if !streams
            .patch
            .is_some_and(|p| p.topology.removed.contains(&id))
        {
            *n = (to_world * V3::from_slice(&streams.values(NORMAL, id)?)).normalize_or_zero();
        }
    }
    Ok(Some(normals))
}

fn outer(v: V3) -> Matrix3 {
    Matrix3(v.to_array().map(|x| v * x))
}

// Center the algebraic sphere equations before eliminating the common squared radius.
fn sphere_center(g: &Geometry, band: &Band, world: Affine) -> Result<V3> {
    let points = band
        .sections
        .iter()
        .flat_map(|s| &s.ids)
        .map(|&i| world.transform_point3(g.points[i]));
    let count: usize = band.sections.iter().map(|s| s.ids.len()).sum();
    let mean = points.clone().sum::<V3>() / num(count);
    let mut gram = Matrix3::ZERO;
    let mut rhs = V3::ZERO;
    for p in points {
        let d = p - mean;
        gram += outer(d);
        rhs += d * d.length_squared();
    }
    let center = mean + gram.solve(rhs / TWO);
    if !center.is_finite() {
        return Err(Error::new(
            "fillet_insufficient_samples",
            "sphere fit needs non-coplanar samples",
        ));
    }
    Ok(center)
}

fn angle(a: V3, b: V3) -> Q {
    a.cross(b).length().atan2(a.dot(b))
}

fn profile_normal(s: &Section, p: V3, kind: &str) -> V3 {
    let d = p - s.center;
    if matches!(kind, "sphere" | "variable_fillet") {
        // Envelope contact is radial from the rolling sphere, not its section circle.
        return d.normalize();
    }
    (d - s.axis * d.dot(s.axis)).normalize()
}

// Only IDs on the band are eligible. A seam copy has the same profile parameters,
// but never shares a vertex accumulator or tangent with the other smoothing group.
fn targets(
    g: &Geometry,
    key: Key,
    world: Affine,
    band: &Band,
    mode: &str,
) -> Result<BTreeMap<usize, V3>> {
    resolve(
        g,
        Some(key),
        world,
        band,
        mode,
        world.basis.determinant().signum(),
    )
}

// A partial material chart can lack either support or whole stations. Fit
// once in the complete world chart before routing targets by source key.
// The instance determinant still matters even though points are in world.
pub(super) fn joint_targets(
    g: &Geometry,
    band: &Band,
    mirrored: bool,
) -> Result<BTreeMap<usize, V3>> {
    resolve(
        g,
        None,
        Affine::IDENTITY,
        band,
        "analytic",
        if mirrored { -ONE } else { ONE },
    )
}

fn resolve(
    g: &Geometry,
    key: Option<Key>,
    world: Affine,
    band: &Band,
    mode: &str,
    sign: Q,
) -> Result<BTreeMap<usize, V3>> {
    let sphere = match mode {
        "sphere" if band.kind != "sphere" => Some(sphere_center(g, band, world)?),
        "analytic" | "sphere" | "cylinder" | "area" | "angle" | "fitted" => None,
        _ => return Err(bad(format!("unknown normal_mode {mode}"))),
    };
    let loft = (mode == "analytic" && band.kind == "curvature_blend")
        .then(|| g2::Loft::new(g, band, world, surface::closed(g, band)))
        .transpose()?;
    let mut stations = BTreeMap::new();
    let mut slots = BTreeMap::new();
    for (i, s) in band.sections.iter().enumerate() {
        for &v in &s.ids {
            stations.insert(g.points[v], i);
            slots.insert(v, i);
        }
    }
    for &f in &band.faces {
        for v in g.faces[f] {
            if let Some(&s) = stations.get(&g.points[v]) {
                slots.entry(v).or_insert(s);
            }
        }
    }
    let mut sums = BTreeMap::<usize, V3>::new();
    let mut fit = BTreeMap::<usize, Matrix3>::new();
    let weighted = matches!(mode, "area" | "angle" | "fitted");
    let mut accumulate = |face: [usize; 3]| {
        if !face.iter().any(|v| slots.contains_key(v)) {
            return;
        }
        let [a, b, c] = face.map(|i| g.points[i]);
        let ab = world.basis * (b - a);
        let ac = world.basis * (c - a);
        // Reflected nodes reverse winding, not the stored local outward normal.
        let area = ab.cross(ac) * sign;
        for (i, v) in face.into_iter().enumerate() {
            if !slots.contains_key(&v) {
                continue;
            }
            let sum = sums.entry(v).or_default();
            if matches!(mode, "angle" | "fitted") {
                let (u, w) = [(ab, ac), (ac - ab, -ab), (-ac, ab - ac)][i];
                if mode == "fitted" {
                    *fit.entry(v).or_default() += outer(u.normalize()) + outer(w.normalize());
                }
                *sum += area.normalize() * angle(u, w);
            } else {
                *sum += area;
            }
        }
    };
    if weighted {
        g.faces.iter().copied().for_each(accumulate);
    } else {
        for &f in &band.faces {
            accumulate(g.faces[f]);
        }
    }
    for (&v, sum) in &mut sums {
        let winding = sum
            .try_normalize()
            .ok_or_else(|| conflict(key, Some(v), "undefined incident normal"))?;
        let p = world.transform_point3(g.points[v]);
        let station = slots[&v];
        let s = &band.sections[station];
        let mut n = match mode {
            "area" | "angle" => winding,
            // Least-squares tangent plane through this sample: minimize squared
            // incident edge projections subject to n·winding = 1 (up to scale).
            "fitted" => (fit[&v] + outer(winding)).solve(winding).normalize(),
            "cylinder" => profile_normal(s, p, "cylinder"),
            "sphere" => (p - sphere.unwrap_or(s.center)).normalize(),
            _ => match &loft {
                Some(loft) => loft.normal(station, s, p),
                None => profile_normal(s, p, &band.kind),
            },
        };
        if !n.is_finite() || n.dot(winding) == ZERO {
            return Err(conflict(key, Some(v), "ambiguous normal orientation"));
        }
        if n.dot(winding) < ZERO {
            n = -n;
        }
        *sum = n;
    }
    if sums.is_empty() {
        return Err(conflict(
            key,
            None,
            "no incident faces on the selected profile",
        ));
    }
    Ok(sums)
}

pub(super) fn inspect(current: &Revision, key: Key, band: &Band) -> Result<Value> {
    inspect_from(current, key, |world| {
        let g = current.src()?.geometry(key, &current.changes)?;
        targets(&g, key, world, band, "analytic")
    })
}

pub(super) fn inspect_targets(
    current: &Revision,
    key: Key,
    values: impl IntoIterator<Item = (usize, V3)>,
) -> Result<Value> {
    inspect_from(current, key, |_| Ok(values))
}

fn inspect_from<I: IntoIterator<Item = (usize, V3)>>(
    current: &Revision,
    key: Key,
    source: impl FnOnce(Affine) -> Result<I>,
) -> Result<Value> {
    if !available(current, key)? {
        return Ok(json!({"available":false,"max_normal_error_deg":0,"errors_deg":{}}));
    }
    let streams = Streams::read(current, key)?;
    let to_world = streams.world.basis.inverse().transpose();
    let tangent = streams.map.contains_key(TANGENT);
    let mut errors = BTreeMap::new();
    let mut max_error = ZERO;
    let mut max_skew = ZERO;
    let mut invalid = Vec::new();
    let mut invalid_tangents = Vec::new();
    let epsilon = ONE / num(1_000_000);
    for (v, target) in source(streams.world)? {
        let n = V3::from_slice(&streams.values(NORMAL, v)?);
        let actual = (to_world * n).normalize_or_zero();
        let error = if actual == V3::ZERO {
            num(180)
        } else {
            angle(actual, target).to_degrees()
        };
        if (n.length_squared() - ONE).abs() > epsilon {
            invalid.push(v);
        }
        errors.insert(v, error);
        max_error = max_error.max(error);
        if tangent {
            let row = streams.values(TANGENT, v)?;
            let t = V3::from_slice(&row);
            if (t.length_squared() - ONE).abs() > epsilon || row[3].abs() != ONE {
                invalid_tangents.push(v);
            }
            max_skew = max_skew.max((angle(n, t) - RIGHT).abs().to_degrees());
        }
    }
    Ok(
        json!({"available":true,"max_normal_error_deg":max_error,"errors_deg":errors,
        "invalid_normal_vertices":invalid,"tangent_available":tangent,
        "max_tangent_skew_deg":max_skew,"invalid_tangent_vertices":invalid_tangents}),
    )
}

fn orthogonal(key: Key, v: usize, n: V3, tangent: &[Q]) -> Result<[Q; 4]> {
    if tangent[3].abs() != ONE {
        return Err(conflict(
            key,
            Some(v),
            "TANGENT handedness must be +1 or -1",
        ));
    }
    let t = n
        .cross(V3::from_slice(tangent))
        .cross(n)
        .try_normalize()
        .ok_or_else(|| {
            conflict(
                key,
                Some(v),
                "tangent projection is singular; reconstruct the UV frame",
            )
        })?;
    Ok([t.x, t.y, t.z, tangent[3]])
}

pub(super) fn fix(session: &mut Session, key: Key, band: &Band, mode: &str) -> Result<Value> {
    fix_from(session, key, mode, |current, world| {
        let g = current.src()?.geometry(key, &current.changes)?;
        targets(&g, key, world, band, mode)
    })
}

pub(super) fn fix_targets(
    session: &mut Session,
    key: Key,
    mode: &str,
    values: impl IntoIterator<Item = (usize, V3)>,
) -> Result<Value> {
    fix_from(session, key, mode, |_, _| Ok(values))
}

fn fix_from<I: IntoIterator<Item = (usize, V3)>>(
    session: &mut Session,
    key: Key,
    mode: &str,
    source: impl FnOnce(&Revision, Affine) -> Result<I>,
) -> Result<Value> {
    let current = &session.current;
    let streams = Streams::read(current, key)?;
    let region = current.region.as_ref().filter(|r| r.key == key);
    let to_local = streams.world.basis.transpose();
    let tangent = streams.map.contains_key(TANGENT);
    let mut edits = Vec::new();
    let mut locked = 0;
    let mut eligible = 0;
    for (v, target) in source(current, streams.world)? {
        if region.is_some_and(|r| !r.free.contains(&v)) {
            locked += 1;
            continue;
        }
        eligible += 1;
        let n = (to_local * target).normalize();
        let old = streams.values(NORMAL, v)?;
        let start = edits.len();
        if old != n.to_array() {
            edits.push(asset::Edit::Attribute {
                vertex: v,
                name: "NORMAL".into(),
                values: n.to_array().to_vec(),
            });
        }
        if tangent {
            let row = streams.values(TANGENT, v)?;
            let t = orthogonal(key, v, n, &row)?;
            if row != t {
                edits.push(asset::Edit::Attribute {
                    vertex: v,
                    name: "TANGENT".into(),
                    values: t.to_vec(),
                });
            }
        }
        if edits.len() != start {
            for path in streams.map.keys().filter(|p| {
                p.starts_with("/targets/") && (p.ends_with("/NORMAL") || p.ends_with("/TANGENT"))
            }) {
                if streams.values(path, v)?.iter().any(|&x| x != ZERO) {
                    return Err(conflict(
                        key,
                        Some(v),
                        "nonzero morph frame would change with the base frame",
                    ));
                }
            }
        }
    }
    if eligible == 0 {
        return Err(conflict(
            key,
            None,
            "no editable normal slots in the active selection",
        ));
    }
    let mut report = if edits.is_empty() {
        json!({"key":key,"changed_rows":0})
    } else {
        asset::Op::AssetEdit {
            key,
            edits,
            strict: true,
        }
        .run(session)?
    };
    report["normal_mode"] = json!(mode);
    report["locked_vertices"] = json!(locked);
    report["eligible_vertices"] = json!(eligible);
    report["tangent_available"] = json!(tangent);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::{Encoding, FIXED};

    const KEY: Key = Key {
        node: 0,
        primitive: 0,
    };

    fn band(ids: Vec<usize>, faces: BTreeSet<usize>) -> Band {
        Band {
            sections: vec![Section {
                ids,
                center: V3::ZERO,
                axis: V3::Z,
                radius: ONE,
                normals: [V3::X, V3::Y],
            }],
            faces,
            supports: Default::default(),
            kind: "plane_plane".into(),
            confidence: ONE,
            ambiguity: Vec::new(),
        }
    }

    #[test]
    fn fillet_smoothing_respects_split_indices_and_corner_angles() {
        // Independent slots at the origin; the first has unequal-area right-angle
        // faces, the second is on a hard split facing the opposite direction.
        let g = Geometry {
            removed: BTreeSet::new(),
            indexed: true,
            points: vec![V3::ZERO, V3::X, V3::Y, V3::Z * TWO, V3::ZERO],
            faces: vec![[0, 1, 2], [0, 2, 3], [4, 2, 1]],
        };
        let b = band(vec![0], BTreeSet::from([0, 1, 2]));
        for (mode, x) in [("area", TWO), ("angle", ONE)] {
            let out = targets(&g, KEY, Affine::IDENTITY, &b, mode).unwrap();
            assert_eq!(out[&4], -V3::Z);
            assert!((out[&0].x - out[&0].z * x).abs() < ONE / num(1_000_000));
            assert!(out[&0].z > ZERO);
        }
    }

    #[test]
    fn fillet_sphere_and_variable_radius_normals_keep_axial_component() {
        let center = V3::new(num(25), num(-30), num(52));
        let g = Geometry {
            removed: BTreeSet::new(),
            indexed: true,
            points: [V3::X, -V3::X, V3::Y, -V3::Y, V3::Z, -V3::Z]
                .map(|v| center + v * num(7))
                .to_vec(),
            // Antipodal reflection reverses the triangle winding.
            faces: vec![[0, 2, 4], [1, 5, 3]],
        };
        let mut b = band((0..6).collect(), BTreeSet::from([0, 1]));
        let out = targets(&g, KEY, Affine::IDENTITY, &b, "sphere").unwrap();
        assert_eq!(out[&4], V3::Z);
        assert_eq!(out[&1], -V3::X);
        b.sections[0].center = center;
        let n = profile_normal(
            &b.sections[0],
            center + V3::new(num(3), ZERO, num(4)),
            "variable_fillet",
        );
        assert_eq!(n.z, num(4) / num(5));
    }

    // One reflected, nonuniformly scaled instance and an untouched sibling.
    fn frame_session(handedness: Q) -> Session {
        let mut data = Vec::new();
        for p in [V3::X, V3::Y, V3::X + V3::Z] {
            for x in p
                .to_array()
                .into_iter()
                .chain((-V3::X).to_array())
                .chain([ONE, ZERO, ONE, handedness])
            {
                Encoding::Mgb.store(&mut data, x);
            }
        }
        let mut h = Encoding::Mgb
            .header(json!({
                "asset":{"version":"2.0"},
                "nodes":[{"mesh":0,"scale":[-2,1,1]},{"mesh":0}],
                "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1,"TANGENT":2}}]}],
                "buffers":[{"byteLength":data.len()}],
                "bufferViews":[{"buffer":0,"byteLength":data.len(),"byteStride":320}],
                "accessors":[
                    {"bufferView":0,"componentType":FIXED,"count":3,"type":"VEC3"},
                    {"bufferView":0,"componentType":FIXED,"count":3,"type":"VEC3","byteOffset":96},
                    {"bufferView":0,"componentType":FIXED,"count":3,"type":"VEC4","byteOffset":192}
                ]
            }))
            .unwrap();
        h.resize(h.len().next_multiple_of(4), b' ');
        let mut bytes = b"MGB\0".to_vec();
        for x in [
            1,
            (28 + h.len() + data.len()) as u32,
            h.len() as u32,
            0x4e4f534a,
        ] {
            bytes.extend(x.to_le_bytes());
        }
        bytes.extend(h);
        bytes.extend((data.len() as u32).to_le_bytes());
        bytes.extend(b"BIN\0");
        bytes.extend(data);
        let mut session = Session::default();
        let rev = Arc::make_mut(&mut session.current);
        rev.source = Some(Arc::new(glb::Source::decode(bytes).unwrap()));
        rev.region = Some(Region {
            selected: BTreeSet::from([0, 1]),
            key: KEY,
            free: BTreeSet::from([0]),
            thickness: vec![],
        });
        session
    }

    #[test]
    fn fillet_normal_repair_is_instance_local_and_preserves_handedness() {
        let mut session = frame_session(-ONE);
        let b = band(vec![0, 1, 2], BTreeSet::from([0]));
        let before = inspect(&session.current, KEY, &b).unwrap();
        let error: Q = serde_json::from_value(before["max_normal_error_deg"].clone()).unwrap();
        assert!(error > num(179));
        fix(&mut session, KEY, &b, "analytic").unwrap();
        let rev = &session.current;
        let normals = world_normals(rev, KEY).unwrap().unwrap();
        assert_eq!(normals, [-V3::X, V3::X, V3::X]);
        let other = Key { node: 1, ..KEY };
        assert_eq!(world_normals(rev, other).unwrap().unwrap(), [-V3::X; 3]);
        let rows = Streams::read(rev, KEY).unwrap();
        assert_eq!(rows.values(TANGENT, 0).unwrap(), [ZERO, ZERO, ONE, -ONE]);
        assert_eq!(rows.values(TANGENT, 1).unwrap(), [ONE, ZERO, ONE, -ONE]);
        assert!(rev.changes[&KEY].positions.is_empty());
    }

    #[test]
    fn fillet_invalid_handedness_cannot_leave_partial_normal_edits() {
        let mut session = frame_session(ZERO);
        let b = band(vec![0, 1, 2], BTreeSet::from([0]));
        let err = fix(&mut session, KEY, &b, "analytic").unwrap_err();
        assert_eq!(err.code, "fillet_attribute_conflict");
        assert!(session.current.changes.is_empty());
    }
}
