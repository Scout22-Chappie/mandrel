use crate::fixed::{q as num, *};
use crate::{
    error::{Error, Result},
    scene::{Bounds, Part, Scene, check_id},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub id: String,
    parent: Option<String>,
    pub(crate) position: V3,
    pub rotation: V3,
    radius: Q,
}
impl Joint {
    pub fn new(id: String, parent: Option<String>, position: V3, rotation: V3, radius: Q) -> Self {
        Self {
            id,
            parent,
            position,
            rotation,
            radius,
        }
    }
    fn rotation(&self) -> Rotation {
        let [x, y, z] = self.rotation.to_array().map(Q::to_radians);
        Rotation::xyz(x, y, z)
    }
}
pub struct Weights {
    pub joints: [u16; 4],
    pub weights: [Q; 4],
}
impl Weights {
    pub fn packed(&self) -> [u16; 4] {
        // Round the three smaller weights. Assign the exact integer residual to the dominant one.
        let mut q = self.weights.map(|w| (w * num(65535)).round().int() as u16);
        let (i, _) = self
            .weights
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.cmp(b.1))
            .unwrap();
        q[i] = 0;
        q[i] = 65535 - q.iter().sum::<u16>();
        q
    }
    pub fn matrix(&self, t: &[Affine]) -> Affine {
        let mut m = Affine {
            basis: Matrix3([V3::ZERO; 3]),
            origin: V3::ZERO,
        };
        for (j, w) in self.joints.into_iter().zip(self.weights) {
            if w == ZERO {
                continue;
            }
            let x = t[j as usize];
            for (dst, col) in m.basis.0.iter_mut().zip(x.basis.0) {
                *dst += col * w;
            }
            m.origin += x.origin * w;
        }
        m
    }
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rigging {
    #[serde(default)]
    pub domains: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub bindings: BTreeMap<String, Binding>,
    pub cycle: Option<Cycle>,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Binding {
    Mount(String),
    Domain(String),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cycle {
    pub seconds: crate::fixed::Q,
    pub frames: usize,
    pub tracks: BTreeMap<String, Track>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    pub phase_offset: Q,
    pub frequency: u32,
    #[serde(default)]
    translation: V3,
    #[serde(default)]
    pub(crate) scale_delta: V3,
}
impl Track {
    fn phase(&self, t: Q) -> Q {
        let x = ((t - t.floor()) * num(self.frequency) - self.phase_offset) * TAU;
        MID - MID * x.cos()
    }
}
pub struct Rig {
    pub cycle: Option<Cycle>,
    pub mounts: Vec<Option<usize>>,
    pub scope: Vec<Option<String>>,
    pub joints: Vec<Joint>,
    human: bool,
    dressed: bool,
    pub origin_z: Q,
    parents: Vec<Option<usize>>,
    pub weights: Vec<Vec<Weights>>,
}
impl Rig {
    pub fn bind(
        joints: Vec<Joint>,
        parts: &[Part],
        human: Option<&crate::human::Landmarks>,
        procedural: bool,
        plan: Rigging,
    ) -> Result<Self> {
        let scale = human.map(|l| l.scale);
        if !(5..=512).contains(&joints.len()) {
            return Err(Error::new("invalid_rig", "expected 5..512 bones"));
        }
        if let Some(p) = parts
            .iter()
            .find(|p| p.world != crate::fixed::Affine::IDENTITY || p.parent.is_some())
        {
            return Err(Error::new(
                "invalid_rig",
                "skinned parts require model-space vertices and no rigid parent",
            )
            .part(&p.id));
        }
        let mut names = BTreeMap::new();
        let mut parents = vec![];
        let mut bones = vec![];
        for (i, j) in joints.iter().enumerate() {
            check_id(&j.id)?;
            let invalid = || {
                Error::new(
                    "invalid_rig",
                    format!(
                        "{}: require unique name, finite data, positive radius and preceding noncoincident parent",
                        j.id
                    ),
                )
            };
            if !j.position.is_finite()
                || !j.rotation.is_finite()
                || !j.radius.is_finite()
                || j.radius <= ZERO
            {
                return Err(invalid());
            }
            let parent = if let Some(name) = &j.parent {
                let &p: &usize = names.get(name).ok_or_else(invalid)?;
                let d = j.position - joints[p].position;
                if d.length_squared() < (num(1) / num(10000000000u128)) {
                    return Err(invalid());
                }
                bones.push((p, d, d.length_squared().recip()));
                Some(p)
            } else if i == 0 {
                None
            } else {
                return Err(invalid());
            };
            if names.insert(j.id.clone(), i).is_some() {
                return Err(invalid());
            }
            parents.push(parent);
        }

        let invalid = |msg: String| Error::new("invalid_rig", msg);
        for id in plan.bindings.keys() {
            if !parts.iter().any(|p| p.id == *id) {
                return Err(invalid(format!("unknown binding part {id}")));
            }
        }
        let joint = |id: &str| {
            names
                .get(id)
                .copied()
                .ok_or_else(|| invalid(format!("unknown joint {id}")))
        };
        let mut domains = BTreeMap::new();
        for (id, list) in &plan.domains {
            check_id(id)?;
            let mut allowed = vec![false; joints.len()];
            for key in list {
                let k = joint(key)?;
                if allowed[k] {
                    return Err(invalid(format!("{id}: duplicate {key}")));
                }
                allowed[k] = true;
            }
            if list.is_empty() {
                return Err(invalid(format!("{id}: empty domain")));
            }
            domains.insert(id, allowed);
        }
        if let Some(c) = &plan.cycle {
            if !c.seconds.is_finite()
                || c.seconds <= crate::fixed::ZERO
                || !(2..=480).contains(&c.frames)
                || c.tracks.is_empty()
            {
                return Err(invalid(
                    "cycle needs finite duration, 2..480 intervals and tracks".into(),
                ));
            }
            for (key, track) in &c.tracks {
                let i = joint(key)?;
                if !(ZERO..ONE).contains(&track.phase_offset)
                    || track.frequency == 0
                    || track.frequency as usize * 4 > c.frames
                    || !track.translation.is_finite()
                    || !track.scale_delta.is_finite()
                    || track.scale_delta.min_element() <= -ONE
                    || (joints[i].rotation == V3::ZERO
                        && track.translation == V3::ZERO
                        && track.scale_delta == V3::ZERO)
                {
                    return Err(invalid(format!("invalid cyclic track {key}")));
                }
            }
            for j in &joints {
                if j.rotation != V3::ZERO && !c.tracks.contains_key(&j.id) {
                    return Err(invalid(format!("missing track for {}", j.id)));
                }
            }
        }
        let rigid = |i: usize| Weights {
            joints: [i as u16, 0, 0, 0],
            weights: [ONE, ZERO, ZERO, ZERO],
        };
        let solve = |v: V3, mount: Option<usize>, domain: Option<&[bool]>, scores: &mut [Q]| {
            if let Some(j) = mount {
                return rigid(j);
            }
            if procedural && domain.is_none() {
                return Weights {
                    joints: [0; 4],
                    weights: [ONE, ZERO, ZERO, ZERO],
                };
            }
            if let Some(scale) = scale.filter(|_| domain.is_none()) {
                // No neighbouring finger can borrow the tip of another. Resolve
                // the closest phalanx then blend only across its own knuckle.
                let neck = (v.y / scale - (num(1458) / num(1000))) / (num(58) / num(1000));
                if neck >= ONE {
                    return rigid(names["head"]);
                }
                if neck > ZERO {
                    let w = neck * neck * (num(3) - TWO * neck);
                    if w == ONE {
                        return rigid(names["head"]);
                    }
                    return Weights {
                        joints: [names["neck"] as u16, names["head"] as u16, 0, 0],
                        weights: [ONE - w, w, ZERO, ZERO],
                    };
                }
                if v.x.abs() > (num(40) / num(100)) * scale {
                    let wrist = names[if v.x > ZERO { "wrist_L" } else { "wrist_R" }];
                    let palm = joints[wrist].position;
                    let forward = (palm - joints[parents[wrist].unwrap()].position).normalize();
                    if (v - palm).dot(forward) > -(num(8) / num(1000)) * scale {
                        let mut best = (Q::MAX, wrist, ZERO, ZERO);
                        for &(i, d, inv) in &bones {
                            if i <= wrist + 4 || i > wrist + 24 {
                                continue;
                            }
                            let q = v - joints[i].position;
                            let t = q.dot(d) * inv;
                            let error = (q - d * t.clamp(ZERO, ONE)).length_squared();
                            if error < best.0 {
                                best = (error, i, t, d.length());
                            }
                        }
                        let (error, i, t, l) = best;
                        if error.sqrt() > (num(23) / num(1000)) * scale
                            || (t < ZERO && parents[i] == Some(wrist))
                        {
                            return rigid(wrist);
                        }
                        let (a, b, x) = if t > MID && joints[i + 1].rotation != V3::ZERO {
                            (i, i + 1, t - ONE)
                        } else {
                            (parents[i].unwrap(), i, t)
                        };
                        let u = (MID + x * l / ((num(18) / num(1000)) * scale)).clamp(ZERO, ONE);
                        let w = u * u * (num(3) - TWO * u);
                        if w == ZERO {
                            return rigid(a);
                        }
                        if w == ONE {
                            return rigid(b);
                        }
                        return Weights {
                            joints: [a as u16, b as u16, 0, 0],
                            weights: [ONE - w, w, ZERO, ZERO],
                        };
                    }
                }
            }
            scores.fill(Q::MAX);
            if let Some(mask) = domain {
                for (k, j) in joints.iter().enumerate().filter(|(k, _)| mask[*k]) {
                    let distance = v.distance(j.position);
                    scores[k] = (distance / j.radius).powi(2) + num(12) * distance;
                }
            }
            for &(i, d, inv) in &bones {
                if domain.is_some_and(|mask| !mask[i]) {
                    continue;
                }
                let q = v - joints[i].position;
                let t = (q.dot(d) * inv).clamp(ZERO, ONE);
                let dist = (q - d * t).length();
                // Radius-aware distance to the capsule axis, with a small
                // absolute-distance penalty so thin fingers own their tips.
                let r = joints[i].radius;
                scores[i] = scores[i].min((dist / r).powi(2) + dist * num(12));
            }
            if let Some(scale) = scale.filter(|_| domain.is_none()) {
                let u = ((v.y / scale - (num(139) / num(100))) / (num(68) / num(1000)))
                    .clamp(ZERO, ONE);
                if u > ZERO {
                    for (i, score) in scores.iter_mut().enumerate() {
                        if i != names["neck"] && *score != Q::MAX {
                            *score += u * u * num(14);
                        }
                    }
                }
            }
            let mut top = [(Q::MAX, 0u16); 4];
            for (i, &score) in scores.iter().enumerate() {
                if score < top[3].0 {
                    top[3] = (score, i as u16);
                    for k in (1..4).rev() {
                        if top[k].0 < top[k - 1].0 {
                            top.swap(k, k - 1);
                        }
                    }
                }
            }
            let raw = top.map(|(d, _)| {
                if d == Q::MAX {
                    ZERO
                } else {
                    ((top[0].0 - d) * (num(175) / num(100))).exp()
                }
            });
            let sum = raw.iter().copied().sum::<Q>();
            let weights = raw.map(|x| x / sum);
            Weights {
                joints: std::array::from_fn(|k| if weights[k] == ZERO { 0 } else { top[k].1 }),
                weights,
            }
        };
        let mut weights = vec![];
        let mut mounts = vec![];
        let mut scope = vec![];
        for p in parts {
            let (mount, domain) = match plan.bindings.get(&p.id) {
                Some(Binding::Mount(id)) => (Some(joint(id).map_err(|e| e.part(&p.id))?), None),
                Some(Binding::Domain(id)) => (None, Some(id)),
                None => (
                    human
                        .and_then(|l| l.mounts.get(&p.id))
                        .map(|id| joint(id))
                        .transpose()?,
                    None,
                ),
            };
            let mask = domain
                .map(|id| {
                    domains
                        .get(id)
                        .map(Vec::as_slice)
                        .ok_or_else(|| invalid(format!("missing skin domain {id}")).part(&p.id))
                })
                .transpose()?;
            // Solve independent vertex ranges in model order. Scratch scores
            // belong to the worker and never cross a range boundary.
            let bind = |first: usize, points: &[V3]| -> Result<Vec<Weights>> {
                let mut scores = vec![ZERO; joints.len()];
                let mut skin = Vec::with_capacity(points.len());
                for (k, &v) in points.iter().enumerate() {
                    let w = solve(p.world.transform_point3(v), mount, mask, &mut scores);
                    if !w.weights.iter().all(|q| (ZERO..=ONE).contains(q))
                        || (w.weights.iter().copied().sum::<Q>() - ONE).abs()
                            > num(1) / num(100000u128)
                    {
                        return Err(
                            invalid(format!("unweighted or invalid vertex {}", first + k))
                                .part(&p.id),
                        );
                    }
                    skin.push(w);
                }
                Ok(skin)
            };
            let points = &p.mesh.positions;
            let skin = if points.len() < 1024 || mount.is_some() {
                bind(0, points)?
            } else {
                let size = points.len().div_ceil(
                    std::thread::available_parallelism()
                        .expect("CPU count")
                        .get()
                        .min(8),
                );
                std::thread::scope(|scope| -> Result<Vec<Weights>> {
                    let handles: Vec<_> = points
                        .chunks(size)
                        .enumerate()
                        .map(|(k, chunk)| scope.spawn(move || bind(k * size, chunk)))
                        .collect();
                    let mut skin = Vec::with_capacity(points.len());
                    for h in handles {
                        skin.extend(h.join().expect("skin weights")?);
                    }
                    Ok(skin)
                })?
            };
            weights.push(skin);
            mounts.push(mount);
            scope.push(domain.cloned());
        }
        Ok(Self {
            cycle: plan.cycle,
            mounts,
            scope,
            joints,
            human: scale.is_some(),
            origin_z: ZERO,
            dressed: procedural && names.contains_key("pelvis"),
            parents,
            weights,
        })
    }
    fn sample(&self, i: usize, t: Q) -> (V3, Rotation, V3) {
        let j = &self.joints[i];
        if let Some(c) = &self.cycle {
            return match c.tracks.get(&j.id) {
                Some(track) => {
                    let w = track.phase(t);
                    (
                        track.translation * w,
                        Rotation(V3::AXES).slerp(j.rotation(), w),
                        V3::splat(ONE) + track.scale_delta * w,
                    )
                }
                None => (V3::ZERO, Rotation(V3::AXES), V3::splat(ONE)),
            };
        }
        let breath = MID - MID * (TAU * t).cos();
        let phase = if (self.human || self.dressed)
            && ["index", "middle", "ring", "little", "thumb"]
                .iter()
                .any(|&id| j.id.starts_with(id))
        {
            (num(72) / num(100)) + (num(28) / num(100)) * breath
        } else {
            breath
        };
        let shift = if self.dressed && i == 0 {
            V3::Z * self.origin_z
        } else if self.human && i == 0 {
            V3::new(
                num(4) / num(1000),
                -(num(1) / num(1000)),
                -(num(2) / num(1000)),
            ) * breath
        } else {
            V3::ZERO
        };
        let scale = if self.dressed && j.id == "chest" {
            V3::splat(ONE)
                + V3::new(num(3) / num(1000), num(2) / num(1000), num(8) / num(1000)) * breath
        } else if self.human && j.id == "chest" {
            V3::splat(ONE)
                + V3::new(num(6) / num(1000), num(2) / num(1000), num(14) / num(1000)) * breath
        } else {
            V3::splat(ONE)
        };
        (shift, Rotation(V3::AXES).slerp(j.rotation(), phase), scale)
    }
    pub fn transforms(&self, t: Q) -> Vec<Affine> {
        let mut transforms = Vec::with_capacity(self.joints.len());
        for (i, j) in self.joints.iter().enumerate() {
            let parent = self.parents[i].map_or(Affine::IDENTITY, |p| transforms[p]);
            let (shift, q, scale) = self.sample(i, t);
            transforms.push(
                parent
                    * Affine {
                        basis: Matrix3(std::array::from_fn(|i| q.0[i] * scale[i])),
                        origin: j.position + shift,
                    }
                    * Affine::from_translation(-j.position),
            );
        }
        transforms
    }
    pub fn export(
        &self,
        doc: &mut Value,
        bin: &mut Vec<u8>,
        animate: bool,
        encoding: crate::storage::Encoding,
    ) {
        let root = doc["nodes"].as_array().unwrap().len();
        doc["scenes"][0]["nodes"]
            .as_array_mut()
            .unwrap()
            .push(json!(root));
        let mut push = |values: Vec<Q>, components: usize, kind: &str| {
            let start = bin.len();
            for v in &values {
                encoding.store(bin, *v);
            }
            let views = doc["bufferViews"].as_array_mut().unwrap();
            let view = views.len();
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":bin.len()-start}));
            let a = doc["accessors"].as_array_mut().unwrap();
            a.push(json!({"bufferView":view,"componentType":encoding.kind(),"count":values.len()/components,"type":kind}));
            a.len() - 1
        };
        let inverse = push(
            self.joints
                .iter()
                .flat_map(|j| Affine::from_translation(-j.position).columns())
                .collect(),
            16,
            "MAT4",
        );
        let frames = if let Some(c) = &self.cycle {
            c.frames
        } else if self.human || self.joints.iter().any(|j| j.id == "cranium") {
            48
        } else {
            2
        };
        let seconds = if let Some(c) = &self.cycle {
            c.seconds
        } else if self.human {
            num(4)
        } else {
            num(2)
        };
        let times = animate.then(|| {
            push(
                (0..=frames)
                    .map(|k| seconds * num(k) / num(frames))
                    .collect(),
                1,
                "SCALAR",
            )
        });
        let mut channels = vec![];
        let mut samplers = vec![];
        let mut nodes = vec![];
        for (i, j) in self.joints.iter().enumerate() {
            let local = j.position - self.parents[i].map_or(V3::ZERO, |k| self.joints[k].position);
            let mut node = json!({"name":j.id,"translation":local});
            let children: Vec<_> = self
                .parents
                .iter()
                .enumerate()
                .filter(|(_, p)| **p == Some(i))
                .map(|(k, _)| root + k)
                .collect();
            if !children.is_empty() {
                node["children"] = json!(children);
            }
            nodes.push(node);
            let Some(times) = times else { continue };
            let samples = (0..=frames).map(|k| self.sample(i, num(k) / num(frames)));
            let mut track = |path: &str, output: usize| {
                channels
                    .push(json!({"sampler":samplers.len(),"target":{"node":root+i,"path":path}}));
                samplers.push(json!({"input":times,"output":output,"interpolation":"LINEAR"}));
            };
            if j.rotation != V3::ZERO {
                track(
                    "rotation",
                    push(
                        samples
                            .clone()
                            .flat_map(|(_, r, _)| r.quaternion().to_array())
                            .collect(),
                        4,
                        "VEC4",
                    ),
                );
            }
            let tr = self.cycle.as_ref().and_then(|c| c.tracks.get(&j.id));
            if tr.is_some_and(|x| x.translation != V3::ZERO)
                || (self.cycle.is_none() && (self.human || self.dressed) && i == 0)
            {
                track(
                    "translation",
                    push(
                        samples
                            .clone()
                            .flat_map(|(d, _, _)| (local + d).to_array())
                            .collect(),
                        3,
                        "VEC3",
                    ),
                );
            }
            if tr.is_some_and(|x| x.scale_delta != V3::ZERO)
                || (self.cycle.is_none() && (self.human || self.dressed) && j.id == "chest")
            {
                track(
                    "scale",
                    push(
                        samples.flat_map(|(_, _, s)| s.to_array()).collect(),
                        3,
                        "VEC3",
                    ),
                );
            }
        }
        doc["nodes"].as_array_mut().unwrap().extend(nodes);
        if let Some(times) = times {
            doc["accessors"][times]["min"] = json!([0]);
            doc["accessors"][times]["max"] = json!([seconds]);
        }
        doc["skins"] = json!([{"name":if self.cycle.is_some(){"Armature"}else{"Humanoid"},"skeleton":root,"inverseBindMatrices":inverse,"joints":(root..root+self.joints.len()).collect::<Vec<_>>()}]);
        if !channels.is_empty() {
            doc["animations"] = json!([{"name":"Idle","samplers":samplers,"channels":channels}]);
        }
        doc["buffers"][0]["byteLength"] = json!(bin.len());
    }
}
pub fn apply(scene: &mut Scene, idle: bool) -> Result<Value> {
    apply_at(scene, idle.then_some(MID))
}
pub fn apply_at(scene: &mut Scene, time: Option<Q>) -> Result<Value> {
    let _perf = crate::perf::span("skin_ns");
    if let Some(t) = time
        && let Some(c) = scene.rig.as_ref().and_then(|r| r.cycle.as_ref())
    {
        let values: std::collections::BTreeMap<_, _> = scene
            .morphs
            .values()
            .flatten()
            .filter(|m| !m.corrective)
            .map(|m| (m.name.clone(), m.value(t * c.seconds)))
            .collect();
        for (name, w) in values {
            crate::morph::apply(scene, &name, w)?;
        }
    }
    let idle = time.is_some();
    let Some(rig) = &scene.rig else {
        if idle {
            return Err(Error::new("invalid_pose", "idle requires a skeleton"));
        }
        return Ok(Value::Null);
    };
    let transforms = rig.transforms(time.unwrap_or(MID));
    let mut min_area = crate::fixed::ONE;
    let mut min_volume = crate::fixed::ONE;
    if idle {
        for ((p, uv), weights) in scene
            .parts
            .iter_mut()
            .zip(&mut scene.uv.parts)
            .zip(&rig.weights)
        {
            let matrices: Vec<_> = weights.iter().map(|w| w.matrix(&transforms)).collect();
            for (t, face) in p.mesh.triangles.iter_mut().zip(uv) {
                let [a, b, c] = t.indices.map(|i| p.mesh.positions[i as usize]);
                let [x, y, z] = t
                    .indices
                    .map(|v| matrices[v as usize].transform_point3(p.mesh.positions[v as usize]));
                let ratio = (y - x).cross(z - x).length() / (b - a).cross(c - a).length();
                min_area = min_area.min(ratio);
                if ratio < crate::fixed::ONE / num(5) {
                    return Err(Error::new(
                        "pose_collapse",
                        format!("area ratio {ratio} at {:?}", t.indices),
                    )
                    .part(&p.id));
                }
                for k in 0..3 {
                    let m = matrices[t.indices[k] as usize];
                    let n = (m.basis.inverse().transpose() * t.normals[k]).normalize();
                    t.normals[k] = n;
                    let v = face.tangent[k];
                    face.tangent[k] = m.transform_vector3(v.truncate()).normalize().extend(v.w);
                }
            }
            for (v, m) in p.mesh.positions.iter_mut().zip(matrices) {
                *v = m.transform_point3(*v);
            }
            if p.mesh.hair.is_some() {
                p.bounds = Bounds::from_points(p.positions());
                continue;
            }
            let (bounds, volume, aspect, worst) = p
                .mesh
                .inspect(p.world, p.normal_matrix)
                .map_err(|e| e.part(&p.id))?;
            let ratio = volume / p.volume;
            if ratio < num(3) / num(4) {
                return Err(
                    Error::new("pose_collapse", format!("volume ratio {ratio}")).part(&p.id)
                );
            }
            min_volume = min_volume.min(ratio);
            p.volume = volume;
            p.bounds = bounds;
            p.aspect = aspect;
            p.worst_face = worst;
        }
        scene.bounds = Bounds::from_points(
            scene
                .parts
                .iter()
                .flat_map(|p| [p.bounds.min, p.bounds.max]),
        );
    }
    Ok(
        json!({"joints":rig.joints.len(),"skeleton":rig.joints,"pose":if idle{"idle"}else{"bind"},"min_triangle_area_ratio":min_area,"min_part_volume_ratio":min_volume}),
    )
}

impl Rig {
    pub fn apply_mounts(&mut self) {
        for (part, j) in self.mounts.iter().enumerate() {
            if let Some(j) = j {
                for w in &mut self.weights[part] {
                    *w = Weights {
                        joints: [*j as u16, 0, 0, 0],
                        weights: [ONE, ZERO, ZERO, ZERO],
                    };
                }
            }
        }
    }
}
// Skinning and exports share an absolute bind frame, even for transformed CNC children.
pub fn model_space(parts: &mut [Part]) -> Result<()> {
    for (i, p) in parts.iter_mut().enumerate() {
        if p.owner != i {
            return Err(Error::new(
                "invalid_instance",
                "shared geometry cannot encode independent skin weights",
            )
            .part(&p.id));
        }
        if p.world == crate::fixed::Affine::IDENTITY && p.parent.is_none() {
            continue;
        }
        if p.parity < crate::fixed::ZERO || p.high.is_some() {
            return Err(
                Error::new("invalid_rig", "use a proper transform and model-space cage")
                    .part(&p.id),
            );
        }
        for x in &mut p.mesh.positions {
            *x = p.world.transform_point3(*x)
        }
        for f in &mut p.mesh.triangles {
            for n in &mut f.normals {
                *n = (p.world.basis.inverse().transpose() * *n).normalize()
            }
        }
        for a in p.anchors.values_mut() {
            *a = a.world(p.world, p.normal_matrix)
        }
        p.world = crate::fixed::Affine::IDENTITY;
        p.local = crate::fixed::Affine::IDENTITY;
        p.normal_matrix = crate::fixed::Matrix3::IDENTITY;
        p.parent = None;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalized_weights_preserve_blended_points_and_integer_sum() {
        let transforms = [
            Affine::from_translation(V3::X * num(37)),
            Affine::from_scale(V3::new(num(3), ONE, TWO)),
            Affine::from_translation(V3::Y * num(-41)),
            Affine::from_scale(V3::splat(num(4))),
        ];
        let p = V3::new(-num(312), num(913), num(1i128 << 84));
        for a in 0..=16 {
            for b in 0..=16 - a {
                let left = 16 - a - b;
                for c in 0..=left {
                    let raw = [a, b, c, left - c];
                    let w = Weights {
                        joints: [0, 1, 2, 3],
                        weights: raw.map(|v| num(v) / num(16)),
                    };
                    let actual = w.matrix(&transforms).transform_point3(p);
                    let expected = raw
                        .into_iter()
                        .zip(transforms)
                        .map(|(k, m)| m.transform_point3(p) * num(k))
                        .sum::<V3>()
                        / num(16);
                    assert_eq!(actual, expected);
                    let packed = w.packed();
                    assert_eq!(packed.map(u32::from).into_iter().sum::<u32>(), 65535);
                    for (code, k) in packed.into_iter().zip(raw) {
                        assert!((i32::from(code) * 16 - 65535 * k).abs() <= 24);
                    }
                }
            }
        }
    }
    #[test]
    fn quaternion_matches_basis_on_small_and_half_turns() {
        for d in [-360, -181, -180, -90, -1, 0, 1, 90, 179, 180, 181, 360] {
            let t = num(d).to_radians();
            for r in [
                Rotation::xyz(t, ZERO, ZERO),
                Rotation::xyz(ZERO, t, t),
                Rotation::xyz(t, t / TWO, -t),
            ] {
                let h = r.quaternion();
                let axis = h.truncate();
                let eps = ONE / num(1_000_000_000_000_000u64);
                assert!((h.length_squared() - ONE).abs() <= eps);
                for v in V3::AXES {
                    let rotated = v + TWO * axis.cross(h.w * v + axis.cross(v));
                    assert!(rotated.abs_diff_eq(r * v, eps));
                }
            }
        }
    }
}
