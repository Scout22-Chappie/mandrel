//! Grouped operations dispatch concrete Studio commands. Only those commands
//! enter the replay log, so a future heuristic cannot change an existing edit.
use super::*;
use crate::cli::Adapter;

pub(super) const OPS: &[&str] = &[
    "analyze_reference",
    "estimate_camera",
    "build_from_reference",
    "fit_auto",
    "repair_auto",
    "material_from_reference",
    "review_auto",
    "review_crop",
    "refine_region",
    "resume_alignment",
    "finish_asset",
];
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Task {
    EstimateCamera {
        principal_px: crate::fixed::V2,
        families: Vec<Vec<[crate::fixed::V2; 2]>>,
    },
    AnalyzeReference {
        id: String,
        image: PathBuf,
        camera: Option<Box<Camera>>,
        mask: Option<PathBuf>,
    },
    BuildFromReference {
        encoding: Option<crate::storage::Encoding>,
        outer: String,
        #[serde(default)]
        holes: Vec<String>,
        thickness_mm: Option<Q>,
        shape: Option<Value>,
        alternatives: Option<Vec<Value>>,
    },
    FitAuto {
        budget: usize,
        parameters: Option<Vec<Value>>,
        max_step_px: Option<Q>,
        target_rms_px: Option<Q>,
    },
    ResumeAlignment {
        start: String,
        step: Value,
        revisions: Vec<String>,
    },
    RefineRegion {
        name: String,
        budget: usize,
        max_step_px: Q,
        target_rms_px: Option<Q>,
    },
    RepairAuto {
        defect: String,
        candidates: Option<Vec<Value>>,
        policy: Option<autorepair::Policy>,
    },
    MaterialFromReference {
        region_px: [usize; 4],
        neutral: Option<photo::Neutral>,
        confidence_path: Option<PathBuf>,
        roughness: Option<crate::fixed::Q>,
        metallic: Option<crate::fixed::Q>,
    },
    ReviewCrop {
        adapter: Adapter,
        region_px: [usize; 4],
        path: PathBuf,
    },
    ReviewAuto {
        adapter: Adapter,
        size: usize,
        directory: PathBuf,
        focus: Option<Key>,
    },
    FinishAsset {
        path: PathBuf,
        #[serde(default)]
        require_textures: bool,
        bake: Option<Adapter>,
        #[serde(default)]
        check_quality: bool,
        profile: Option<PathBuf>,
        #[serde(default)]
        without_maps: bool,
        contract: Option<PathBuf>,
        report: Option<PathBuf>,
    },
}
impl Session {
    fn expanded(&mut self, commands: Vec<Value>) -> Result<Value> {
        let mut results = vec![];
        for c in &commands {
            results.push(self.dispatch(c, false)?);
        }
        let mut result = results.pop().unwrap();
        result["expanded"] = Value::Array(commands);
        Ok(result)
    }
    pub(super) fn task(&mut self, task: Task) -> Result<Value> {
        use Task::*;
        let rev = &self.current;
        match task {
            EstimateCamera {
                principal_px,
                families,
            } => vision::camera(principal_px, &families),
            AnalyzeReference {
                id,
                image,
                camera,
                mask,
            } => {
                let mut commands = vec![json!({"op":"reference_open","id":id,"image":image})];
                if let Some(c) = camera {
                    commands.push(json!({"op":"camera_lock","reference":id,"camera":c}));
                }
                let mut result = self.expanded(commands)?;
                let img = self.current.view.reference()?;
                let mask = mask
                    .map(|p| alignment::Reference::open("mask".into(), p))
                    .transpose()?;
                result["analysis"] = analyze(img, mask.as_ref())?;
                vision::analyze(img, &mut result["analysis"])?;
                if let Some(camera) = &self.current.view.camera {
                    result["analysis"]["scale"] = json!(if camera.calibrated {
                        "supplied_calibration"
                    } else {
                        "relative"
                    });
                    result["analysis"]["supplied_camera"] = json!(camera);
                }
                if let Some(mask) = mask {
                    result["analysis"]["mask_fingerprint"] = json!(mask.fingerprint);
                }
                result["reference"] = json!(img);
                Ok(result)
            }
            BuildFromReference {
                encoding,
                outer,
                holes,
                thickness_mm,
                shape,
                alternatives,
            } => {
                if let Some(choices) = alternatives {
                    if thickness_mm.is_some() || shape.is_some() || !holes.is_empty() {
                        return Err(bad(
                            "alternatives are mutually exclusive with shape, holes and thickness_mm",
                        ));
                    }
                    return self.choose_shape(&outer, choices, encoding);
                }
                let l = rev.view.line(&outer)?;
                let part = &l.part;
                let mut cmd=match (thickness_mm,shape){
                    (Some(t),None)=>json!({"op":"blockout","outer":outer,"part":part,"holes":holes,"method":"extrude","thickness_mm":t,"bind":true}),
                    (None,Some(form)) if holes.is_empty()=>json!({"op":"form","line":outer,"part":part,"shape":form}),
                    (None,None)=>return Err(Error::new("shape_prior_required","single view does not determine depth").details(json!({"closed":l.closed,"choices":if l.closed{vec!["extrude","lathe","loft","control_cage"]}else{vec!["sweep"]}}))),
                    _=>return Err(bad("choose thickness_mm with optional holes or one form shape")),
                };
                if let Some(codec) = encoding {
                    cmd["encoding"] = json!(codec.extension());
                }
                self.expanded(vec![cmd])
            }
            FitAuto {
                budget,
                parameters,
                max_step_px,
                target_rms_px,
            } => {
                let mut spec = automatic(rev, budget, max_step_px, target_rms_px)?;
                if let Some(vars) = parameters {
                    if vars.is_empty() || rev.native.is_none() {
                        return Err(bad(
                            "parameters need a native project and at least one variable",
                        ));
                    }
                    spec["parameters"] = json!(vars);
                }
                self.expanded(vec![json!({"op":"align_until","spec":spec})])
            }
            ResumeAlignment {
                start,
                step,
                revisions,
            } => {
                if step["op"] != "align_step" || !(1..=1000).contains(&revisions.len()) {
                    return Err(bad(
                        "expected one align_step and 1..1000 revision fingerprints",
                    ));
                }
                if self.replay_identity()? != start {
                    return Err(Error::new(
                        "revision_mismatch",
                        "restore the original frozen checkpoint",
                    ));
                }
                let image = rev.view.reference()?;
                let actual = alignment::Reference::open(image.id.clone(), image.image.clone())?;
                if actual.fingerprint != image.fingerprint {
                    return Err(Error::new(
                        "changed_dependency",
                        "reference changed since freeze",
                    ));
                }
                let mut last = Value::Null;
                for (i, expected) in revisions.iter().enumerate() {
                    let r = self.dispatch(&step, false)?;
                    if r["iterations"][0]["revision"] != *expected {
                        return Err(Error::new(
                            "revision_mismatch",
                            format!("replay diverged at round {i}"),
                        )
                        .details(
                            json!({"expected":expected,"actual":r["iterations"][0]["revision"]}),
                        ));
                    }
                    last = r;
                }
                Ok(
                    json!({"after":last["after"],"rounds":revisions.len(),"best_revision":revisions.last(),"verified":false,"status":"draft"}),
                )
            }
            RefineRegion {
                name,
                budget,
                max_step_px,
                target_rms_px,
            } => {
                if !rev.view.regions.is_empty() {
                    return Err(bad("refine_region cannot expand to a coupled selection"));
                }
                let mut spec = automatic(rev, budget, Some(max_step_px), target_rms_px)?;
                spec["adaptive_refine"] = json!(false);
                self.expanded(vec![
                    json!({"op":"modify_region","spec":{"name":name,"mode":"named","key":rev.selections.get(&name).ok_or_else(||bad(format!("unknown selection {name}")))?.key}}),
                    json!({"op":"align_until","spec":spec}),
                ])
            }
            RepairAuto {
                defect,
                candidates,
                policy,
            } => {
                let (candidates, budget) = match (candidates, policy) {
                    (Some(actions), None) => (actions, None),
                    (None, Some(strategy)) => {
                        let (action, limit) = rev.repair_action(&defect, strategy)?;
                        (vec![action], limit)
                    }
                    _ => return Err(bad("choose candidates or one repair policy")),
                };
                if !(1..=32).contains(&candidates.len()) {
                    return Err(bad("supply 1..32 allowed repair actions"));
                }
                let mut accepted = vec![];
                let mut rejected = vec![];
                for action in candidates {
                    let cmd = json!({"op":"repair","defect":defect,"action":action});
                    let mut trial = self.clone();
                    match trial.dispatch(&cmd, false) {
                        Ok(r) => {
                            if let Some(limit) = budget {
                                let actual = trial.current.displacement(rev)?;
                                if actual > limit {
                                    return Err(Error::new(
                                        "repair_budget_exceeded",
                                        "stored displacement exceeds budget",
                                    )
                                    .details(json!({"actual_mm":actual,"limit_mm":limit})));
                                }
                            }
                            if let Some(contract) = &rev.view.frozen {
                                contract.protect(&trial.current)?;
                            }
                            if r["remaining"] == 0
                                && ["boundary", "coincident_pairs"].iter().all(|&k| {
                                    r["after"][k].as_array().unwrap().len()
                                        <= r["before"][k].as_array().unwrap().len()
                                })
                            {
                                accepted.push(cmd);
                            } else {
                                rejected.push(json!({"action":action,"remaining":r["remaining"],"reason":"incomplete or changed seams"}));
                            }
                        }
                        Err(e)
                            if matches!(
                                e.code,
                                "invalid_studio"
                                    | "repair_failed"
                                    | "constraint_conflict"
                                    | "binding_invalid"
                            ) =>
                        {
                            rejected.push(json!({"action":action,"error":e}))
                        }
                        Err(e) => return Err(e),
                    }
                }
                if accepted.len() != 1 {
                    return Err(Error::new(
                        if accepted.is_empty() {
                            "repair_failed"
                        } else {
                            "ambiguous_repair"
                        },
                        "need one complete admissible repair",
                    )
                    .details(json!({"candidates":accepted,"rejected":rejected})));
                }
                let mut r = self.expanded(accepted)?;
                r["rejected"] = json!(rejected);
                Ok(r)
            }
            MaterialFromReference {
                region_px,
                neutral,
                confidence_path,
                roughness,
                metallic,
            } => {
                let img = rev.view.reference()?;
                let mut report = photo::material(
                    img,
                    rev.view.camera()?,
                    region_px,
                    neutral,
                    roughness,
                    metallic,
                )?;
                if let Some(path) = confidence_path {
                    if path.extension().is_none_or(|v| v != "png") {
                        return Err(bad("confidence_path requires .png"));
                    }
                    let data = photo::confidence(img)?;
                    report["confidence"] = json!({"path":path,"bits":16,"scope":"raw alpha, exposure and local focus","fingerprint":artifact::hash(&data)});
                    self.stage(path, data)?;
                }
                Ok(report)
            }
            ReviewCrop {
                adapter,
                region_px,
                path,
            } => {
                if rev.view.frozen.is_some() {
                    clay::crop(rev.assessment()?.as_ref(), adapter, region_px, &path)
                } else {
                    clay::crop(rev, adapter, region_px, &path)
                }
            }
            ReviewAuto {
                adapter,
                size,
                directory,
                focus,
            } => {
                if !(64..=4096).contains(&size) || !directory.is_dir() {
                    return Err(bad("existing directory and size 64..4096 required"));
                }
                let src = rev.src()?;
                let keys = blockout::keys(src)?;
                if focus.is_some_and(|key| !keys.contains(&key)) {
                    return Err(bad("unknown focus primitive"));
                }
                let mut bounds = vec![];
                for &key in &keys {
                    let g = src.geometry(key, &rev.changes)?;
                    let world = src.world(key.node)?;
                    let (mut lo, mut hi) = (V3::splat(Q::MAX), V3::splat(-Q::MAX));
                    for (i, &p) in g.points.iter().enumerate() {
                        if !g.removed.contains(&i) {
                            let q = world.transform_point3(p);
                            lo = lo.min(q);
                            hi = hi.max(q);
                        }
                    }
                    bounds.push((key, lo, hi));
                }
                let contact = directory.join("contact.png");
                if contact.try_exists().map_err(|e| Error::file(&contact, e))? {
                    return Err(bad("review contact sheet exists"));
                }
                let mut commands = vec![];
                for (name, yaw, pitch) in [
                    ("overall", 30, 20),
                    ("side", 90, 0),
                    ("back", 180, 0),
                    ("focus", 0, 0),
                ] {
                    if name == "focus" && focus.is_none() {
                        continue;
                    }
                    let (mut lo, mut hi) = (V3::splat(Q::MAX), V3::splat(-Q::MAX));
                    for &(key, a, b) in &bounds {
                        if name != "focus" || Some(key) == focus {
                            lo = lo.min(a);
                            hi = hi.max(b);
                        }
                    }
                    let span = lo.distance(hi);
                    if !span.is_finite() || span == ZERO {
                        return Err(bad("empty review extent"));
                    }
                    let path = directory.join(format!("{name}.png"));
                    if path.try_exists().map_err(|e| Error::file(&path, e))? {
                        return Err(bad("review target exists"));
                    }
                    commands.push(json!({"op":"review","spec":{"adapter":adapter,"keys":keys,"size":[size,size],"sheet":path,
                       "camera":{"calibrated":true,"target_mm":(lo+hi)*MID,"principal_px":[num(size)/TWO,num(size)/TWO],"yaw_deg":yaw,"pitch_deg":pitch,"roll_deg":0,"lens":{"kind":"ortho","px_per_mm":(num(92)/num(100))*num(size)/span}}}}));
                }
                let results = commands
                    .iter()
                    .map(|c| self.dispatch(c, false))
                    .collect::<Result<Vec<_>>>()?;
                let sources = clay::contact_sheet(&results, size, &contact)?;
                Ok(
                    json!({"expanded":commands,"contact_sheet":contact,"sources":sources,"views":results,"quality_status":"not_checked"}),
                )
            }
            FinishAsset {
                path,
                require_textures,
                bake,
                check_quality,
                profile,
                without_maps,
                contract,
                report,
            } => {
                let check_quality = check_quality || profile.is_some();
                if rev.native.is_some()
                    && path.extension().is_some_and(|x| {
                        x.eq_ignore_ascii_case("mgb") || x.eq_ignore_ascii_case("mobj")
                    })
                {
                    if contract.is_some()
                        || report.is_some()
                        || without_maps && (require_textures || bake.is_some())
                    {
                        return Err(bad(
                            "native export cannot certify converted files or exclude requested maps",
                        ));
                    }
                    if path.try_exists().map_err(|e| Error::file(&path, e))?
                        || !self.staged.is_empty()
                    {
                        return Err(bad(
                            "native export needs a new path and no pending staged writes",
                        ));
                    }
                    return self.finish_native(
                        path,
                        bake,
                        check_quality,
                        profile
                            .as_deref()
                            .map(crate::quality_profile::Profile::load)
                            .transpose()?
                            .map(Box::new),
                        require_textures,
                        without_maps,
                    );
                }
                if bake.is_some() || check_quality || without_maps {
                    return Err(bad(
                        "bake, check_quality and without_maps apply to native MGB/MOBJ export only",
                    ));
                }
                let src = rev.src()?;
                let has_maps = src.doc["textures"]
                    .as_array()
                    .is_some_and(|v| !v.is_empty());
                if require_textures {
                    if !has_maps || rev.native.is_some() {
                        return Err(Error::new(
                            "textures_required",
                            "need embedded textures or use native bake and export",
                        ));
                    }
                    if src.appearance(&blockout::keys(src)?)?["assigned"] != true {
                        return Err(Error::new(
                            "textures_required",
                            "no embedded texture assigned to a scene primitive",
                        ));
                    }
                }
                let cmd = match (contract, report) {
                    (Some(c), Some(r)) => {
                        json!({"op":"save_verified","contract":c,"report":r,"path":path})
                    }
                    (None, None) => {
                        json!({"op":if rev.native.is_some(){"native_save"}else{"save"},"path":path})
                    }
                    _ => return Err(bad("certified output needs both contract and report")),
                };
                let mut r = self.expanded(vec![cmd])?;
                r["textures"] = json!(if has_maps { "preserved" } else { "untextured" });
                r["path"] = json!(path);
                r["quality_status"] = json!("not_checked");
                Ok(r)
            }
        }
    }
}
fn automatic(rev: &Revision, budget: usize, step: Option<Q>, rms: Option<Q>) -> Result<Value> {
    if !(1..=1000).contains(&budget) {
        return Err(bad("budget must be 1..1000 iterations"));
    }
    let task = rev.view.contract()?;
    Ok(
        json!({"reference":rev.view.reference()?.id,"mode":"single_view","depth_mode":"preserve_depth","max_error_px":task.limit_px,
        "max_iterations":budget,"max_step_px":step,"target_rms_px":rms,"optimize_rms":rms.is_some(),"adaptive_refine":true,
        "preserve_thickness":true,"visible_silhouette":true,"bidirectional":true,"adapter":task.adapter}),
    )
}
// Segment visible foreground using supplied mask, alpha or a border colour
// hypothesis. Walk oriented lattice edges so holes have opposite winding.
fn analyze(img: &alignment::Reference, mask: Option<&alignment::Reference>) -> Result<Value> {
    let [w, h] = img.size;
    if mask.is_some_and(|m| m.size != img.size) {
        return Err(bad("mask dimensions must match original pixels"));
    }
    let transparent = img.pixels.iter().any(|p| p[3] < u16::MAX);
    let mut bins = BTreeMap::new();
    let quantize =
        |p: [u16; 4]| [p[0], p[1], p[2]].map(|v| ((u32::from(v) * 31 + 32767) / 65535) as u8);
    for (i, &p) in img.pixels.iter().enumerate() {
        if i < w || i >= (h - 1) * w || i % w == 0 || i % w == w - 1 {
            *bins.entry(quantize(p)).or_insert(0usize) += 1;
        }
    }
    let (&background, _) = bins.iter().max_by_key(|(_, n)| *n).unwrap();
    let mut colors = BTreeMap::new();
    let mut count = 0usize;
    let mut lo = [w, h];
    let mut hi = [0, 0];
    let mut visible = vec![false; w * h];
    for (i, &p) in img.pixels.iter().enumerate() {
        let c = quantize(p);
        let foreground = if let Some(m) = mask {
            let [r, g, b, a] = m.pixels[i];
            2 * (u64::from(r) + u64::from(g) + u64::from(b)) * u64::from(a) >= 3 * 65535u64.pow(2)
        } else if transparent {
            p[3] >= 32768
        } else {
            (0..3).any(|k| c[k].abs_diff(background[k]) > 1)
        };
        if foreground && p[3] > 0 {
            visible[i] = true;
            lo = [lo[0].min(i % w), lo[1].min(i / w)];
            hi = [hi[0].max(i % w + 1), hi[1].max(i / w + 1)];
            count += 1;
            *colors.entry(c).or_insert(0usize) += 1;
        }
    }
    if count == 0 {
        return Err(Error::new(
            "invalid_reference",
            "no separable foreground; provide mask or approved lines",
        ));
    }
    let mut border = BTreeMap::new();
    let mut symmetric = 0usize;
    for (i, &inside) in visible.iter().enumerate() {
        if !inside {
            continue;
        }
        let (x, y) = (i % w, i / w);
        symmetric += usize::from(visible[y * w + lo[0] + hi[0] - 1 - x]);
        let a = [x, y];
        let b = [x + 1, y];
        let c = [x + 1, y + 1];
        let d = [x, y + 1];
        for (on, p, q) in [
            (y == 0 || !visible[i - w], a, b),
            (x + 1 == w || !visible[i + 1], b, c),
            (y + 1 == h || !visible[i + w], c, d),
            (x == 0 || !visible[i - 1], d, a),
        ] {
            if on && border.insert(p, q).is_some() {
                return Err(Error::new(
                    "ambiguous_reference",
                    "diagonally touching regions need a mask",
                )
                .details(json!({"point_px":p})));
            }
            if border.len() > 1_000_000 {
                return Err(Error::new(
                    "alignment_budget_exhausted",
                    "foreground exceeds one million boundary edges",
                ));
            }
        }
    }
    let mut loops = vec![];
    while let Some((&start, _)) = border.first_key_value() {
        let mut points = vec![];
        let mut p = start;
        loop {
            points.push(V2::new(num(p[0]), num(p[1])));
            p = border.remove(&p).ok_or_else(|| bad("open mask contour"))?;
            if p == start {
                break;
            }
        }
        let n = points.len();
        let corners = (0..n)
            .filter_map(|i| {
                let u = points[i] - points[(i + n - 1) % n];
                let v = points[(i + 1) % n] - points[i];
                (u != v).then_some(points[i])
            })
            .collect::<Vec<_>>();
        let area = redline::area(&corners);
        loops.push(json!({"role":if area>ZERO{"outer"}else{"hole"},"points_px":corners,"area_px2":area.abs(),"locked":false}));
    }
    let mut sorted = colors.into_iter().collect::<Vec<_>>();
    sorted.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let palette = sorted
        .iter()
        .take(5)
        .map(|(c, n)| json!({"srgb":c.map(|v|((u16::from(v)*255+15)/31) as u8),"pixels":n}))
        .collect::<Vec<_>>();
    Ok(
        json!({"method":if mask.is_some(){"mask"}else if transparent{"alpha"}else{"estimated_border_color"},
        "foreground_pixels":count,"bounds_px":[lo,hi],"loops":loops,"palette":palette,
        "vertical_symmetry":{"axis_px":num(lo[0]+hi[0])/TWO,"overlap":num(symmetric)/num(count)},
        "uncertainty_px":MID,"scale":"unknown_without_calibration","vanishing_points":"unverified",
        "image_edge_status":"unverified","risks":["grid quantization","unobserved back and depth"]}),
    )
}

