//! Existing-asset editing. A revision contains sparse overrides in source index space.
mod alignment;
mod artifact;
mod assembly;
mod asset;
mod autorepair;
mod blockout;
mod certificate;
mod clay;
mod deform;
pub(crate) mod discovery;
mod fillet;
mod heal;
mod overview;
mod scan;
mod selector;
mod solver;
mod stack;
pub(crate) use clay::DeviceScope;
mod constraints;
mod contour;
mod contracts;
mod coordinates;
mod evidence;
mod glb;
pub(crate) use glb::{exchange, ingest_mesh};
mod joint;
mod native;
mod pattern;
mod photo;
mod redline;
mod repair;
mod reverse;
mod revision;
mod scope;
mod selection;
mod silhouette;
mod subpixel;
mod support;
mod surface_path;
mod tasks;
mod vision;
use crate::fixed::{q as num, *};
use crate::{
    error::{Error, Result},
    fit::Camera,
};
mod numeric;
mod svg;
use crate::legacy_numeric::Measure;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(crate) fn texture_payload<T>(
    path: &Path,
    read: impl FnOnce(&Value, &[u8]) -> Result<T>,
) -> Result<T> {
    let src = glb::Source::open(path)?;
    read(&src.doc, src.payload())
}
fn bad(e: impl std::fmt::Display) -> Error {
    Error::new("invalid_studio", e.to_string())
}
fn output(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = std::fs::File::create_new(path).map_err(|e| Error::file(path, e))?;
    file.write_all(bytes).map_err(|e| Error::file(path, e))
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, Ord, PartialOrd, Eq, PartialEq)]
#[serde(deny_unknown_fields)]
struct Key {
    node: usize,
    primitive: usize,
}
struct Geometry {
    removed: BTreeSet<usize>,
    indexed: bool,
    points: Vec<V3>,
    faces: Vec<[usize; 3]>,
}
#[derive(Clone, Default)]
struct Patch {
    material: Option<usize>,
    rows: BTreeMap<String, BTreeMap<usize, Vec<u8>>>,
    topology: glb::Topology,
    positions: BTreeMap<usize, V3>,
    faces: BTreeMap<usize, [usize; 3]>,
}
type Changes = BTreeMap<Key, Patch>;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    selected: BTreeSet<usize>,
    key: Key,
    free: BTreeSet<usize>,
    thickness: Vec<Thickness>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Thickness {
    pair: [usize; 2],
    range_mm: [Q; 2],
}
impl Thickness {
    fn check(&self, points: &[V3], world: Affine) -> Result<()> {
        let [a, b] = self.pair;
        let [lo, hi] = self.range_mm;
        if a == b || a >= points.len() || b >= points.len() || lo <= ZERO || hi < lo {
            return Err(bad(format!("invalid thickness pair {a},{b} or range_mm")));
        }
        let d = world.transform_vector3(points[a] - points[b]).length();
        if !(lo..=hi).contains(&d) {
            return Err(bad(format!("thickness {a},{b} outside allowed range"))
                .details(json!({"measured_mm":d,"range_mm":self.range_mm})));
        }
        Ok(())
    }
}
#[derive(Default, Clone)]
struct Revision {
    stack: Option<Arc<stack::Stack>>,
    selectors: BTreeMap<String, Arc<selector::Saved>>,
    graphs: BTreeMap<String, Arc<solver::Graph>>,
    paths: BTreeMap<String, surface_path::Chain>,
    native: Option<Arc<native::Project>>,
    source: Option<Arc<glb::Source>>,
    view: alignment::View,
    selections: BTreeMap<String, Region>,
    changes: Changes,
    region: Option<Region>,
}
#[derive(Default, Clone)]
pub struct Session {
    fillet_window: Option<Arc<fillet::Window>>,
    future: Vec<Arc<Revision>>,
    log: Vec<Arc<Value>>,
    staged: BTreeMap<PathBuf, Vec<u8>>,
    current: Arc<Revision>,
    history: Vec<Arc<Revision>>,
    marks: BTreeMap<String, Arc<Revision>>,
}
// Internally tagged enums buffer map keys as strings before deserialization.
fn indexed<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<BTreeMap<usize, T>, D::Error> {
    use serde::de::Error;
    BTreeMap::<String, T>::deserialize(d)?
        .into_iter()
        .map(|(key, value)| {
            let id = key.parse::<usize>().map_err(D::Error::custom)?;
            if id.to_string() != key {
                return Err(D::Error::custom("expected canonical decimal index"));
            }
            Ok((id, value))
        })
        .collect()
}
fn runtime_options() -> Value {
    json!({})
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Help,
    Open {
        path: PathBuf,
    },
    Query {
        key: Option<Key>,
        pose: Option<glb::Pose>,
        #[serde(default)]
        faces: Vec<usize>,
        #[serde(default)]
        vertices: Vec<usize>,
    },
    Region {
        key: Key,
        vertices: Vec<usize>,
        #[serde(default)]
        fixed: Vec<usize>,
        lock_boundary: Option<bool>,
        #[serde(default)]
        thickness: Vec<Thickness>,
    },
    Move {
        motion: Motion,
        #[serde(default, deserialize_with = "indexed")]
        weights: BTreeMap<usize, Q>,
    },
    SetPositions {
        #[serde(deserialize_with = "indexed")]
        world_mm: BTreeMap<usize, V3>,
    },
    Rebuild {
        spec: glb::Rebuild,
    },
    Collision {
        spec: glb::Collision,
    },
    Retopology {
        #[serde(deserialize_with = "indexed")]
        faces: BTreeMap<usize, [usize; 3]>,
    },
    Fit {
        spec: contour::Fit,
    },
    Review {
        spec: Box<clay::Review>,
    },
    Diff,
    Checkpoint {
        name: String,
    },
    Undo {
        name: Option<String>,
    },
    Redo,
    Save {
        path: PathBuf,
        #[serde(default)]
        strict: bool,
        allow_loss: Option<Vec<String>>,
    },
    RuntimeAsset {
        action: String,
        path: PathBuf,
        output: Option<PathBuf>,
        #[serde(default = "runtime_options")]
        options: Value,
        #[serde(default)]
        dry_run: bool,
    },
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Motion {
    Rotate {
        center_mm: V3,
        axis: V3,
        degrees: Q,
        space: Option<String>,
    },
    Scale {
        center_mm: V3,
        factors: V3,
        space: Option<String>,
    },
    Offset {
        delta_mm: V3,
        space: String,
    },
    Deform {
        spec: Box<deform::Spec>,
    },
    Screen {
        delta_px: V2,
    },
    Pixel {
        point_px: V2,
    },
    Normal {
        distance_mm: Q,
    },
    Smooth {
        factor: Q,
    },
    Slide {
        towards: usize,
        factor: Q,
    },
    Translate {
        delta_mm: V3,
    },
    Ray {
        camera: Box<Camera>,
        distance_mm: Q,
    },
    Sections {
        axis: V3,
        stations: Vec<(Q, V3)>,
    },
    Cage {
        min_mm: V3,
        max_mm: V3,
        offsets_mm: Box<[V3; 8]>,
    },
}
impl Motion {
    fn apply(
        &self,
        points: &mut [V3],
        free: &BTreeSet<usize>,
        weights: BTreeMap<usize, Q>,
        rev: &Revision,
        world: Affine,
        faces: &[[usize; 3]],
    ) -> Result<()> {
        if weights
            .iter()
            .any(|(i, w)| !free.contains(i) || !(ZERO..=ONE).contains(w))
        {
            return Err(bad("weights require editable indices and values in [0,1]"));
        }
        let frame = |space: &str| -> Result<Affine> {
            match space {
                "world" => Ok(Affine::IDENTITY),
                "local" => Ok(world),
                "camera" => {
                    let c = rev.view.camera()?.projection()?;
                    Ok(Affine {
                        basis: Matrix3([c.right, c.down, -c.back]),
                        origin: c.origin,
                    })
                }
                _ => Err(bad("unknown transform space")),
            }
        };
        let delta: Box<dyn Fn(V3) -> V3> = match self {
            Self::Rotate {
                center_mm,
                axis,
                degrees,
                space,
            } => {
                let f = frame(space.as_deref().unwrap_or("world"))?;
                let inverse = f.inverse();
                let rot = Affine::from_axis_angle(
                    axis.try_normalize()
                        .ok_or_else(|| bad("zero rotation axis"))?,
                    degrees.to_radians(),
                );
                Box::new(move |p| {
                    let q = inverse.transform_point3(p) - *center_mm;
                    f.transform_vector3(rot.transform_vector3(q) - q)
                })
            }
            Self::Scale {
                center_mm,
                factors,
                space,
            } => {
                if factors.min_element() <= ZERO {
                    return Err(bad("scale factors must be positive"));
                }
                let f = frame(space.as_deref().unwrap_or("world"))?;
                let inverse = f.inverse();
                Box::new(move |p| {
                    f.transform_vector3(
                        (inverse.transform_point3(p) - *center_mm) * (*factors - V3::splat(ONE)),
                    )
                })
            }
            Self::Offset { delta_mm, space } => {
                let d = frame(space)?.transform_vector3(*delta_mm);
                Box::new(move |_| d)
            }
            Self::Deform { spec } => {
                let transform = frame(spec.space.as_deref().unwrap_or("world"))?;
                return spec.apply(points, free, &weights, transform, rev);
            }
            Self::Screen { .. }
            | Self::Pixel { .. }
            | Self::Normal { .. }
            | Self::Smooth { .. }
            | Self::Slide { .. } => {
                let mut next = BTreeMap::new();
                for &i in free {
                    let p = points[i];
                    let delta = match self {
                        Self::Pixel { .. } | Self::Screen { .. } => {
                            let c = rev.view.camera()?.projection()?;
                            let px = match self {
                                Self::Pixel { point_px } if free.len() == 1 => *point_px,
                                Self::Screen { delta_px } => c.project(p)?.0 + *delta_px,
                                _ => return Err(bad("pixel requires one editable point")),
                            };
                            c.unproject(px, c.back.dot(c.origin - p))? - p
                        }
                        Self::Normal { distance_mm } => {
                            faces
                                .iter()
                                .filter(|f| f.contains(&i))
                                .map(|&f| normal(points, f))
                                .sum::<V3>()
                                .try_normalize()
                                .ok_or_else(|| bad("undefined vertex normal"))?
                                * *distance_mm
                        }
                        Self::Smooth { factor } if (ZERO..=ONE).contains(factor) => {
                            let adjacent: BTreeSet<_> = faces
                                .iter()
                                .filter(|f| f.contains(&i))
                                .flatten()
                                .copied()
                                .filter(|&j| j != i)
                                .collect();
                            if adjacent.is_empty() {
                                return Err(bad("isolated vertex"));
                            }
                            (adjacent.iter().map(|&j| points[j]).sum::<V3>() / num(adjacent.len())
                                - p)
                                * *factor
                        }
                        Self::Slide { towards, factor }
                            if (ZERO..ONE).contains(factor)
                                && *towards != i
                                && faces.iter().any(|f| f.contains(&i) && f.contains(towards)) =>
                        {
                            (points[*towards] - p) * *factor
                        }
                        _ => return Err(bad("invalid factor or nonadjacent slide target")),
                    };
                    next.insert(i, p + delta * weights.get(&i).copied().unwrap_or(ONE));
                }
                for (i, p) in next {
                    points[i] = p
                }
                return Ok(());
            }
            Self::Translate { delta_mm } => Box::new(|_| *delta_mm),
            Self::Cage {
                min_mm,
                max_mm,
                offsets_mm,
            } => {
                if (*max_mm - *min_mm).min_element() <= ZERO
                    || free.iter().any(|&i| {
                        (points[i] - *min_mm).min_element() < ZERO
                            || (*max_mm - points[i]).min_element() < ZERO
                    })
                {
                    return Err(bad("a positive cage must enclose all editable vertices"));
                }
                Box::new(move |p| {
                    let t = (p - *min_mm) / (*max_mm - *min_mm);
                    let side = |j: usize| offsets_mm[j].lerp(offsets_mm[j + 1], t.x);
                    side(0)
                        .lerp(side(2), t.y)
                        .lerp(side(4).lerp(side(6), t.y), t.z)
                })
            }
            Self::Ray {
                camera,
                distance_mm,
            } => {
                if !camera.calibrated {
                    return Err(bad("ray requires calibrated camera"));
                }
                let c = camera.projection()?;
                for &i in free {
                    c.project(points[i])?;
                }
                Box::new(move |p| {
                    if c.perspective {
                        (p - c.origin).normalize() * *distance_mm
                    } else {
                        -c.back * *distance_mm
                    }
                })
            }
            Self::Sections { axis, stations } => {
                let axis = axis
                    .try_normalize()
                    .ok_or_else(|| bad("invalid section axis"))?;
                if stations.len() < 2 || stations.windows(2).any(|s| s[1].0 <= s[0].0) {
                    return Err(bad("expected ascending [station_mm, delta_mm] pairs"));
                }
                Box::new(move |p| {
                    let t = p.dot(axis);
                    let k = stations.partition_point(|s| s.0 < t);
                    if k == 0 {
                        stations[0].1
                    } else if k == stations.len() {
                        stations[k - 1].1
                    } else {
                        let (a, u) = stations[k - 1];
                        let (b, v) = stations[k];
                        u.lerp(v, (t - a) / (b - a))
                    }
                })
            }
        };
        for &i in free {
            points[i] += delta(points[i]) * weights.get(&i).copied().unwrap_or(ONE);
            if let Self::Ray { camera, .. } = self {
                camera.projection()?.project(points[i])?;
            }
        }
        Ok(())
    }
}
fn edges([a, b, c]: [usize; 3]) -> [(usize, usize); 3] {
    [(a, b), (b, c), (c, a)]
}
fn normal(p: &[V3], [a, b, c]: [usize; 3]) -> V3 {
    (p[b] - p[a]).cross(p[c] - p[a])
}
impl Geometry {
    fn select(
        &self,
        key: Key,
        vertices: Vec<usize>,
        fixed: Vec<usize>,
        lock: bool,
    ) -> Result<Region> {
        let mut free = BTreeSet::new();
        for i in vertices {
            if i >= self.points.len() || self.removed.contains(&i) || !free.insert(i) {
                return Err(bad(format!("invalid or repeated vertex {i}")));
            }
        }
        let selected = free.clone();
        if lock {
            let mut boundary = BTreeSet::new();
            let mut counts = BTreeMap::new();
            for &f in &self.faces {
                for (i, j) in edges(f) {
                    if free.contains(&i) && free.contains(&j) {
                        *counts.entry((i.min(j), i.max(j))).or_insert(0) += 1;
                    } else {
                        boundary.extend([i, j]);
                    }
                }
            }
            for ((a, b), n) in counts {
                if n != 2 {
                    boundary.extend([a, b])
                }
            }
            free.retain(|i| !boundary.contains(i));
        }
        for i in fixed {
            if i >= self.points.len() {
                return Err(bad("unknown fixed vertex"));
            }
            free.remove(&i);
        }
        if selected.is_empty() {
            return Err(bad("region must contain vertices"));
        }
        Ok(Region {
            selected,
            key,
            free,
            thickness: vec![],
        })
    }
    fn replace(&self, free: &BTreeSet<usize>, faces: &BTreeMap<usize, [usize; 3]>) -> Result<()> {
        if !self.indexed {
            return Err(bad("retopology requires indexed triangles"));
        }
        if faces.is_empty() {
            return Err(bad("empty topology patch"));
        }
        let mut old = BTreeSet::new();
        let mut new = BTreeSet::new();
        let mut triangles = BTreeSet::new();
        for (&id, &f) in faces {
            let prev = *self
                .faces
                .get(id)
                .ok_or_else(|| bad(format!("unknown face {id}")))?;
            if prev.iter().chain(&f).any(|i| !free.contains(i)) {
                return Err(bad(format!("face {id} crosses region lock")));
            }
            if normal(&self.points, f).dot(normal(&self.points, prev)) <= ZERO {
                return Err(bad(format!("degenerate or flipped replacement {id}")));
            }
            let mut sorted = f;
            sorted.sort();
            if !triangles.insert(sorted) {
                return Err(bad("duplicate replacement triangle"));
            }
            for e in edges(prev) {
                if !old.insert(e) {
                    return Err(bad("inconsistent source patch winding"));
                }
            }
            for e in edges(f) {
                if !new.insert(e) {
                    return Err(bad("inconsistent patch winding"));
                }
            }
        }
        let vertices =
            |set: &BTreeSet<(usize, usize)>| set.iter().map(|e| e.0).collect::<BTreeSet<_>>();
        if vertices(&old) != vertices(&new) {
            return Err(bad(
                "retriangulation must reuse exactly the original vertex set",
            ));
        }
        let boundary = |set: &BTreeSet<(usize, usize)>| {
            set.iter()
                .filter(|&&(a, b)| !set.contains(&(b, a)))
                .copied()
                .collect::<BTreeSet<_>>()
        };
        if boundary(&old) != boundary(&new) {
            return Err(bad("patch would change its oriented boundary"));
        }
        for (i, &f) in self.faces.iter().enumerate() {
            if !faces.contains_key(&i) && edges(f).iter().any(|e| new.contains(e)) {
                return Err(bad("nonmanifold replacement edge"));
            }
        }
        Ok(())
    }
}
// References are resolved once, before parsing the dependent command.
// Persist only the resolved command and never permit a dynamic operation name.
fn dependencies(v: &mut Value, prior: &[Value], validate: bool) -> Result<bool> {
    let mut found = false;
    match v {
        Value::Object(m) if m.contains_key("$step") => {
            let index = m["$step"]
                .as_u64()
                .ok_or_else(|| bad("$step requires a zero-based index"))?
                as usize;
            let pointer = m
                .get("pointer")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("missing pointer"))?;
            if m.len() != 2 || !pointer.starts_with('/') {
                return Err(bad("expected only $step and JSON pointer"));
            }
            if !validate {
                *v = prior
                    .get(index)
                    .and_then(|r| r.pointer(pointer))
                    .ok_or_else(|| bad("unknown earlier step or result pointer"))?
                    .clone();
            }
            found = true;
        }
        Value::Object(m) => {
            for x in m.values_mut() {
                found |= dependencies(x, prior, validate)?;
            }
        }
        Value::Array(rows) => {
            for x in rows {
                found |= dependencies(x, prior, validate)?;
            }
        }
        _ => {}
    }
    Ok(found)
}
impl Session {
    pub(crate) fn identity(&self) -> (*const (), usize, usize) {
        (
            Arc::as_ptr(&self.current).cast(),
            self.log.len(),
            self.marks.len(),
        )
    }
    pub fn run(&mut self, args: Value) -> Result<Value> {
        let mut args = args;
        let commands = args
            .as_array_mut()
            .ok_or_else(|| bad("commands must be an array"))?;
        let count = commands.len();
        let mut results = Vec::with_capacity(count);
        let mut parsed = Vec::with_capacity(count);
        for (i, c) in commands.iter_mut().enumerate() {
            if !c["op"].is_string() {
                return Err(discovery::failure(
                    bad("expected literal op"),
                    i,
                    c,
                    "not_started",
                ));
            }
            if matches!(
                c["op"].as_str(),
                Some(
                    "finish_asset"
                        | "save"
                        | "save_verified"
                        | "session_save"
                        | "native_save"
                        | "runtime_asset"
                )
            ) && i + 1 != count
            {
                return Err(discovery::failure(
                    bad(format!("{} must be last", c["op"].as_str().unwrap())),
                    i,
                    c,
                    "not_started",
                ));
            }
            if dependencies(c, &[], true).map_err(|e| discovery::failure(e, i, c, "not_started"))? {
                parsed.push(None);
                continue;
            }
            parsed.push(Some(
                alignment::parse_command(c)
                    .map_err(|e| discovery::failure(e, i, c, "not_started"))?,
            ));
        }
        let mut txn = self.clone();
        for (i, (c, op)) in commands.iter_mut().zip(parsed).enumerate() {
            let execute = match op {
                Some(op) => txn.execute(c, op, false),
                None => dependencies(c, &results, false).and_then(|_| txn.dispatch(c, false)),
            };
            let result = execute.map_err(|e| discovery::failure(e, i, c, "session_rolled_back"))?;
            results.push(result)
        }
        txn.flush().map_err(|e| {
            discovery::failure(e, count - 1, &commands[count - 1], "session_rolled_back")
        })?;
        *self = txn;
        let mut response = json!({});
        response["results"] = Value::Array(results);
        Ok(response)
    }
    fn revise(&mut self) -> &mut Revision {
        self.future.clear();
        self.history.push(self.current.clone());
        let rev = Arc::make_mut(&mut self.current);
        if let Some(graph) = &rev.stack {
            rev.stack = Some(graph.detached());
        }
        rev
    }
    fn step(&mut self, cmd: Command) -> Result<Value> {
        if matches!(cmd, Command::Help) {
            return Ok(help());
        }
        if let Command::RuntimeAsset {
            action,
            path,
            output,
            options,
            dry_run,
        } = cmd
        {
            if !self.staged.is_empty() {
                return Err(bad("commit pending Studio files before runtime_asset"));
            }
            return exchange::game::run(&action, &path, output.as_deref(), &options, dry_run);
        }
        if let Command::Open { path } = cmd {
            if !self.staged.is_empty() {
                return Err(bad("commit pending outputs before opening a new session"));
            }
            let src = glb::Source::open(&path)?;
            let mut info = src.info();
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("mgb"))
            {
                info["exchange"] = json!({"source":path,"editable":"mgb","precision":"decimal to Q127.128, signed zero normalized, inexact binary input rejected","layout":"dense streams; static formats triangulated, file comments and original layout omitted"});
            }
            *self = Self {
                current: Arc::new(Revision {
                    source: Some(Arc::new(src)),
                    ..Default::default()
                }),
                ..Default::default()
            };
            return Ok(info);
        }
        let rev = &self.current;
        match &cmd {
            Command::Checkpoint { name } => {
                if name.is_empty() {
                    return Err(bad("empty checkpoint name"));
                }
                self.marks.insert(name.clone(), rev.clone());
                return Ok(json!({"checkpoint":name}));
            }
            Command::Undo { name } => {
                if let Some(name) = name {
                    let mark = self
                        .marks
                        .get(name)
                        .ok_or_else(|| bad("unknown checkpoint"))?
                        .clone();
                    self.future.clear();
                    self.history.push(rev.clone());
                    self.current = mark;
                } else {
                    self.future.push(rev.clone());
                    self.current = self
                        .history
                        .pop()
                        .ok_or_else(|| bad("empty undo history"))?
                }
                return Ok(json!({"undo":true}));
            }
            Command::Redo => {
                self.history.push(rev.clone());
                self.current = self.future.pop().ok_or_else(|| bad("empty redo history"))?;
                return Ok(json!({"redo":true}));
            }
            _ => {}
        }
        let src = rev
            .source
            .as_ref()
            .ok_or_else(|| bad("open a MGB or create a blockout first"))?;
        match cmd {
            Command::Help | Command::Open { .. } | Command::RuntimeAsset { .. } => unreachable!(),
            Command::Query {
                pose,
                key,
                vertices,
                faces,
            } => {
                let Some(key) = key else {
                    if pose.is_some() || !vertices.is_empty() || !faces.is_empty() {
                        return Err(bad("query vertices requires key"));
                    }
                    return Ok(src.info());
                };
                if pose.is_none() && faces.is_empty() {
                    return src.point_query(key, &rev.changes, &vertices, rev.region.as_ref());
                }
                let geom = src.geometry(key, &rev.changes)?;
                let world = src.world(key.node)?;
                let posed = pose
                    .as_ref()
                    .map(|p| p.evaluate(src, &rev.changes, key))
                    .transpose()?;
                let mut out = vec![];
                for i in vertices {
                    if geom.removed.contains(&i) {
                        return Err(bad(format!("deleted vertex {i}")));
                    }
                    let &p = geom
                        .points
                        .get(i)
                        .ok_or_else(|| bad(format!("unknown vertex {i}")))?;
                    out.push(json!({"vertex":i,"local_mm":p,"world_mm":posed.as_ref().map_or_else(||world.transform_point3(p),|g|g.points[i]),"editable":rev.region.as_ref().is_some_and(|r|r.key==key&&r.free.contains(&i))}))
                }
                let mut triangles = BTreeMap::new();
                for i in faces {
                    triangles.insert(
                        i,
                        geom.faces
                            .get(i)
                            .ok_or_else(|| bad(format!("unknown face {i}")))?,
                    );
                }
                Ok(
                    json!({"vertices":out,"count":geom.points.len()-geom.removed.len(),"next_vertex":geom.points.len(),"removed":geom.removed,"triangles":geom.faces.len(),"faces":triangles}),
                )
            }
            Command::Diff => Ok(src.encode(&rev.changes)?.1),
            Command::Save {
                path,
                strict,
                allow_loss,
            } => {
                let (bytes, mut report) = src.encode(&rev.changes)?;
                report["verified"] = json!(false);
                report["alignment_status"] = json!("draft");
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("mgb"))
                {
                    support::authorize_save(rev, &mut report, strict, allow_loss.as_deref())?;
                    self.stage(path, bytes)?;
                } else {
                    let package = exchange::package(bytes, &path)?;
                    report["exchange"] = package.report;
                    report["byte_identical"] = json!(false);
                    support::authorize_save(rev, &mut report, strict, allow_loss.as_deref())?;
                    for (file, data) in package.files {
                        self.stage(file, data)?;
                    }
                }
                Ok(report)
            }
            Command::Region {
                key,
                vertices,
                fixed,
                lock_boundary,
                thickness,
            } => {
                let geometry = src.geometry(key, &rev.changes)?;
                let mut r = geometry.select(key, vertices, fixed, lock_boundary.unwrap_or(true))?;
                let world = src.world(key.node)?;
                for t in &thickness {
                    if t.pair.iter().any(|i| geometry.removed.contains(i)) {
                        return Err(bad("deleted thickness endpoint"));
                    }
                    t.check(&geometry.points, world)?
                }
                r.thickness = thickness;
                let result = json!({"editable":r.free.len(),"key":key});
                self.revise().region = Some(r);
                Ok(result)
            }
            Command::Collision { spec } => spec.run(src, &rev.changes),
            Command::Review { spec } => spec.render(src, &rev.changes),
            cmd => {
                let region = rev
                    .region
                    .as_ref()
                    .ok_or_else(|| bad("select a region first"))?;
                let key = region.key;
                let geom = src.geometry(key, &rev.changes)?;
                if let Command::Rebuild { spec } = cmd {
                    let source = src.clone();
                    let revision = self.revise();
                    return spec.apply(
                        &source,
                        geom,
                        revision.region.as_mut().unwrap(),
                        revision.changes.entry(key).or_default(),
                        &mut revision.selections,
                    );
                }
                if region.free.is_empty() {
                    return Err(bad("no unlocked interior vertices"));
                }
                if let Command::Retopology { faces } = cmd {
                    geom.replace(&region.free, &faces)?;
                    let n = faces.len();
                    self.revise()
                        .changes
                        .entry(key)
                        .or_default()
                        .faces
                        .extend(faces);
                    return Ok(json!({"triangles":n}));
                }
                let world = src.world(key.node)?;
                let mut points: Vec<_> = geom
                    .points
                    .iter()
                    .map(|&p| world.transform_point3(p))
                    .collect();
                let result = match cmd {
                    Command::SetPositions { world_mm } => {
                        if world_mm.is_empty() {
                            return Err(bad(
                                "set_positions requires world_mm indexed by source vertex",
                            ));
                        }
                        for (&id, &point) in &world_mm {
                            if !region.free.contains(&id) {
                                return Err(bad(format!(
                                    "vertex {id} is locked or outside this region"
                                )));
                            }
                            points[id] = point;
                        }
                        json!({"requested":world_mm.len()})
                    }
                    Command::Move { motion, weights } => {
                        motion.apply(
                            &mut points,
                            &region.free,
                            weights,
                            rev,
                            world,
                            &geom.faces,
                        )?;
                        json!({"selected":region.free.len()})
                    }
                    Command::Fit { spec } => {
                        spec.solve(&mut points, &region.free, &geom.removed)?
                    }
                    _ => unreachable!(),
                };
                let inverse = world.inverse();
                let mut local = geom.points.clone();
                let mut changes = BTreeMap::new();
                for &i in &region.free {
                    if points[i] == world.transform_point3(geom.points[i]) {
                        continue;
                    }
                    let q = (inverse.transform_point3(points[i]) / num(1000)) * num(1000);
                    if !q.is_finite() {
                        return Err(bad(format!("invalid result at {i}")));
                    }
                    if q != geom.points[i] {
                        local[i] = q;
                        changes.insert(i, q);
                    }
                }
                for t in &region.thickness {
                    t.check(&local, world)?
                }
                for (id, &f) in geom.faces.iter().enumerate() {
                    if f.iter().any(|i| changes.contains_key(i))
                        && normal(&local, f).dot(normal(&geom.points, f)) <= ZERO
                    {
                        return Err(bad(format!(
                            "triangle {id} collapsed or flipped; reduce displacement"
                        )));
                    }
                }
                if !changes.is_empty() {
                    self.revise()
                        .changes
                        .entry(key)
                        .or_default()
                        .positions
                        .extend(changes);
                }
                Ok(result)
            }
        }
    }
}
fn help() -> Value {
    json!({"usage":"mandrel studio commands.json | MCP studio {commands:[...]} (paths relative to cwd)",
    "commands":operations(),"discovery":{"op":"describe_operation","name":"move"},"single_view":"save or native_save directly. Optional check: mandrel check-alignment contract.json candidate.mgb [report.json]. See mandrel skills",
    "coordinates":"World mm, continuous pixels from top left. Original zero-based node, primitive and vertex indices. Default lock_boundary=true.",
    "camera":{"calibrated":true,"yaw_deg":0,"pitch_deg":0,"roll_deg":0,"target_mm":[0,0,0],"principal_px":[256,256],"lens":{"kind":"ortho","px_per_mm":1}},
    "texture_review":{"reference":"front","adapter":"hardware","directory":"review","truth":{"base_color":"target.png"},"pattern_colors":{"base_color":{"background_rgb":[40,38,30],"ink_rgb":[40,198,205]}}},
    "reverse":[{"op":"redline_reverse","reference":"front","source":"clay","adapter":"hardware","supersample":4,"path":"blue.json","clay":"clay.png"},{"op":"redline_compare","reference":"front","model_lines":"blue.json","limit_px":MID,"report":"diff.json"},{"op":"path_project","id":"trim","reference":"front","line":"trim","key":{"node":0,"primitive":0},"confirmed":true},{"op":"path_material","id":"trim","radius_mm":1,"hardness":MID,"path":"node.json"}],
    "fit_spec":"{views:[{name,camera,size:[w,h],svg,curves:[{id,vertices}],holdout,baseline,overlay,heatmap}],iterations,tolerance_px,rigid:[[a,b]]}. Use 2+ training angles or iterations=0 for comparison.",
    "review_spec":"{keys:[{node,primitive}],camera,size:[w,h],adapter,sheet}. New .png path, optional pose {animation,time_s}, 2x2 clay/mask/depth/ID.",
    "example":[{"op":"open","path":"source.mgb"},{"op":"region","key":{"node":0,"primitive":0},"vertices":[0,1,2],"fixed":[0,2],"lock_boundary":false},{"op":"move","motion":{"kind":"translate","delta_mm":[0,0,(num(1)/num(10))]}},{"op":"diff"},{"op":"save","path":"edited.mgb"}],
    "docs":"docs/STUDIO.md for SVG, calibration, curve reports, clay and constraints. docs/HYBRID.md for original projects: anchors, sweep, loft, lathe, cuts, render, fit."})
}
pub fn operations() -> Vec<&'static str> {
    discovery::NAMES.to_vec()
}
pub fn cli(args: &[String]) -> Result<Value> {
    match args {
        [op, rest @ ..] if op == "verify_artifact" => check_alignment(rest),
        [s] if s == "--help" => Ok(help()),
        [s] => {
            crate::feedback::Feedback::cli_batch(strict_json(&crate::script::read(Path::new(s))?)?)
        }
        _ => Err(bad("mandrel studio commands.json | --help")),
    }
}
pub fn check_alignment(args: &[String]) -> Result<Value> {
    match args {
        [contract, model, rest @ ..] if rest.len() <= 1 => artifact::verify(
            Path::new(contract),
            Path::new(model),
            rest.first().map(Path::new),
        ),
        _ => Err(bad(
            "mandrel check-alignment <contract.json> <asset.mgb|project.json> [report.json]",
        )),
    }
}

// Parse directly into a value while rejecting duplicate fields at any depth.
// serde_json::Value's default last-write-wins behavior is unsafe for a gate.
pub fn strict_json(data: &[u8]) -> Result<Value> {
    crate::integer::input::document::<false>(data).map_err(|e| bad(e.message))
}
