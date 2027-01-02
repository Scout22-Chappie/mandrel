//! Non-human anatomy is a composition contract. It does not prescribe joint names.
mod fit;
#[cfg(test)]
mod tests;
use crate::fixed::{q as num, *};
use crate::{
    contact::Solid,
    error::{Error, Result},
    material::Pattern,
    quality_gate::Grade,
    scene::Scene,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Archetype {
    Humanoid,
    Portrait,
    NonHuman,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anatomy {
    appendages: Vec<String>,
    #[serde(default)]
    insertions: Vec<Insertion>,
    #[serde(default)]
    seats: Vec<Seat>,
    #[serde(default)]
    ports: Vec<Seat>,
    #[serde(default)]
    eyes: Vec<Eye>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Eye {
    globe: String,
    lid: String,
    blink: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Insertion {
    pair: [String; 2],
    joint: String,
    center_mm: V3,
    radius_mm: Q,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Seat {
    part: String,
    base: String,
    max_mm: Q,
}
fn fail(msg: impl Into<String>) -> Error {
    Error::new("perfunctory_geometry", msg)
}
pub fn archetype(
    kind: Option<Archetype>,
    anatomy: Option<&Anatomy>,
    grade: Option<Grade>,
    rig: bool,
    portrait: bool,
    human: bool,
) -> Result<()> {
    if matches!(kind, Some(Archetype::NonHuman)) {
        if portrait || human || !rig || grade != Some(Grade::Character) || anatomy.is_none() {
            return Err(fail(
                "non_human requires character, skeleton and anatomy, no human generator",
            ));
        }
    } else if anatomy.is_some()
        || matches!(kind, Some(Archetype::Portrait)) && !portrait
        || matches!(kind, Some(Archetype::Humanoid)) && portrait
    {
        return Err(fail("archetype and anatomy mismatch"));
    }
    Ok(())
}

impl Anatomy {
    pub fn require_regions<'a>(
        &'a self,
        s: &Scene,
        out: &mut Vec<(&'a str, u64, Q)>,
    ) -> Result<()> {
        if self.appendages.len() < 4 {
            return Err(fail("need at least four locomotor or manipulator regions"));
        }
        out.extend([
            ("head", 3500, q(30000)),
            ("torso", 2000, q(3000)),
            ("outer", 3500, q(2200)),
        ]);
        for name in &self.appendages {
            out.push((name.as_str(), 1200, q(20000)))
        }
        let mut unique = BTreeSet::new();
        for &(name, _, _) in out.iter() {
            let r = s
                .regions
                .get(name)
                .ok_or_else(|| fail(format!("missing region {name}")))?;
            let Some(i) = s.parts.iter().position(|p| p.id == r.part_id) else {
                return Err(fail(format!("unknown region part {}", r.part_id)));
            };
            if !unique.insert(i) || s.bare[i] || s.parts[i].mesh.hair.is_some() {
                return Err(fail(format!(
                    "{name} must have independent shaped tissue or equipment"
                ))
                .part(&r.part_id));
            }
        }
        Ok(())
    }
    pub fn audit(&self, s: &Scene) -> Result<Value> {
        let rig = s.rig.as_ref().unwrap();
        let cycle = rig
            .cycle
            .as_ref()
            .ok_or_else(|| fail("a playable non-human needs a motion cycle"))?;
        let id = |key: &str| {
            s.parts
                .iter()
                .position(|p| p.id == key)
                .ok_or_else(|| fail(format!("unknown anatomical part {key}")))
        };
        let joint = |key: &str| {
            rig.joints
                .iter()
                .position(|j| j.id == key)
                .ok_or_else(|| fail(format!("unknown joint {key}")))
        };
        let mut bindings = json!({});
        for (i, p) in s.parts.iter().enumerate() {
            let mut used = BTreeSet::new();
            for (k, w) in rig.weights[i].iter().enumerate() {
                if w.weights.iter().any(|v| !(ZERO..=ONE).contains(v))
                    || (w.weights.iter().copied().sum::<Q>() - ONE).abs()
                        > (num(1) / num(100000u128))
                {
                    return Err(fail(format!("unnormalized skin vertex {k}")).part(&p.id));
                }
                for (&j, &v) in w.joints.iter().zip(&w.weights) {
                    if j as usize >= rig.joints.len() {
                        return Err(fail("skin index out of range").part(&p.id));
                    }
                    if v > ZERO {
                        used.insert(&rig.joints[j as usize].id);
                    }
                }
            }
            if rig.mounts[i].is_none() && rig.scope[i].is_none() {
                return Err(fail("missing mount or skin domain").part(&p.id));
            }
            bindings[&p.id] = json!({"mount":rig.mounts[i].map(|j|&rig.joints[j].id),"domain":rig.scope[i],"influences":used});
        }
        let mut joints = BTreeMap::new();
        let organic = |i: usize| {
            s.materials[s.parts[i].material]
                .finish
                .as_ref()
                .is_some_and(|f| {
                    matches!(
                        f.pattern,
                        Pattern::Scales
                            | Pattern::Keratin
                            | Pattern::Veins
                            | Pattern::BeastEye
                            | Pattern::Chitin
                    )
                })
        };
        for a in &self.insertions {
            let (i, j) = (id(&a.pair[0])?, id(&a.pair[1])?);
            if i == j
                || !organic(i)
                || !organic(j)
                || !((num(1) / num(10))..=num(185)).contains(&a.radius_mm)
                || !a.center_mm.is_finite()
                || joints
                    .insert((i.max(j), i.min(j)), (joint(&a.joint)?, a))
                    .is_some()
            {
                return Err(fail(format!("invalid tissue insertion {:?}", a.pair)));
            }
        }
        let mut contacts = Vec::new();
        let mut bases = BTreeMap::new();

        let mut membranes = BTreeMap::new();
        for (i, p) in s.parts.iter().enumerate() {
            if s.materials[p.material]
                .finish
                .as_ref()
                .is_some_and(|f| matches!(f.pattern, Pattern::BeastEye))
                && !self.eyes.iter().any(|e| e.globe == p.id)
            {
                return Err(fail("optical globe requires a blink audit").part(&p.id));
            }
            if let Some(base) = &p.mesh.support
                && (!self.seats.iter().any(|a| a.part == p.id && a.base == *base)
                    || !organic(id(base)?)
                    || !s.regions.values().any(|r| r.part_id == *base))
            {
                return Err(Error::new(
                    "floating_mount",
                    "fitted gear requires a direct tissue seat",
                )
                .part(&p.id));
            }
            if let Some(a) = self.seats.iter().find(|a| a.part == p.id) {
                bases.insert(i, id(&a.base)?);
            }
        }
        for seat in &self.seats {
            let (i, j) = (id(&seat.part)?, id(&seat.base)?);
            if i == j
                || seat.max_mm <= ZERO
                || seat.max_mm > num(4)
                || joints.contains_key(&(i.max(j), i.min(j)))
                || !s.regions.values().any(|r| r.part_id == seat.base)
                || bases.contains_key(&j)
            {
                return Err(Error::new(
                    "floating_mount",
                    "seat must fit directly against a substrate",
                )
                .part(&seat.part));
            }
            contacts.push(
                fit::Contact::new(
                    i,
                    j,
                    seat.max_mm,
                    &s.parts[i].mesh,
                    &Solid::collider(&s.parts[j]),
                )
                .map_err(|e| e.part(&seat.part))?,
            );
        }
        let mut fits = vec![];
        for seat in &self.ports {
            let (i, j) = (id(&seat.part)?, id(&seat.base)?);
            let item = &s.parts[i];
            if item.mesh.support.is_some()
                || !(item.rotary
                    || item.braid.is_some()
                    || item.cloth.is_some()
                    || !item.machining.report.is_null())
            {
                return Err(Error::new(
                    "floating_mount",
                    "only rotary, hose, sewn or machined interfaces accept port contact",
                )
                .part(&seat.part));
            }
            if i == j
                || !(ZERO..=num(4)).contains(&seat.max_mm)
                || seat.max_mm == ZERO
                || joints.contains_key(&(i.max(j), i.min(j)))
            {
                return Err(fail("invalid mounting seat").part(&seat.part));
            }
            fits.push((i, j, seat.max_mm, ZERO));
        }
        let mut eyes = vec![];
        for e in &self.eyes {
            let i = id(&e.globe)?;
            let j = id(&e.lid)?;
            let blink = s
                .morphs
                .get(&e.lid)
                .and_then(|targets| targets.iter().find(|t| t.name == e.blink))
                .ok_or_else(|| fail("missing blink target").part(&e.lid))?;
            if !blink.keys.iter().any(|k| k[1] == crate::fixed::ONE)
                || !blink.keys.iter().any(|k| k[1] == crate::fixed::ZERO)
                || rig.mounts[i].is_none()
                || rig.mounts[i] != rig.mounts[j]
            {
                return Err(
                    fail("eye and lid require a common local frame and full closure")
                        .part(&e.globe),
                );
            }
            if joints.contains_key(&(i.max(j), i.min(j)))
                || membranes
                    .insert(j, (i, [Q::MAX, ZERO, ZERO, ONE, ONE]))
                    .is_some()
            {
                return Err(fail("invalid membrane attachment").part(&e.lid));
            }
            eyes.push((i, j, blink));
        }
        let mut times: Vec<_> = (0..=cycle.frames)
            .map(|k| num(k) / num(cycle.frames))
            .collect();
        for t in cycle.tracks.values() {
            for k in 0..2 * t.frequency {
                times.push({
                    let u = (num(k) * MID + t.phase_offset) / num(t.frequency);
                    u - u.floor()
                })
            }
        }
        for t in s.morphs.values().flatten() {
            times.extend(t.keys.iter().map(|q| q[0] / cycle.seconds))
        }
        for (_, _, blink) in &eyes {
            for pair in blink.keys.windows(2) {
                let [[a, u], [b, v]] = [pair[0], pair[1]];
                if (u - crate::fixed::MID) * (v - crate::fixed::MID) < crate::fixed::ZERO {
                    times.push((a + (b - a) * (crate::fixed::MID - u) / (v - u)) / cycle.seconds);
                }
            }
        }
        times.sort_unstable();
        times.dedup_by(|a, b| (*a - *b).abs() < (num(1) / num(1000000u128)));
        let mut rows = vec![];
        let mut closed = vec![];
        // Only distances invariant under a shared rigid transform can be reused.
        let unscaled = cycle.tracks.values().all(|t| t.scale_delta == V3::ZERO);
        let mut fixed_edges = BTreeSet::new();
        for phase in std::iter::once(None).chain(times.into_iter().map(Some)) {
            let mut closest = vec![Q::MAX; s.parts.len()];
            let mut connected = vec![Vec::new(); s.parts.len()];
            let xform = phase.map(|t| rig.transforms(t));
            let mut geo = Vec::new();
            let mut samples = BTreeMap::new();
            for (i, p) in s.parts.iter().enumerate() {
                let mut vertices = p.mesh.positions.clone();
                if let Some(t) = phase
                    && let Some(targets) = s.morphs.get(&p.id)
                {
                    for shape in targets {
                        let w = shape.value(t * cycle.seconds);
                        for (v, d) in vertices.iter_mut().zip(&shape.dp) {
                            *v += *d * w
                        }
                    }
                }
                if let Some((g, stats)) = membranes.get_mut(&i) {
                    let eye = &s.parts[*g];
                    let v = fit::eyelid(
                        &p.mesh,
                        &vertices,
                        (eye.bounds.min + eye.bounds.max) * MID,
                        eye.bounds.extent().x * MID,
                    )
                    .map_err(|mut e| {
                        e.message = format!("{} at phase {phase:?}", e.message);
                        e.part(&p.id)
                    })?;
                    for k in 0..5 {
                        stats[k] = if k == 0 || k == 3 {
                            stats[k].min(v[k])
                        } else {
                            stats[k].max(v[k])
                        };
                    }
                }
                if let Some(ref mats) = xform {
                    for (v, w) in vertices.iter_mut().zip(&rig.weights[i]) {
                        *v = w.matrix(mats).transform_point3(*v)
                    }
                }
                let bbox = vertices
                    .iter()
                    .fold((V3::splat(Q::MAX), V3::splat(-Q::MAX)), |(a, b), &p| {
                        (a.min(p), b.max(p))
                    });
                let points = vertices.to_vec();
                let solid = if p.mesh.hair.is_some() {
                    Solid::surface(&points, p.mesh.triangles.iter().enumerate(), ONE)
                } else {
                    Solid::garment(p, points)
                };
                if bases.contains_key(&i)
                    || membranes.contains_key(&i)
                    || membranes.values().any(|(g, _)| *g == i)
                {
                    samples.insert(i, vertices);
                }
                geo.push((bbox, solid))
            }
            let mut tested = 0;
            for (i, (a, left)) in geo.iter().enumerate() {
                let p = &s.parts[i];
                if phase.is_some()
                    && p.mesh.hair.is_none()
                    && (rig.mounts[i].is_none() || s.morphs.contains_key(&p.id))
                    && let Some(at) = left.penetration(left)
                {
                    return Err(Error::new(
                        "assembly_interference",
                        format!("self at {at}, phase {phase:?}"),
                    )
                    .part(&p.id));
                }
                for (j, (b, right)) in geo[..i].iter().enumerate() {
                    let q = &s.parts[j];
                    if p.mesh.hair.is_some() && q.mesh.hair.is_some() {
                        continue;
                    }
                    let delta = (a.0 - b.1).max(b.0 - a.1).max(V3::ZERO).length();
                    if delta > (num(41) / num(10000)) {
                        continue;
                    }
                    let rigid = unscaled
                        && rig.mounts[i].is_some()
                        && rig.mounts[i] == rig.mounts[j]
                        && !s.morphs.contains_key(&p.id)
                        && !s.morphs.contains_key(&q.id);
                    if phase.is_some() && rigid {
                        if fixed_edges.contains(&(i, j)) {
                            connected[i].push(j);
                            connected[j].push(i);
                        }
                        continue;
                    }
                    let insert = joints.get(&(i, j)).map(|(k, slot)| {
                        let center = slot.center_mm * (num(1) / num(1000));
                        (
                            xform
                                .as_ref()
                                .map_or(center, |m| m[*k].transform_point3(center)),
                            slot.radius_mm * (num(1) / num(1000)),
                        )
                    });
                    tested += 1;
                    if delta == ZERO
                        && let Some(at) = left.intrusion(right, insert)
                    {
                        return Err(Error::new(
                            "assembly_interference",
                            format!(
                                "{} vs {} at {} mm, phase {phase:?}",
                                p.id,
                                q.id,
                                at * crate::fixed::q(1000)
                            ),
                        )
                        .part(&p.id));
                    }
                    {
                        let gap = left
                            .separation(right, crate::fixed::q(41) / crate::fixed::q(10000))
                            * num(1000);
                        closest[i] = closest[i].min(gap);
                        closest[j] = closest[j].min(gap);
                        if gap <= num(4) {
                            if rigid {
                                fixed_edges.insert((i, j));
                            }
                            connected[i].push(j);
                            connected[j].push(i)
                        }
                    }
                }
            }
            for fit in &mut contacts {
                let (i, j) = (fit.i, fit.j);
                fit.measure(&samples[&i], &geo[i].1, &geo[j].1, phase)
                    .map_err(|e| e.part(&s.parts[i].id))?;
            }
            for (i, j, limit, worst) in &mut fits {
                let gap = geo[*i]
                    .1
                    .separation(&geo[*j].1, (*limit + ONE / num(10)) / num(1000))
                    * num(1000);
                if gap > *limit {
                    return Err(Error::new(
                        "floating_mount",
                        format!(
                            "{} gap to {} is at least {gap} mm at {phase:?}",
                            s.parts[*i].id, s.parts[*j].id
                        ),
                    )
                    .part(&s.parts[*i].id));
                }
                *worst = (*worst).max(gap);
            }
            {
                let mut reach = BTreeSet::new();
                let mut todo = vec![id(&s.regions["torso"].part_id)?];
                while let Some(i) = todo.pop() {
                    if reach.insert(i) {
                        todo.extend(&connected[i]);
                    }
                }
                if let Some((i, p)) = s.parts.iter().enumerate().find(|(i, _)| !reach.contains(i)) {
                    return Err(Error::new(
                        "floating_mount",
                        format!(
                            "unseated component {} (nearest {} mm, disconnected from torso) at {phase:?}",
                            p.id, closest[i]
                        ),
                    )
                    .part(&p.id));
                }
            }
            for &(i, j, shape) in &eyes {
                let w = phase.map_or(crate::fixed::ZERO, |t| shape.value(t * cycle.seconds));
                if w != crate::fixed::ZERO && w < crate::fixed::q(9999) / crate::fixed::q(10000) {
                    continue;
                }
                let eye = &s.parts[i];
                let r = eye.bounds.extent().x * MID;
                let c = (eye.bounds.max + eye.bounds.min) * MID;
                let mat = xform
                    .as_ref()
                    .map_or(Affine::IDENTITY, |m| m[rig.mounts[i].unwrap()]);
                let dir = mat.transform_vector3(V3::new(
                    num(1) / num(100000),
                    num(1) / num(100000),
                    -ONE,
                ));
                let mut visible = 0;
                let mut rays = 0;
                for y in -20..=20 {
                    for x in -20..=20 {
                        let start = mat.transform_point3(
                            c + V3::new(num(x) / num(20), num(y) / num(20), TWO) * r,
                        );
                        let depth = |index: usize| {
                            let mut d = Q::MAX;
                            geo[index].1.layers(start, dir, |f, w| {
                                let [a, b, c] = s.parts[index].mesh.triangles[f]
                                    .indices
                                    .map(|k| samples[&index][k as usize]);
                                d = d.min((a * w[0] + b * w[1] + c * w[2] - start).dot(dir))
                            });
                            d
                        };
                        let surface = depth(i);
                        if surface != Q::MAX && surface.is_finite() {
                            rays += 1;
                            visible += usize::from(depth(j) >= surface)
                        }
                    }
                }
                if rays == 0
                    || if w > crate::fixed::q(99) / crate::fixed::q(100) {
                        visible != 0
                    } else {
                        visible < rays / 4
                    }
                {
                    return Err(fail(format!(
                        "blink {w}: {visible}/{rays} visible rays at {phase:?}"
                    ))
                    .part(&eye.id));
                }
                if w > crate::fixed::q(99) / crate::fixed::q(100) {
                    closed.push(json!({"globe":eye.id,"phase":phase,"rays":rays,"visible":visible}))
                }
            }
            rows.push(json!({"phase":phase,"narrow_pairs":tested}));
        }
        let shells:BTreeMap<_,_>=membranes.into_iter().map(|(i,(_,v))|(&s.parts[i].id,json!({"radial_clearance_mm":[v[0],v[1]],"max_edge_altitude_ratio":v[2],"area_ratio_range":[v[3],v[4]]}))).collect();
        let seats: Vec<_> = contacts.iter().map(|c| c.report(s)).collect();
        let ports:Vec<_>=fits.into_iter().map(|(i,j,_,gap)|json!({"part":s.parts[i].id,"base":s.parts[j].id,"peak_gap_mm":gap})).collect();
        Ok(
            json!({"archetype":"non_human","bindings":bindings,"joints":rig.joints.len(),"poses":rows,"seats":seats,"ports":ports,"membranes":shells,"tissue_junctions":joints.len(),"closed":closed,"illegal_penetrations":0}),
        )
    }
}
