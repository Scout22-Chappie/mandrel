//! Native JSON remains authoritative. The MGB-shaped draw data is evaluated
//! afresh for every parameter change, never saved in place of the project.
use super::*;
use crate::fixed::{MID, ONE, Q, V2, ZERO, q};
#[derive(Clone)]
pub(super) struct Project {
    pub path: PathBuf,
    pub doc: Value,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    pub(super) pointer: String,
    pub(super) value: Value,
}
impl Project {
    pub(super) fn bytes(&self) -> Result<Vec<u8>> {
        crate::storage::project_bytes(self.doc.clone())
    }
    pub fn require_embedded(&self) -> Result<()> {
        fn external(v: &Value) -> bool {
            match v {
                Value::Array(a) => a.iter().any(external),
                Value::Object(m) => m.iter().any(|(k, x)| {
                    matches!(k.as_str(), "path" | "image" | "uri") && x.is_string() || external(x)
                }),
                _ => false,
            }
        }
        if external(&self.doc) {
            return Err(Error::new(
                "precision_unverified",
                "native verification requires self-contained JSON, external dependencies cannot be frozen",
            ));
        }
        Ok(())
    }
    pub fn evaluate(&self) -> Result<(glb::Source, Value)> {
        let scene = crate::scene::Scene::incremental(
            crate::script::expand(&self.path, self.bytes()?)?,
            &self.path,
        )?;
        if scene.rig.is_some() || scene.motion.is_some() {
            return Err(bad(
                "native static editing needs unposed parts, retain rig in original project",
            ));
        }
        if scene.parts.is_empty() {
            return Err(bad("empty native scene"));
        }
        let mut source = blockout::Builder::new(None, crate::storage::Encoding::Mgb)?;
        for part in &scene.parts {
            let points: Vec<_> = part.mesh.positions.iter().map(|p| *p * q(1000)).collect();
            let faces: Vec<_> = part
                .mesh
                .triangles
                .iter()
                .map(|t| t.indices.map(|i| i as usize))
                .collect();
            source.add(&part.id, &points, &faces)?;
        }
        let src = source.finish()?;
        let mut doc = src.doc.clone();
        for (i, part) in scene.parts.iter().enumerate() {
            doc["nodes"][i]["matrix"] = json!(part.world.columns())
        }
        Ok((src.with_doc(&doc)?, scene.report()))
    }
}
impl Revision {
    pub(super) fn project(&self) -> Result<Project> {
        let mut project = self
            .native
            .as_deref()
            .ok_or_else(|| bad("native_open required"))?
            .clone();
        let src = self.src()?;
        for &key in self.changes.keys() {
            let old = src.geometry(key, &Changes::new())?;
            let g = src.geometry(key, &self.changes)?;
            let mut offsets = vec![];
            let mut added = vec![];
            let mut remap = BTreeMap::new();
            for (i, &p) in g.points.iter().enumerate() {
                if i >= old.points.len() {
                    added.push(p / q(1000))
                }
                if g.removed.contains(&i) {
                    continue;
                }
                if let Some(prev) = old.points.get(i)
                    && p != *prev
                {
                    offsets.push((i, (p - *prev) / q(1000)))
                }
                remap.insert(i, remap.len() as u32);
            }
            let triangles = (old.faces != g.faces).then(|| {
                g.faces
                    .iter()
                    .map(|f| f.map(|i| remap[&i]))
                    .collect::<Vec<_>>()
            });
            if triangles.is_none() && offsets.is_empty() {
                continue;
            }
            let op = json!({"type":"indexed_patch","part_id":src.doc["nodes"][key.node]["name"],"topology":crate::edit::topology_id(old.faces.iter().map(|f|f.map(|i|i as u32))),"offsets_m":offsets,"added_m":added,"removed":g.removed,"triangles":triangles,"disabled":false});
            project
                .doc
                .as_object_mut()
                .ok_or_else(|| bad("native document"))?
                .entry("ops")
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .ok_or_else(|| bad("native ops must be an array"))?
                .push(op)
        }
        Ok(project)
    }
}
impl Session {
    pub(super) fn finish_native(
        &self,
        path: PathBuf,
        bake: Option<crate::cli::Adapter>,
        check: bool,
        profile: Option<Box<crate::quality_profile::Profile>>,
        require: bool,
        without: bool,
    ) -> Result<Value> {
        use crate::cli::Command;
        let p = self.current.project()?;
        let data = p.bytes()?;
        let evaluate = || {
            crate::scene::Scene::from_source(
                crate::script::expand(&p.path, data.clone())?,
                &p.path,
                &Default::default(),
            )
        };
        let scene = evaluate()?;
        let fingerprint = scene.fingerprint;
        let fresh = || {
            let s = evaluate()?;
            if s.fingerprint != fingerprint {
                return Err(Error::new(
                    "changed_dependency",
                    "inputs changed during native finish",
                ));
            }
            Ok(s)
        };
        if (require || bake.is_some()) && scene.bake.is_none() {
            return Err(Error::new(
                "textures_required",
                "configure bake before requesting embedded textures",
            ));
        }
        let dir = scene.maps_path(&p.path);
        if require && bake.is_none() && !dir.try_exists().map_err(|e| Error::file(&dir, e))? {
            return Err(Error::new(
                "textures_required",
                "missing maps; request bake with an explicit adapter",
            ));
        }
        let mut steps = vec![];
        if let Some(adapter) = bake {
            steps.push(json!({"op":"bake","adapter":adapter,"result":crate::execute(fresh()?,p.path.clone(),Command::Bake(adapter),false)?}));
        }
        if check {
            let cmd = Command::Check {
                geometry_only: false,
                profile,
                adapter: None,
            };
            if crate::legacy_check(&cmd) {
                crate::quality_gate::raw_cages(
                    p.doc.as_object().ok_or_else(|| bad("expected project"))?,
                )?;
            }
            let result = crate::execute(fresh()?, p.path.clone(), cmd, false)?;
            steps.push(json!({"op":"check","result":result}));
        }
        let mut result = if require {
            let scene = fresh()?;
            let maps = crate::maps::Maps::load(&scene, &dir)?;
            let mut r = crate::export::export(&scene, &path, Some(&maps))?;
            r["textures"] = json!("baked");
            r["verified"] = json!(false);
            r
        } else {
            crate::execute(
                scene,
                p.path,
                Command::Export(path.clone(), without, None, Default::default()),
                false,
            )?
        };
        steps.push(json!({"op":"export","path":path,"without_maps":without}));
        result["quality_status"] = json!(if check { "pass" } else { "not_checked" });
        result["expanded"] = Value::Array(steps);
        Ok(result)
    }
    pub(super) fn native_open(&mut self, path: PathBuf) -> Result<Value> {
        if !self.staged.is_empty() {
            return Err(bad("commit staged outputs before native_open"));
        }
        let project = Project {
            doc: crate::storage::project_input(strict_json(&crate::script::read(&path)?)?)?,
            path,
        };
        let (source, report) = project.evaluate()?;
        let result = json!({"catalog":source.info(),"scene":report});
        self.current = Arc::new(Revision {
            native: Some(Arc::new(project)),
            source: Some(Arc::new(source)),
            ..Default::default()
        });
        self.history.clear();
        self.log.clear();
        self.marks.clear();
        self.future.clear();
        Ok(result)
    }
    pub(super) fn native_edit(&mut self, changes: Vec<Change>) -> Result<Value> {
        let mut p = self.current.project()?;
        if changes.is_empty() {
            return Err(bad("empty native edit"));
        }
        let mut diff = vec![];
        for change in changes {
            if change.pointer.is_empty() {
                return Err(bad("specify a parameter pointer"));
            }
            let slot = p
                .doc
                .pointer_mut(&change.pointer)
                .ok_or_else(|| bad(format!("unknown native field {}", change.pointer)))?;
            diff.push(json!({"pointer":change.pointer,"before":slot,"after":change.value}));
            *slot = change.value;
        }
        let (src, report) = p.evaluate()?;
        let old = self.current.src()?;
        let keys = blockout::keys(&src)?;
        let mut invalidate = blockout::keys(old)? != keys;
        if !invalidate {
            for key in keys {
                if old.doc["nodes"][key.node]["name"] != src.doc["nodes"][key.node]["name"]
                    || old.geometry(key, &self.current.changes)?.faces
                        != src.geometry(key, &Changes::new())?.faces
                {
                    invalidate = true;
                    break;
                }
            }
        }
        let rev = self.revise();
        if invalidate {
            if rev.view.frozen.is_some() || !rev.view.constraints.is_empty() {
                return Err(Error::new(
                    "binding_invalid",
                    "topology change conflicts with frozen bindings or constraints",
                ));
            }
            rev.view.bindings.clear();
            rev.selections.clear();
            rev.region = None;
        }
        rev.changes.clear();
        rev.source = Some(Arc::new(src));
        rev.native = Some(Arc::new(p));
        if let Some(task) = &rev.view.frozen {
            task.protect(rev)?
        }
        Ok(json!({"changes":diff,"scene":report,"rebind_required":invalidate}))
    }
    pub(super) fn native_save(&mut self, path: PathBuf) -> Result<Value> {
        let p = self.current.project()?;
        if path.extension().is_none_or(|x| x != "json")
            || std::path::absolute(&path).map_err(bad)?.parent()
                != std::path::absolute(&p.path).map_err(bad)?.parent()
        {
            return Err(bad(
                "save native JSON beside its input to preserve dependencies",
            ));
        }
        let (src, report) = p.evaluate()?;
        let result = json!({"path":path,"verified":false,"scene":report,"catalog":src.info()});
        self.stage(path, p.bytes()?)?;
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variable {
    pointer: String,
    range: [Q; 2],
    probe: Q,
}
impl Revision {
    fn residual(&self) -> Result<Vec<V2>> {
        let camera = self.view.camera()?.projection()?;
        let mut out = vec![];
        for (id, line) in self.view.lines.iter().filter(|(_, l)| l.required) {
            let b = self
                .view
                .bindings
                .get(id)
                .ok_or_else(|| Error::new("binding_invalid", id))?;
            if b.vertices.len() != line.points_px.len() {
                return Err(Error::new(
                    "binding_invalid",
                    "parameter solve requires matched stations",
                ));
            }
            let s = self.src()?;
            let world = s.world(b.key.node)?;
            let g = s.geometry(b.key, &self.changes)?;
            for (&i, &p) in b.vertices.iter().zip(&line.points_px) {
                out.push(camera.project(world.transform_point3(g.points[i]))?.0 - p)
            }
        }
        Ok(out)
    }
}
impl Session {
    pub(super) fn align_parameters(
        &mut self,
        spec: &alignment::Spec,
        rounds: usize,
        step: bool,
        cap: Q,
        adapter: crate::cli::Adapter,
    ) -> Result<Value> {
        use alignment::{measure, render};
        let mut vars = spec.parameters.iter().collect::<Vec<_>>();
        vars.sort_by_key(|v| &v.pointer);
        let timer = std::time::Instant::now();
        let mut best = self.clone();
        let mut score = measure(&self.current, 4096, None, None)?;
        let initial = score.clone();
        let mut iterations = vec![];
        let mut names = BTreeSet::new();
        for v in &vars {
            if !names.insert(&v.pointer)
                || v.probe <= ZERO
                || v.range[0] >= v.range[1]
                || !(v.pointer.starts_with("/parts/")
                    || v.pointer.starts_with("/parameters/")
                    || v.pointer.starts_with("/templates/")
                    || v.pointer.starts_with("/instances/"))
            {
                return Err(bad(
                    "need unique shape/assembly parameters with a positive probe and range",
                ));
            }
        }
        let mut stalled = vec![];
        for round in 0..rounds {
            if spec.done(&score) {
                break;
            }
            let metric = |v: &Value| serde_json::from_value::<Q>(v.clone()).map_err(bad);
            let before = metric(&score["max_upper_px"])?;
            let mut trial = best.clone();
            let mut steps = vec![];
            let mut rejected = vec![];
            let first = best.current.residual()?;
            let current = best.current.project()?;
            let hard = best.current.equality_coordinates()?;
            let n = vars.len();
            // The fixed solver owns columns, the equality basis and change-of-basis matrix.
            let fixed_bytes = std::mem::size_of::<crate::fixed::Q>() as u128;
            let bytes = n as u128
                * ((2 * first.len() + 2 * n) as u128 * fixed_bytes
                    + (2 * first.len() + hard.len()) as u128
                        * std::mem::size_of_val(&before) as u128);
            if bytes > 256 * 1024 * 1024 || n > 512 {
                return Err(Error::new(
                    "alignment_budget_exhausted",
                    "dense parameter Jacobian exceeds 256 MiB or 512 variables",
                )
                .details(json!({"bytes":bytes,"variables":n,"iterations":iterations})));
            }
            let residual = first.iter().flat_map(|v| v.to_array()).collect::<Vec<_>>();
            let mut derivatives = vec![];
            let mut equality = vec![];
            let mut values = vec![];
            let mut scales = vec![];
            for v in &vars {
                spec.check_budget(&best.current, timer, 0, &iterations)?;
                let x = current
                    .doc
                    .pointer(&v.pointer)
                    .and_then(|v| serde_json::from_value::<Q>(v.clone()).ok())
                    .ok_or_else(|| bad(format!("expected scalar {}", v.pointer)))?;
                let range = v.range[0]..=v.range[1];
                let scale = v.range[1] - v.range[0];
                if !range.contains(&x) || !scale.is_finite() {
                    return Err(bad(format!("invalid range for {}", v.pointer)));
                }
                let probe = if range.contains(&(x + v.probe)) {
                    x + v.probe
                } else {
                    x - v.probe
                };
                if !range.contains(&probe) || probe == x {
                    return Err(bad(format!(
                        "unrepresentable or out of range probe {}",
                        v.pointer
                    )));
                }
                let mut perturbed = best.clone();
                perturbed.native_edit(vec![Change {
                    pointer: v.pointer.clone(),
                    value: json!(probe),
                }])?;
                let factor = scale / (probe - x);
                let col = perturbed
                    .current
                    .residual()?
                    .iter()
                    .zip(&first)
                    .flat_map(|(p, q)| ((*p - *q) * factor).to_array())
                    .collect::<Vec<_>>();
                let eq = perturbed
                    .current
                    .equality_coordinates()?
                    .iter()
                    .zip(&hard)
                    .map(|(y, z)| (*y - *z) * factor)
                    .collect::<Vec<_>>();
                if col.iter().all(|a| *a == ZERO) {
                    rejected.push(json!({"unobservable":v.pointer}));
                }
                derivatives.push(col);
                equality.push(eq);
                values.push(x);
                scales.push(scale);
            }
            let solution = joint::solve(derivatives, &equality, &residual)?;
            if solution.rank == 0 && score["status"] != "pass" {
                return Err(Error::new("constraint_conflict","no observable parameter direction satisfies linearized constraints")
                 .details(json!({"constraints":best.current.view.constraints.keys().collect::<Vec<_>>(),"variables":names,"rejected":rejected,"iterations":iterations,"best_draft":score})));
            }
            let delta = solution
                .delta
                .iter()
                .zip(scales)
                .map(|(d, s)| *d * s)
                .collect::<Vec<_>>();
            let mut fraction = ONE;
            for ((v, &x), &d) in vars.iter().zip(&values).zip(&delta) {
                if d > ZERO {
                    fraction = fraction.min(feasible_step(v.range[1] - x, d));
                }
                if d < ZERO {
                    fraction = fraction.min(feasible_step(x - v.range[0], -d));
                }
            }
            for _ in 0..16 {
                spec.check_budget(&best.current, timer, 0, &iterations)?;
                let mut changes = vec![];
                let mut trace = vec![];
                for ((v, &x), &d) in vars.iter().zip(&values).zip(&delta) {
                    let y = x + fraction * d;
                    if y != x {
                        if !(v.range[0]..=v.range[1]).contains(&y) {
                            return Err(bad(format!("joint step outside {}", v.pointer)));
                        }
                        changes.push(Change {
                            pointer: v.pointer.clone(),
                            value: json!(y),
                        });
                        trace.push(json!({"pointer":v.pointer,"from":x,"to":y}));
                    }
                }
                if changes.is_empty() {
                    break;
                }
                let mut candidate = best.clone();
                let evaluated = candidate
                    .native_edit(changes)
                    .and_then(|_| measure(&candidate.current, 4096, None, None));
                let next = match evaluated {
                    Ok(v) => v,
                    Err(e)
                        if matches!(
                            e.code,
                            "constraint_conflict" | "binding_invalid" | "invalid_studio"
                        ) =>
                    {
                        rejected.push(json!({"fraction":fraction,"error":e}));
                        fraction *= MID;
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let max_step = first
                    .iter()
                    .zip(candidate.current.residual()?)
                    .map(|(x, y)| x.distance(y))
                    .fold(ZERO, Q::max);
                let improves = if score["status"] == "pass" {
                    spec.improves(&score, &next)
                } else {
                    metric(&next["max_upper_px"])? < metric(&score["max_upper_px"])?
                        || next["max_upper_px"] == score["max_upper_px"]
                            && metric(&next["rms_px"])? < metric(&score["rms_px"])?
                };
                if max_step <= cap
                    && improves
                    && alignment::preserves_passes(&score, &next)
                    && ["missing", "extra", "violations"]
                        .iter()
                        .all(|&k| next[k].as_array().unwrap().is_empty())
                {
                    let frame = render(&candidate.current, adapter, None, 1)?;
                    for row in &mut trace {
                        row["observed_step_px"] = json!(max_step);
                    }
                    trace[0]["render"] = frame;
                    steps = trace;
                    score = next;
                    trial = candidate;
                    break;
                }
                rejected.push(json!({"fraction":fraction,"max_step_px":max_step,"after_px":next["max_upper_px"]}));
                fraction *= if max_step > cap {
                    (q(999) / q(1000)) * cap / max_step
                } else {
                    MID
                };
            }
            if steps.is_empty() {
                if score["status"] == "pass" {
                    stalled = rejected;
                    break;
                }
                return Err(Error::new(
                    "alignment_stalled",
                    "native parameters cannot improve locked target",
                )
                .details(json!({"best_draft":score,"iterations":iterations,"rejected":rejected})));
            }
            best = trial;
            let revision = artifact::hash(&best.current.project()?.bytes()?);
            iterations.push(json!({"round":round+1,"before_px":before,"after_px":score["max_upper_px"],"method":"native_parameters","joint_rank":solution.rank,"constrained_rank":solution.constrained,"predicted_rms_px":solution.predicted_rms,"fraction":fraction,"changes":steps,"rejected":rejected,"revision":revision,"constraints":score["constraints"]}));
        }
        let result = spec.summary(initial, &score, &iterations, rounds, stalled);
        if rounds > 0 && !step && score["status"] != "pass" {
            return Err(
                Error::new("alignment_budget_exhausted", "parameter solve exhausted")
                    .details(result),
            );
        }
        if !iterations.is_empty() {
            self.revise();
            self.current = best.current
        }
        Ok(result)
    }
}

// Largest fraction up to one that respects the bound after applying the
// rounded product. Division alone rounds to nearest and can overshoot.
fn feasible_step(room: Q, size: Q) -> Q {
    debug_assert!(room >= ZERO && size > ZERO);
    if room >= size {
        return ONE;
    }
    let f = room / size;
    if f * size > room { f.next_down() } else { f }
}

#[test]
fn line_search_respects_exact_bounds() {
    for n in 1..64 {
        for k in 0..=n {
            let room = q(k) / q(7);
            let size = q(n) / q(7);
            let f = feasible_step(room, size);
            assert!((ZERO..=ONE).contains(&f));
            assert!(f * size <= room);
            assert!((room - f * size) <= Q::ULP * (size + ONE));
        }
    }
}
