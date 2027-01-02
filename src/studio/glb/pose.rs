//! Evaluate glTF channels in seconds, morph in local space, then skin in world mm.
use super::*;
use crate::contact::Solid;

#[cfg(all(test, feature = "hardware-tests"))]
#[path = "../../../acceptance/meridian_pbr.rs"]
mod meridian_pbr;

fn skin_palette(src: &Source, nodes: &[Value], id: &Value) -> Result<Vec<Affine>> {
    let skin = &src.doc["skins"][number(id, "skin")?];
    let joints = array(&skin["joints"])?;
    let matrices = skin
        .get("inverseBindMatrices")
        .map(|v| src.stream(number(v, "inverseBindMatrices")?))
        .transpose()?;
    if let Some(s) = &matrices {
        s.continuous(16)?;
        if s.count < joints.len() {
            return Err(bad("missing inverse bind matrix"));
        }
    }
    let mut palette = Vec::with_capacity(joints.len());
    for (k, j) in joints.iter().enumerate() {
        let mut inverse = if let Some(s) = &matrices {
            Affine::from_columns(
                s.values(s.row(k))?
                    .try_into()
                    .map_err(|_| bad("expected MAT4"))?,
            )?
        } else {
            Affine::IDENTITY
        };
        inverse.origin *= num(1000);
        palette.push(Source::world_in(nodes, number(j, "joint")?)? * inverse);
    }
    Ok(palette)
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pose {
    animation: Option<usize>,
    time_s: Q,
}
impl Pose {
    pub(in crate::studio) fn samples(src: &Source) -> Result<Vec<Self>> {
        let mut poses = vec![Self {
            animation: None,
            time_s: ZERO,
        }];
        if let Some(clips) = src.doc.get("animations") {
            for (index, clip) in array(clips)?.iter().enumerate() {
                let mut duration = ZERO;
                let channels = array(&clip["channels"])?;
                if channels.is_empty() {
                    return Err(bad("animation has no channels"));
                }
                for ch in channels {
                    let sampler = &clip["samplers"][number(&ch["sampler"], "sampler")?];
                    let input = src.stream(number(&sampler["input"], "animation input")?)?;
                    input.continuous(1)?;
                    duration = duration.max(input.values(input.row(input.count - 1))?[0]);
                }
                for time_s in BTreeSet::from([ZERO, duration * MID, duration]) {
                    poses.push(Self {
                        animation: Some(index),
                        time_s,
                    });
                }
            }
        }
        Ok(poses)
    }
    pub(super) fn nodes(&self, src: &Source) -> Result<Vec<Value>> {
        let mut nodes = array(&src.doc["nodes"])?.clone();
        let Some(index) = self.animation else {
            if self.time_s != ZERO {
                return Err(bad("nonzero time_s needs animation index"));
            }
            return Ok(nodes);
        };
        let animation = src.doc["animations"]
            .get(index)
            .ok_or_else(|| bad(format!("unknown animation {index}")))?;
        let mut seen = BTreeSet::new();
        let mut duration = num(0);
        for ch in array(&animation["channels"])? {
            let target = &ch["target"];
            let id = number(&target["node"], "target.node")?;
            let node = nodes
                .get_mut(id)
                .ok_or_else(|| bad("animation node out of bounds"))?;
            let path = target["path"]
                .as_str()
                .ok_or_else(|| bad("animation target.path missing"))?;
            if !seen.insert((id, path)) || path != "weights" && node.get("matrix").is_some() {
                return Err(bad("duplicate animation channel or animated matrix node"));
            }
            let sampler = &animation["samplers"][number(&ch["sampler"], "sampler")?];
            let input = src.stream(number(&sampler["input"], "animation input")?)?;
            input.continuous(1)?;
            let times = (0..input.count)
                .map(|i| Ok(input.values(input.row(i))?[0]))
                .collect::<Result<Vec<_>>>()?;
            if times[0] < ZERO || times.windows(2).any(|t| t[0] >= t[1]) {
                return Err(bad(
                    "animation times must be strictly increasing and nonnegative",
                ));
            }
            duration = duration.max(times[times.len() - 1]);
            let output = src.stream(number(&sampler["output"], "animation output")?)?;
            let width =
                match path {
                    "translation" | "scale" => 3,
                    "rotation" => 4,
                    "weights" => array(
                        &src.doc["meshes"][number(&node["mesh"], "animated mesh")?]["primitives"]
                            [0]["targets"],
                    )?
                    .len(),
                    _ => return Err(bad(format!("unsupported animation channel {path}"))),
                };
            let rows = if path == "weights" { width } else { 1 };
            output.continuous(if path == "weights" { 1 } else { width })?;
            let mode = sampler
                .get("interpolation")
                .map_or(Some("LINEAR"), Value::as_str);
            let cubic = match mode {
                Some("CUBICSPLINE") => true,
                Some("STEP" | "LINEAR") => false,
                _ => return Err(bad("unsupported animation interpolation")),
            };
            let block = if cubic { 3 } else { 1 };
            if width == 0 || output.count != times.len() * block * rows {
                return Err(bad(format!("invalid {path} output count")));
            }
            let read = |i: usize, part: usize| -> Result<Vec<Q>> {
                let mut out = vec![];
                for j in 0..rows {
                    out.extend(output.values(output.row((i * block + part) * rows + j))?)
                }
                Ok(out)
            };
            // glTF holds the first and last value outside each individual sampler.
            let upper = times.partition_point(|&t| t <= self.time_s);
            let lo = upper.saturating_sub(1);
            let hi = upper.min(times.len() - 1);
            let mut a = read(lo, usize::from(cubic))?;
            let quat = |v: &[Q]| -> Result<V4> {
                let q = V4::from_slice(v);
                if !q.is_finite() || q.length_squared() < (num(1) / num(10000000000000000u128)) {
                    return Err(bad("invalid animation quaternion"));
                }
                Ok(q.normalize())
            };
            if lo != hi && mode != Some("STEP") {
                let dt = times[hi] - times[lo];
                let t = (self.time_s - times[lo]) / dt;
                let b = read(hi, usize::from(cubic))?;
                if cubic {
                    let u = read(lo, 2)?;
                    let v = read(hi, 0)?;
                    for k in 0..width {
                        a[k] = (ONE + t * t * (TWO * t - num(3))) * a[k]
                            + t * t * (num(3) - TWO * t) * b[k]
                            + dt * t * (ONE - t) * ((ONE - t) * u[k] - t * v[k]);
                    }
                } else if path == "rotation" {
                    a = quat(&a)?.slerp(quat(&b)?, t).to_array().to_vec()
                } else {
                    for k in 0..width {
                        a[k] = a[k].lerp(b[k], t)
                    }
                }
            }
            node[path] = if path == "rotation" {
                json!(quat(&a)?)
            } else {
                json!(a)
            };
        }
        if !(ZERO..=duration).contains(&self.time_s) {
            return Err(bad(format!(
                "animation {index}: time_s must lie in [0,{duration}]"
            )));
        }
        Ok(nodes)
    }
    pub(crate) fn evaluate(&self, src: &Source, changes: &Changes, key: Key) -> Result<Geometry> {
        self.evaluate_in(src, changes, key, &self.nodes(src)?)
    }
    pub(super) fn evaluate_in(
        &self,
        src: &Source,
        changes: &Changes,
        key: Key,
        nodes: &[Value],
    ) -> Result<Geometry> {
        let (mesh, p) = src.binding(key)?;
        let node = &nodes[key.node];
        let mut g = src.geometry(key, changes)?;
        let added = changes
            .get(&key)
            .map_or(&[][..], |p| p.topology.added.as_slice());
        let attrs = src.attributes(key, g.points.len() - added.len())?;
        let count = p.get("targets").map_or(Ok(0), |v| array(v).map(Vec::len))?;
        let weights: Vec<Q> = match node
            .get("weights")
            .or_else(|| src.doc["meshes"][mesh].get("weights"))
        {
            Some(w) => serde_json::from_value(w.clone()).map_err(bad)?,
            None => vec![ZERO; count],
        };
        if weights.len() != count {
            return Err(bad("morph weight count differs from targets"));
        }
        for (k, w) in weights.into_iter().enumerate() {
            let path = format!("/targets/{k}/POSITION");
            if let Some(s) = attrs.get(&path) {
                s.continuous(3)?;
                for (i, p) in g.points.iter_mut().enumerate() {
                    let delta =
                        V3::from_slice(&s.values(s.edited(i, &path, added, changes.get(&key)))?);
                    *p += delta * (w * num(1000));
                }
            }
        }
        if let Some(id) = node.get("skin") {
            let palette = skin_palette(src, nodes, id)?;
            let sets = stream::skin_sets(&attrs)?;
            let mut influences = vec![];
            for (i, p) in g.points.iter_mut().enumerate() {
                if g.removed.contains(&i) {
                    continue;
                }
                let mut v = V3::ZERO;
                stream::influences(&sets, added, changes.get(&key), i, &mut influences)?;
                for &(j, w) in &influences {
                    v += palette
                        .get(j)
                        .ok_or_else(|| bad(format!("joint {j} outside skin at vertex {i}")))?
                        .transform_point3(*p)
                        * w;
                }
                *p = v;
            }
        } else {
            let world = Source::world_in(nodes, key.node)?;
            for p in &mut g.points {
                *p = world.transform_point3(*p)
            }
        }
        for (id, &f) in g.faces.iter().enumerate() {
            let n = normal(&g.points, f);
            if !n.is_finite() || n.length_squared() == ZERO {
                return Err(bad(format!(
                    "posed {key:?} triangle {id} is invalid at {} s",
                    self.time_s
                )));
            }
        }
        Ok(g)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Collision {
    keys: Vec<Key>,
    poses: Vec<Pose>,
    clearance_mm: Q,
    #[serde(default)]
    enforce: bool,
    #[serde(default)]
    self_check: bool,
}
impl Collision {
    pub(crate) fn run(self, src: &Source, changes: &Changes) -> Result<Value> {
        if self.poses.is_empty()
            || self.keys.len() < if self.self_check { 1 } else { 2 }
            || self.keys.iter().collect::<BTreeSet<_>>().len() != self.keys.len()
            || self.clearance_mm < ZERO
        {
            return Err(bad(
                "collision requires poses, distinct keys and nonnegative clearance_mm; single key needs self_check",
            ));
        }
        let mut frames = vec![];
        let mut clear = true;
        for pose in self.poses {
            let mut solids = vec![];
            let mut pairs = vec![];
            let mut self_hits = vec![];
            for &key in &self.keys {
                let g = pose.evaluate(src, changes, key)?;
                let mut directed = BTreeSet::new();
                let mut closed = true;
                for &f in &g.faces {
                    for edge in edges(f) {
                        closed &= directed.insert(edge)
                    }
                }
                closed &= directed.iter().all(|&(a, b)| directed.contains(&(b, a)));
                let solid = Solid::indexed(&g.points, g.faces.iter().copied().enumerate(), ONE);
                if self.self_check
                    && let Some(faces) = solid.self_hit_indexed(|i| g.faces[i])
                {
                    clear = false;
                    self_hits.push(json!({"key":key,"faces":faces}));
                }
                for (other, b, other_closed) in &solids {
                    let (distance, witness, penetration) =
                        solid.posed_contact(b, closed, *other_closed);
                    let failed = penetration
                        || distance <= crate::fixed::ONE / crate::fixed::q(100000000)
                        || distance < self.clearance_mm;
                    clear &= !failed;
                    pairs.push(json!({"keys":[key,other],"distance_mm":distance,"closest_mm":witness,"penetration":penetration,"closed":[closed,other_closed],"violation":failed}))
                }
                solids.push((key, solid, closed));
            }
            frames.push(json!({"pose":pose,"pairs":pairs,"self_hits":self_hits}))
        }
        let report = json!({"clear":clear,"frames":frames,"clearance_mm":self.clearance_mm});
        if !clear && self.enforce {
            return Err(Error::new(
                "pose_collision",
                "posed geometry violates collision constraints",
            )
            .details(report));
        }
        Ok(report)
    }
}
