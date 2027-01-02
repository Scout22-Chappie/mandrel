//! A report is the last, no-clobber commit marker. Neither MGB metadata nor
//! cached results grant acceptance. Recompute from the caller's original task.
use super::*;
use alignment::{Contract, measure, render};
use std::{fs, process::Command as Process};
pub(super) fn hash(data: &[u8]) -> String {
    format!("{:016x}", crate::material::fingerprint(data))
}
fn mismatch(msg: impl Into<String>) -> Error {
    Error::new("post_save_mismatch", msg)
}
fn evidence_difference(a: &Value, b: &Value) -> String {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let key = x
                .keys()
                .chain(y.keys())
                .find(|k| x.get(*k) != y.get(*k))
                .expect("distinct evidence");
            match (x.get(key), y.get(key)) {
                (Some(l), Some(r)) => format!("/{key}{}", evidence_difference(l, r)),
                _ => format!("/{key} missing in one record"),
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            let i = x
                .iter()
                .zip(y)
                .position(|(l, r)| l != r)
                .expect("distinct evidence");
            format!("/{i}{}", evidence_difference(&x[i], &y[i]))
        }
        (Value::Array(x), Value::Array(y)) => format!(" record count {} vs {}", x.len(), y.len()),
        _ => format!(" candidate {a}, reload {b}"),
    }
}
fn check_image(task: &Contract) -> Result<()> {
    let expected = task.view.reference()?;
    let actual = alignment::Reference::open(expected.id.clone(), expected.image.clone())?;
    if json!(expected) != json!(actual) {
        return Err(mismatch("reference content or dimensions changed"));
    }
    Ok(())
}
// Independent sufficient certificate for prisms. Recover both cap projections
// directly from XYZ, check every cap edge, wall and paired station. A uniform
// bound at ordered endpoints bounds the complete linear correspondence.
fn prism(rev: &Revision) -> Result<Value> {
    let src = rev.src()?;
    let v = &rev.view;
    let cam = v.camera()?;
    let c = cam.projection()?;
    let task = v.contract()?;
    let uncertain = |s: &str| Error::new("precision_unverified", s);
    if c.right != V3::X || c.down != -V3::Y || c.back != V3::Z || !cam.calibrated {
        return Err(uncertain(
            "independent solid proof requires calibrated axis-aligned front view",
        ));
    }
    let doc = &src.doc;
    if [
        "animations",
        "skins",
        "extensionsUsed",
        "extensionsRequired",
    ]
    .iter()
    .any(|k| doc.get(k).is_some() && !(task.pose.is_some() && matches!(*k, "skins" | "animations")))
        || doc["buffers"].as_array().is_none_or(|a| a.len() != 1)
        || !doc["buffers"][0]["uri"].is_null()
        || doc["scenes"].as_array().is_none_or(|a| a.len() != 1)
    {
        return Err(uncertain(
            "need self-contained static scene without extensions",
        ));
    }
    let mut maximum = num(0);
    let mut sections = vec![];
    for &key in &task.keys {
        let node = &doc["nodes"][key.node];
        let mesh = node["mesh"].as_u64().ok_or_else(|| bad("invalid mesh"))? as usize;
        let prim = &doc["meshes"][mesh]["primitives"][key.primitive];
        if task.pose.is_none() && (!prim["targets"].is_null() || !node["skin"].is_null())
            || !prim["extensions"].is_null()
            || !node["extensions"].is_null()
        {
            return Err(uncertain("unsupported deformation or extension"));
        }
        let mut g = src.geometry(key, &rev.changes)?;
        let world = src.world(key.node)?;
        let mut projection = num(0);
        for p in &mut g.points {
            let local = *p;
            *p = world.transform_point3(local);
            let scale = if c.perspective {
                c.focal / (c.origin.z - p.z)
            } else {
                c.focal
            };
            let px = c.principal + V2::new(p.x - c.origin.x, c.origin.y - p.y) * scale;
            projection = projection.max(subpixel::projection_error(&c, world, local, px)?);
        }
        let mut front = BTreeSet::new();
        let mut back = BTreeSet::new();
        let mut walls = BTreeSet::new();
        let mut area = ZERO;
        let mut outer = 0;
        let mut prior = None;
        for (id, l) in v.lines.iter().filter(|(_, l)| l.required) {
            let b = &v.bindings[id];
            if b.key != key {
                continue;
            }
            if !l.closed {
                if node["name"] != l.part || !b.back.is_empty() {
                    return Err(mismatch("inconsistent structure line"));
                }
                let mut actual = vec![];
                for &i in &b.vertices {
                    let a = g.points[i];
                    let scale = if c.perspective {
                        c.focal / (c.origin.z - a.z)
                    } else {
                        c.focal
                    };
                    let px = c.principal + V2::new(a.x - c.origin.x, c.origin.y - a.y) * scale;
                    actual.push(px);
                }
                let d = certificate::ordered(&l.points_px, &actual)?;
                maximum = maximum.max(((d + l.approximation_px).next_up() + projection).next_up());
                continue;
            }
            if b.back.len() != b.vertices.len() {
                return Err(uncertain("require paired, ordered polygonal prism rings"));
            }
            if node["name"] != l.part {
                return Err(mismatch(format!("part identity mismatch: {id}")));
            }
            let h = b
                .thickness_mm
                .ok_or_else(|| uncertain("missing thickness prior"))?;
            if h <= ZERO || prior.is_some_and(|p| p != (h, b.center_mm)) {
                return Err(mismatch("inconsistent thickness or section depth"));
            }
            prior = Some((h, b.center_mm));
            let mut ring = vec![];
            let mut projected = vec![];
            for (i, &j) in b.vertices.iter().enumerate() {
                let k = b.back[i];
                if !front.insert(j) || !back.insert(k) {
                    return Err(mismatch("multiply bound prism vertex"));
                }
                let a = g.points[j];
                let d = g.points[k];
                let center = cam.target_mm.z - b.center_mm;
                let tol = h * (num(1) / num(100000u128));
                if (a.z - center - h / TWO).abs() > tol
                    || (d.z - center + h / TWO).abs() > tol
                    || a.truncate() != d.truncate()
                {
                    return Err(mismatch(format!(
                        "{id} station {i} violates depth or thickness prior"
                    )));
                }
                let scale = if c.perspective {
                    c.focal / (c.origin.z - a.z)
                } else {
                    c.focal
                };
                let pixel = V2::new(
                    c.principal.x + (a.x - c.origin.x) * scale,
                    c.principal.y - (a.y - c.origin.y) * scale,
                );
                projected.push(pixel);
                ring.push(a.truncate());
                let next = (i + 1) % b.vertices.len();
                walls.insert([j, b.vertices[next], k, b.back[next]]);
            }
            let mut target = l.points_px.clone();
            projected.push(projected[0]);
            target.push(target[0]);
            let bound = if projected.len() == target.len() {
                projected
                    .iter()
                    .zip(&target)
                    .map(|(&a, &b)| subpixel::anchor(a, b)[1])
                    .fold(ZERO, Q::max)
            } else {
                certificate::ordered(&target, &projected)?
            };
            maximum = maximum.max(((bound + l.approximation_px).next_up() + projection).next_up());
            let sign = if l.role == "outer" {
                outer += 1;
                ONE
            } else {
                -ONE
            };
            area += sign * redline::area(&ring).abs();
        }
        let (h, _) = prior.ok_or_else(|| mismatch("unregistered mesh"))?;
        for cap in [&front, &back] {
            let z = g.points[*cap.first().unwrap()].z;
            if cap.iter().any(|&i| g.points[i].z != z) {
                return Err(uncertain("nonplanar prism cap"));
            }
        }
        if c.perspective {
            // A perspective proof needs every wall to recede behind the
            // visible front cap. A positive facing wall changes the contour.
            for &f in &g.faces {
                if f.iter().any(|i| front.contains(i))
                    && f.iter().any(|i| back.contains(i))
                    && normal(&g.points, f).dot(c.origin - g.points[f[0]]) >= ZERO
                {
                    return Err(uncertain("visible side wall in perspective proof"));
                }
            }
        }
        if outer != 1
            || !front.is_disjoint(&back)
            || front.len() + back.len() != g.points.len()
            || !g.removed.is_empty()
        {
            return Err(mismatch("unregistered geometry or missing ring"));
        }
        let mut sides = BTreeMap::new();
        let mut cap = [ZERO; 2];
        for &f in &g.faces {
            let n = normal(&g.points, f);
            if f.iter().all(|i| front.contains(i)) && n.z > ZERO {
                cap[0] += n.z / TWO
            } else if f.iter().all(|i| back.contains(i)) && n.z < ZERO {
                cap[1] -= n.z / TWO
            } else if let Some(w) = walls.iter().find(|w| f.iter().all(|i| w.contains(i))) {
                *sides.entry(w).or_insert(0) += 1;
            } else {
                return Err(mismatch("unauthorized face or flipped cap"));
            }
        }
        if sides.len() != walls.len()
            || sides.values().any(|n| *n != 2)
            || area <= ZERO
            || cap
                .iter()
                .any(|&a| (a - area).abs() > area * (num(1) / num(1000000000u128)))
        {
            return Err(mismatch("wall or section area mismatch"));
        }
        let volume = blockout::solid(&g)?;
        let expected = area * h;
        if (expected - volume).abs() > expected * crate::fixed::q(3) / crate::fixed::q(100000) {
            return Err(mismatch("volume inconsistent with thickness"));
        }
        sections.push(json!({"key":key,"area_mm2":area,"volume_mm3":volume,"thickness_mm":h,"wall_count":walls.len()}))
    }
    if maximum > task.limit_px {
        return Err(uncertain("ordered endpoint proof exceeds limit"));
    }
    Ok(json!({"sections":sections,"paired_max_px":maximum}))
}
pub(super) fn candidate(rev: &Revision) -> Result<Value> {
    let task = rev.view.contract()?;
    check_image(task)?;
    let blockers = scope::blockers(rev, task.pose.is_some());
    if !blockers.is_empty() {
        return Err(
            Error::new("precision_unverified", "unsupported certification scope")
                .details(json!({"blockers":blockers})),
        );
    }
    let assessed = rev.assessment()?;
    let original = rev;
    let rev = assessed.as_ref();
    let mut r = measure(rev, 4096, None, None)?;
    if r["status"] != "pass" {
        return Err(Error::new("precision_unverified", "global geometry gate failed").details(r));
    }
    if task.view.solids.is_empty() {
        r["prism"] = prism(rev)?
    } else {
        r["registered"] = certificate::registered(rev, &r)?
    }
    r["render"] = render(rev, task.adapter, None, 1)?;
    r["alignment_status"] = json!("candidate");
    r["implementation_status"] = json!("partial");
    r["independent_review"] = json!("pending");
    r["task"] = json!(hash(&serde_json::to_vec_pretty(task).map_err(bad)?));
    r["model"] = json!(hash(&artifact_bytes(original)?));
    r["format"] = json!(if rev.native.is_some() {
        "native_json"
    } else {
        rev.src()?.encoding.extension()
    });
    Ok(r)
}
// An adaptive station may only subdivide an original arc. Recover its order
// from the active cap boundary, retaining every old ID and both end caps.
fn recover_stations(rev: &mut Revision) -> Result<()> {
    let src = rev.source.as_deref().unwrap();
    for (id, b) in &mut rev.view.bindings {
        let l = rev
            .view
            .lines
            .get(id)
            .ok_or_else(|| mismatch("orphan binding"))?;
        if !l.required || !l.closed || b.vertices.len() >= l.points_px.len() {
            continue;
        }
        let g = src.geometry(b.key, &rev.changes)?;
        let world = src.world(b.key.node)?;
        let p = g
            .points
            .iter()
            .map(|&q| world.transform_point3(q))
            .collect::<Vec<_>>();
        for chain in [&mut b.vertices, &mut b.back] {
            if chain.len() < 3 || chain.iter().any(|&i| i >= p.len()) {
                return Err(mismatch("invalid cap binding"));
            }
            let z = p[chain[0]].z;
            let mut arcs = BTreeSet::new();
            for &f in g.faces.iter().filter(|f| f.iter().all(|&i| p[i].z == z)) {
                for (a, d) in edges(f) {
                    if !arcs.remove(&(d, a)) {
                        arcs.insert((a, d));
                    }
                }
            }
            let next: BTreeMap<_, _> = arcs.iter().copied().collect();
            if next.len() != arcs.len() {
                return Err(mismatch("branched cap"));
            }
            let mut ids = vec![chain[0]];
            loop {
                let j = *next
                    .get(ids.last().unwrap())
                    .ok_or_else(|| mismatch("broken cap"))?;
                if j == ids[0] {
                    break;
                }
                if ids.len() >= l.points_px.len() {
                    return Err(mismatch("unexpected station count"));
                }
                ids.push(j);
            }
            if ids.len() < chain.len() {
                return Err(mismatch("missing station"));
            }
            let same = |ids: &[usize]| ids.iter().filter(|x| chain.contains(x)).eq(chain.iter());
            if !same(&ids) {
                ids[1..].reverse()
            }
            if !same(&ids) {
                return Err(mismatch("original station order changed"));
            }
            *chain = ids;
        }
    }
    Ok(())
}
fn artifact_bytes(rev: &Revision) -> Result<Vec<u8>> {
    if rev.native.is_some() {
        return rev.project()?.bytes();
    }
    Ok(rev.src()?.encode(&rev.changes)?.0)
}
pub(super) fn verify(contract: &Path, model: &Path, report: Option<&Path>) -> Result<Value> {
    let data = crate::script::read(contract)?;
    let task: Contract = serde_json::from_slice(&data).map_err(bad)?;
    let bytes = crate::script::read(model)?;
    // Reject a mispaired proof at the file boundary, even when the foreign
    // model could not be parsed as the frozen solid. Agreement never grants
    // acceptance: rebuild the task and reproduce the entire proof below.
    let prior = report
        .map(|p| strict_json(&crate::script::read(p)?))
        .transpose()?;
    if let Some(old) = &prior {
        let observed = hash(&bytes);
        let frozen = hash(&data);
        for section in ["before_save", "reload"] {
            if old[section]["model"] != observed || old[section]["task"] != frozen {
                return Err(mismatch("report paired with different model or contract bytes").details(json!({"section":section,"observed_model":observed,"observed_task":frozen,"reported_model":old[section]["model"],"reported_task":old[section]["task"]})));
            }
        }
    }
    let (source, native) = if model.extension().is_some_and(|x| x == "json") {
        let project = native::Project {
            path: model.to_path_buf(),
            doc: crate::storage::project_input(strict_json(&bytes)?)?,
        };
        project.require_embedded()?;
        if project.bytes()? != bytes {
            return Err(mismatch("expected canonical native JSON"));
        }
        (project.evaluate()?.0, Some(Arc::new(project)))
    } else {
        (glb::Source::decode(bytes)?, None)
    };
    let mut rev = Revision {
        native,
        source: Some(Arc::new(source)),
        view: task.view.clone(),
        ..Default::default()
    };
    if task.view.solids.is_empty() {
        recover_stations(&mut rev)?;
    }
    let mut rebuilt = rev.make_contract(
        task.scope.clone(),
        task.limit_px,
        task.adapter,
        task.pose.clone(),
    )?;
    rebuilt.view.bindings.clone_from(&task.view.bindings);
    rebuilt.protection.clone_from(&task.protection);
    if serde_json::to_vec_pretty(&rebuilt).map_err(bad)? != data {
        return Err(mismatch(
            "noncanonical contract, scene, policy or version changed",
        ));
    }
    rev.view.frozen = Some(Arc::new(task));
    let r = candidate(&rev)?;
    if let Some(old) = prior {
        let loaded = old["loaded_from"]
            .as_str()
            .ok_or_else(|| mismatch("missing reload path"))?;
        if old != envelope(contract, model, Path::new(loaded), &r, &r) {
            return Err(mismatch("report does not describe recomputed candidate"));
        }
    }
    Ok(r)
}
fn envelope(contract: &Path, path: &Path, file: &Path, before: &Value, after: &Value) -> Value {
    json!({"version":env!("CARGO_PKG_VERSION"),"status":"pass","implementation_status":"partial","independent_review":"pending","image_edge_status":after["image_edge_status"],"model_to_image":after["model_to_image"],"alignment_status":"verified","verified":true,"quality_status":"not_checked","reload_status":"pass","redline_to_image":after["redline_to_image"],"path":path,"contract":contract,"loaded_from":file,"before_save":before,"reload":after,"scope":if after.get("pose").is_some(){"continuous geometric projection and D3D11 samples at declared pose only"}else{"continuous geometric projection and D3D11 sample consistency only"}})
}
pub(super) fn child(contract: &Path, model: &Path, report: Option<&Path>) -> Result<Value> {
    let mut cmd = Process::new(std::env::current_exe().map_err(bad)?);
    cmd.args(["studio", "verify_artifact"])
        .arg(contract)
        .arg(model);
    if let Some(path) = report {
        cmd.arg(path);
    }
    let out = cmd.output().map_err(bad)?;
    if !out.status.success() {
        return Err(mismatch(String::from_utf8_lossy(&out.stderr)));
    }
    serde_json::from_slice(&out.stdout).map_err(bad)
}
struct Stage(PathBuf);
impl Stage {
    fn new(path: &Path) -> Result<Self> {
        let parent = path.parent().ok_or_else(|| bad("expected output path"))?;
        let dir = parent.join(format!(
            ".mandrel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(bad)?
                .as_nanos()
        ));
        fs::create_dir(&dir).map_err(|e| Error::file(&dir, e))?;
        Ok(Self(dir))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("staging cleanup {}: {e}", self.0.display())
        }
    }
}
impl Session {
    pub(super) fn stage(&mut self, path: PathBuf, data: Vec<u8>) -> Result<()> {
        if path.try_exists().map_err(bad)? || self.staged.contains_key(&path) {
            return Err(Error::file(&path, "output already exists"));
        }
        self.staged.insert(path, data);
        Ok(())
    }
    pub(super) fn flush(&mut self) -> Result<()> {
        self.commit(None)
    }
    fn commit(&mut self, last: Option<PathBuf>) -> Result<()> {
        let mut staged: Vec<_> = std::mem::take(&mut self.staged).into_iter().collect();
        staged.sort_by_key(|(p, _)| Some(p) == last.as_ref());
        let mut pending = vec![];
        for (path, data) in staged {
            let dir = Stage::new(&path)?;
            let file = dir.0.join("pending");
            output(&file, &data)?;
            pending.push((dir, file, path))
        }
        for (i, (_, file, path)) in pending.iter().enumerate() {
            if let Err(e) = fs::hard_link(file, path) {
                for (_, _, written) in &pending[..i] {
                    fs::remove_file(written).map_err(|e| Error::file(written, e))?
                }
                return Err(Error::file(path, e));
            }
        }
        Ok(())
    }
    pub(super) fn publish(
        &mut self,
        contract: PathBuf,
        path: PathBuf,
        report: PathBuf,
    ) -> Result<Value> {
        let ext = if self.current.native.is_some() {
            "json"
        } else {
            self.current.src()?.encoding.extension()
        };
        if path.extension().is_none_or(|x| x != ext)
            || report.extension().is_none_or(|x| x != "json")
        {
            return Err(bad(format!("expected .{ext} model and .json report")));
        }
        let rev = &self.current;
        let task = rev.view.contract()?;
        let data = if let Some(bytes) = self.staged.get(&contract) {
            bytes.clone()
        } else {
            crate::script::read(&contract)?
        };
        if data != serde_json::to_vec_pretty(task).map_err(bad)? {
            return Err(mismatch("frozen contract replaced"));
        }
        let before = candidate(rev)?;
        let bytes = artifact_bytes(rev)?;
        let dir = Stage::new(&path)?;
        let file = dir.0.join(format!("candidate.{ext}"));
        let spec = dir.0.join("contract.json");
        output(&file, &bytes)?;
        output(&spec, &data)?;
        let after = child(&spec, &file, None)?;
        if before != after {
            return Err(mismatch(format!(
                "reloaded evidence differs from candidate at {}",
                evidence_difference(&before, &after)
            )));
        }
        if crate::script::read(&file)? != bytes || crate::script::read(&spec)? != data {
            return Err(mismatch("candidate file or contract changed during reload"));
        }
        if !self.staged.contains_key(&contract) && crate::script::read(&contract)? != data {
            return Err(mismatch("original task changed during reload"));
        }
        check_image(task)?;
        let result = envelope(&contract, &path, &file, &before, &after);
        self.stage(path, bytes)?;
        self.stage(
            report.clone(),
            serde_json::to_vec_pretty(&result).map_err(bad)?,
        )?;
        self.commit(Some(report))?;
        Ok(result)
    }
}