impl Session {
    // Compare only comparable interpretations of the same locked outer line.
    // Unseen depth has no data term; overlapping intervals require a prior.
    fn choose_shape(
        &mut self,
        outer: &str,
        choices: Vec<Value>,
        encoding: Option<crate::storage::Encoding>,
    ) -> Result<Value> {
        if !(2..=16).contains(&choices.len()) {
            return Err(bad("supply 2..16 explicit shape alternatives"));
        }
        let rev = &self.current;
        let l = rev.view.line(outer)?;
        if !l.locked || !l.closed || l.role != "outer" {
            return Err(bad("shape comparison needs a locked outer outline"));
        }
        let cam = rev.view.camera()?.projection()?;
        let mut rows = vec![];
        let mut valid = vec![];
        for shape in choices {
            let mut cmd = if shape["method"] == "extrude" {
                if shape.as_object().unwrap().len() != 2 || !shape["thickness_mm"].is_number() {
                    return Err(bad("extrude alternative requires only thickness_mm"));
                }
                json!({"op":"blockout","method":"extrude","part":l.part,"outer":outer,"thickness_mm":shape["thickness_mm"],"bind":true})
            } else {
                json!({"op":"form","part":l.part,"line":outer,"shape":shape})
            };
            if let Some(codec) = encoding {
                cmd["encoding"] = json!(codec.extension());
            }
            let mut trial = self.clone();
            let proof = (|| -> Result<(Q, Q)> {
                let r = trial.dispatch(&cmd, false)?;
                let key: Key = serde_json::from_value(r["key"].clone()).map_err(bad)?;
                let src = trial.current.src()?;
                let g = src.geometry(key, &trial.current.changes)?;
                let world = src.world(key.node)?;
                let positions = g
                    .points
                    .iter()
                    .map(|&p| Ok(cam.project(world.transform_point3(p))?.0))
                    .collect::<Result<Vec<_>>>()?;
                let rims = blockout::rims(&g, &positions)?;
                if rims.len() != 1 {
                    return Err(Error::new(
                        "visibility_unresolved",
                        "alternative requires one unambiguous projected ring",
                    ));
                }
                let ring = rims[0].iter().map(|&i| positions[i]).collect::<Vec<_>>();
                let a = subpixel::directed(&ring, &l.points_px, true, MID, 4096)?;
                let b = subpixel::directed(&l.points_px, &ring, true, MID, 4096)?;
                Ok((
                    (a.lower_px.max(b.lower_px) - l.approximation_px).max(ZERO),
                    a.upper_px.max(b.upper_px) + l.approximation_px,
                ))
            })();
            match proof {
                Ok((lo, hi)) => {
                    valid.push((lo, hi, cmd));
                    rows.push(json!({"shape":shape,"lower_px":lo,"upper_px":hi}));
                }
                Err(e)
                    if matches!(
                        e.code,
                        "invalid_studio"
                            | "visibility_unresolved"
                            | "invalid_shape"
                            | "invalid_mesh"
                    ) =>
                {
                    rows.push(json!({"shape":shape,"rejected":e}))
                }
                Err(e) => return Err(e),
            }
        }
        valid.sort_by_key(|a| a.1);
        if valid.is_empty() || valid[1..].iter().any(|r| r.0 <= valid[0].1) {
            return Err(Error::new(
                "shape_prior_required",
                "no uniquely better visible outline; supply the intended form or depth",
            )
            .details(json!({"alternatives":rows})));
        }
        let mut result = self.expanded(vec![valid.remove(0).2])?;
        result["alternatives"] = Value::Array(rows);
        result["scope"] = json!("isolated_projected_outline");
        result["verified"] = json!(false);
        Ok(result)
    }
}
