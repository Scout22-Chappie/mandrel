use super::*;
use reconstruction::Plan;

struct Prepared<'a> {
    assembly: &'a Assembly,
    regions: &'a [Region],
    original: &'a Band,
    bands: &'a [Band],
    index: &'a super::super::assembly::Index,
    prior: &'a Arc<Revision>,
    before: audit::Check,
    command: &'a Value,
}

struct Candidate {
    state: Arc<Revision>,
    band: Band,
    score: [Q; 8],
    report: Value,
}

impl Prepared<'_> {
    fn candidate(&self, strategy: &str) -> Result<Candidate> {
        let c = self.command;
        let rebuild = trial::topology(strategy);
        let auto = c["op"] == "repair_fillet_auto";
        let sharp = c["op"] == "remove_fillet";
        let normals_only = strategy == "normals_only";
        let a = self.assembly;
        let g = &a.g;
        let corner = strategy == "corner_blend";
        if rebuild
            && (c["preserve_topology"] == true
                || c["allow_topology_change"] == false
                || (auto && c["allow_topology_change"] != true))
        {
            return Err(Error::new(
                "fillet_budget_exceeded",
                "topology change not authorized",
            ));
        }
        if self.original.kind == "recovered_plane_plane"
            && (!rebuild
                || sharp
                || corner
                || c["continuity"] == "g2"
                || c.get("radius_profile").is_some())
        {
            return Err(Error::new(
                "fillet_topology_invalid",
                "lost rails require a constant radius rebuild",
            ));
        }
        if auto && !rebuild && !broken_cells(g, self.original).is_empty() {
            return Err(Error::new(
                "fillet_topology_invalid",
                "interrupted strip requires topology repair",
            ));
        }
        let mut session = Session {
            current: self.prior.clone(),
            ..Default::default()
        };
        let mut regions = self.regions.to_vec();
        let mut encoding = ZERO;
        let mut patch = None;
        let (next, band) = if corner {
            let output = patch::blend(&mut session, a, &mut regions, self.bands, c)?;
            encoding = scalar(&output.action["encoding_max_error_mm"])?;
            patch = Some((output.charts, output.action, output.mode));
            (Some(output.next), output.band)
        } else if normals_only {
            if c.get("radius_mm").is_some()
                || c.get("radius_profile").is_some()
                || c["continuity"] == "g2"
            {
                return Err(Error::new(
                    "fillet_radius_conflict",
                    "normal-only correction cannot change design geometry",
                ));
            }
            (None, self.original.clone())
        } else {
            // Selection rows have already been parsed. A large companion list
            // must not be copied once for every strategy.
            let mut opts = Value::Object(
                c.as_object()
                    .unwrap()
                    .iter()
                    .filter(|(name, _)| name.as_str() != "primitives")
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            );
            if !rebuild {
                let mut fixed = match c.get("fixed_vertices") {
                    Some(v) => BTreeSet::<usize>::deserialize(v).map_err(bad)?,
                    None => BTreeSet::new(),
                };
                for &id in self.original.sections.iter().flat_map(|s| &s.ids) {
                    let (p, v) = a.vertex(id);
                    if !regions[p].free.contains(&v) {
                        fixed.insert(id);
                    }
                }
                opts["fixed_vertices"] = json!(fixed);
            }
            let fitted = trial::options(g, self.original, &mut opts, strategy)?;
            let (target, rows) = surface::generate(g, &fitted, &opts, rebuild)?;
            let (next, band) = if rebuild {
                a.rebuild(&mut session, &mut regions, &target, &rows)?
            } else {
                a.project(&mut session, &regions, &target, &rows)?;
                (
                    Assembly::read(&session.current, a.ranges.iter().map(|r| r.key))?,
                    target,
                )
            };
            for (section, row) in band.sections.iter().zip(&rows) {
                for (&id, &point) in section.ids.iter().zip(row) {
                    encoding = encoding.max(next.g.points[id].distance(point));
                }
            }
            (Some(next), band)
        };
        if let Some(next) = &next {
            a.seams(next)?;
            let keys: Vec<_> = a.ranges.iter().map(|r| r.key).collect();
            self.index
                .protect_seams(self.prior, &session.current, &keys)?;
            stitch::check(g, &next.g)?;
        }
        let next = next.as_ref().unwrap_or(a);
        for field in ["fixed_vertices", "feature_vertices"] {
            if field == "feature_vertices" && !corner {
                continue;
            }
            for value in c[field].as_array().into_iter().flatten() {
                let id = value.as_u64().unwrap() as usize;
                if id >= g.points.len() || g.removed.contains(&id) {
                    return Err(bad("invalid fixed vertex"));
                }
                let (p, v) = a.vertex(id);
                let j = next.ranges[p].first_vertex + v;
                if next.g.removed.contains(&j) || next.raw_point(j) != a.raw_point(id) {
                    return Err(Error::new(
                        "fillet_displacement_exceeded",
                        "fixed vertex changed or removed",
                    )
                    .details(json!({"vertex":id})));
                }
            }
        }
        let (charts, action, mode) = match patch {
            Some((charts, action, mode)) => (charts, Some(action), mode),
            None => (
                next.charts(&band),
                None,
                c["normal_mode"]
                    .as_str()
                    .unwrap_or(if sharp { "area" } else { "analytic" }),
            ),
        };
        let mut shading = vec![];
        let frames = next.frames(&band)?;
        for (i, (region, chart)) in regions.iter().zip(&charts).enumerate() {
            if chart.sections.iter().all(|s| s.ids.is_empty()) || region.free.is_empty() {
                continue;
            }
            let key = region.key;
            if !normals_only && !normals::available(&session.current, key)? {
                if corner && c.get("normal_mode").is_some() {
                    return Err(conflict("normal_mode requires an existing normal stream")
                        .details(json!({"key":key})));
                }
                continue;
            }
            Arc::make_mut(&mut session.current).region = Some(region.clone());
            let report = if let Some(targets) = frames.as_ref().filter(|_| mode == "analytic") {
                normals::fix_targets(&mut session, key, mode, next.ranges[i].frames(targets))?
            } else {
                normals::fix(&mut session, key, chart, mode)?
            };
            let mut report = report;
            report["key"] = json!(key);
            shading.push(report);
            session.history.clear();
        }
        if normals_only && shading.is_empty() {
            return Err(conflict("joint band has no editable normal slots"));
        }
        if !Arc::ptr_eq(&session.current, self.prior) {
            Arc::make_mut(&mut session.current).region = Some(regions.remove(0));
        }
        if !session.current.view.constraints.is_empty() {
            session.current.check_constraints()?;
        }
        if !session.current.paths.is_empty() {
            let mut validation = Session {
                current: session.current.clone(),
                ..Default::default()
            };
            validation.remap_paths(self.prior)?;
        }
        let after = next.check(&session.current, c, Some(&self.before), self.index)?;
        let delta = Assembly::delta(
            &self.before,
            &after,
            self.prior,
            &session.current,
            self.regions,
            c,
        )?;
        let mut measured = if let Some(action) = &action {
            json!({"corner":action})
        } else if sharp {
            json!({"surface":"sharp_support_intersection"})
        } else {
            diagnostics::measure(&next.g, &band)?
        };
        measured["audit"] = after.report;
        measured["primitive_ranges"] = json!(next.ranges);
        measured["attributes"] = next.attributes(&session.current, &charts, a)?;
        measured["clearance_mm"] = json!(after.gap);
        measured["encoding_max_error_mm"] = json!(encoding + next.seam_gap);
        if !sharp && !corner {
            measured["shading"] = next.shading(&session.current, &charts, frames.as_ref())?;
        }
        let radial = if let Some(action) = &action {
            if action["radius_max_error_mm"].is_null() {
                ZERO
            } else {
                scalar(&action["radius_max_error_mm"])?
            }
        } else {
            parameter(
                &measured,
                if band.kind == "curvature_blend" {
                    "profile_max_error_mm"
                } else {
                    "radius_max_error_mm"
                },
                ZERO,
            )?
        };
        let metrics = action.as_ref().unwrap_or(&measured);
        let tangent = parameter(
            metrics,
            if corner {
                "boundary_tangent_error_deg"
            } else {
                "tangent_error_deg"
            },
            ZERO,
        )?;
        let chord = parameter(metrics, "chord_error_mm", ZERO)? + next.seam_gap;
        if !sharp && !corner {
            trial::check_precision(&measured, c, radial + next.seam_gap, tangent, chord)?;
        } else if corner
            && next.seam_gap > ZERO
            && (chord > parameter(c, "chord_tolerance_mm", Q::MAX)?
                || radial + next.seam_gap > parameter(c, "radius_tolerance_mm", ONE / num(100))?)
        {
            return Err(Error::new("fillet_precision_exceeded","stored seam rounding exceeds corner tolerance")
                .details(json!({"chord_mm":chord,"radial_mm":radial+next.seam_gap,"max_seam_gap_mm":next.seam_gap})));
        }
        let count = [
            "added_vertices",
            "removed_vertices",
            "added_faces",
            "removed_faces",
        ]
        .iter()
        .map(|&k| delta[k].as_u64().unwrap())
        .sum::<u64>();
        let quality = if let Some(action) = &action {
            scalar(&action["max_aspect_ratio"])?
        } else if measured["mesh"]["max_aspect_ratio"].is_null() {
            ONE
        } else {
            scalar(&measured["mesh"]["max_aspect_ratio"])?
        };
        let volume = if delta["volume_change_mm3"].is_null() {
            ZERO
        } else {
            scalar(&delta["volume_change_mm3"])?.abs()
        };
        let gap_change = self
            .before
            .gap
            .zip(after.gap)
            .map_or(ZERO, |(x, y)| (x - y).abs());
        let score = [
            radial,
            tangent,
            scalar(&delta["max_displacement_mm"])?,
            num(delta["removed_vertices"].as_u64().unwrap()),
            num(count),
            chord * quality,
            volume,
            gap_change,
        ];
        let topology = delta["topology_changed"] == true;
        let mut report = json!({"strategy":strategy,"after":measured,"normal_repair":shading,"changes":delta,
            "preservation":{"topology":!topology,"uv":delta["attributes"]["uv_rows_changed"]==0,"skin":delta["attributes"]["weight_rows_changed"]==0,"morph":!topology,"materials":delta["attributes"]["material_changed"]==false,"scope":"retained rows; see changes.primitives for transfers"},
            "unverified":["animated poses","continuous minimum wall thickness","export format rounding"]});
        if let Some(action) = action {
            report["action"] = action;
        }
        let unchanged = !topology
            && delta["moved_vertices"] == 0
            && delta["primitives"].as_array().unwrap().iter().all(|d| {
                d["attributes"]["streams"]
                    .as_object()
                    .unwrap()
                    .values()
                    .all(|s| s["changed_vertices"].as_array().unwrap().is_empty())
            });
        let state = if unchanged {
            self.prior.clone()
        } else {
            session.current
        };
        Ok(Candidate {
            state,
            band,
            score,
            report,
        })
    }
}

pub(super) fn choose(
    session: &mut Session,
    assembly: &Assembly,
    regions: &[Region],
    bands: &[Band],
    c: &Value,
) -> Result<Value> {
    let original = &bands[0];
    for name in [
        "radius_tolerance_mm",
        "tangent_tolerance_deg",
        "chord_tolerance_mm",
        "min_clearance_mm",
        "min_wall_mm",
    ] {
        if parameter(c, name, ONE)? <= ZERO {
            return Err(bad(format!("positive {name} required")));
        }
    }
    if c["op"] == "replace_fillet" && c.get("radius_mm").is_none() {
        return Err(Error::new(
            "fillet_invalid_radius",
            "replace_fillet requires radius_mm",
        ));
    }
    let index = super::super::assembly::Index::new(
        &session.current,
        assembly.ranges.iter().map(|r| r.key),
    )?;
    let input = Prepared {
        assembly,
        regions,
        original,
        bands,
        index: &index,
        prior: &session.current,
        before: assembly.check(&session.current, c, None, &index)?,
        command: c,
    };
    let charts = assembly.charts(original);
    let mut before = diagnostics::measure(&assembly.g, original)?;
    before["attributes"] = assembly.attributes(&session.current, &charts, assembly)?;
    before["shading"] = assembly.shading(
        &session.current,
        &charts,
        assembly.frames(original)?.as_ref(),
    )?;
    before["clearance_mm"] = json!(input.before.gap);
    let mut best: Option<Candidate> = None;
    let mut tied = false;
    let mut candidates = vec![];
    for strategy in trial::strategies(c)? {
        match input.candidate(&strategy) {
            Err(e) if c["op"] == "repair_fillet_auto" => {
                candidates.push(json!({"strategy":strategy,"accepted":false,"error":e}))
            }
            Err(e) => return Err(e),
            Ok(candidate) => {
                candidates.push(json!({"strategy":strategy,"accepted":true,"score":candidate.score,"changes":candidate.report["changes"]}));
                match &best {
                    Some(b) if b.score == candidate.score => {
                        if b.state.src()?.encode(&b.state.changes)?.0
                            != candidate.state.src()?.encode(&candidate.state.changes)?.0
                        {
                            tied = true;
                        }
                    }
                    Some(b) if b.score < candidate.score => (),
                    _ => {
                        best = Some(candidate);
                        tied = false;
                    }
                }
            }
        }
    }
    before["audit"] = input.before.report;
    let mut result = json!({"before":before,"candidates":candidates,"committed":false,"score_order":["radial_mm","tangent_deg","displacement_mm","removed_vertices","topology_changes","chord_mm_times_aspect","absolute_volume_delta_mm3_if_closed","clearance_delta_mm_if_present"]});
    let Some(mut winner) = best.filter(|_| !tied) else {
        result["status"] = json!(if tied {
            "fillet_ambiguous"
        } else {
            "no_feasible_candidate"
        });
        return Ok(result);
    };
    result
        .as_object_mut()
        .unwrap()
        .append(winner.report.as_object_mut().unwrap());
    if let Some(opts) = c.get("visualization") {
        let keys: Vec<_> = assembly.ranges.iter().map(|r| r.key).collect();
        let mut trial = Session {
            current: winner.state.clone(),
            ..Default::default()
        };
        result["visualization"] = visual::joint(
            &mut trial,
            Some((&session.current, original)),
            &keys,
            &winner.band,
            opts,
            result["action"]["boundary"].as_array().map(Vec::as_slice),
        )?;
        for (path, data) in trial.staged {
            session.stage(path, data)?;
        }
    }
    let preview = c["preview_only"] == true;
    result["status"] = json!(if preview { "preview" } else { "success" });
    if !preview && !Arc::ptr_eq(&session.current, &winner.state) {
        session
            .history
            .push(std::mem::replace(&mut session.current, winner.state));
        session.future.clear();
        result["committed"] = json!(true);
    }
    Ok(result)
}

type SplitPlans = (Vec<Plan>, Vec<(usize, usize)>);
type AppliedEdit = (Vec<usize>, BTreeMap<usize, usize>);

impl Assembly {
    // Grid splits are cached by actual source edge. An edge or triangle which
    // still straddles bindings has no unique attribute/material provenance.
    fn split(&self, plan: Plan) -> Result<SplitPlans> {
        let mut plans: Vec<_> = self.ranges.iter().map(|_| Plan::default()).collect();
        let mut added = Vec::with_capacity(plan.added.len());
        let lookup = |id: usize, new: &[(usize, usize)]| {
            if id < self.g.points.len() {
                self.vertex(id)
            } else {
                new[id - self.g.points.len()]
            }
        };
        for id in plan.remove {
            let (p, f) = self.face(id);
            plans[p].remove.insert(f);
        }
        for (id, point) in plan.moved {
            let (p, v) = self.vertex(id);
            plans[p].moved.insert(v, point);
        }
        for (point, source, bary) in plan.added {
            let local = source.map(|i| lookup(i, &added));
            let p = local[0].0;
            if local.iter().any(|&(k, _)| k != p) {
                return Err(
                    conflict("new row crosses a material seam").details(json!({"source":source}))
                );
            }
            added.push((p, self.ranges[p].vertex_count + plans[p].added.len()));
            plans[p].added.push((point, local.map(|(_, v)| v), bary));
        }
        for (i, face) in plan.triangles.into_iter().enumerate() {
            let local = face.map(|v| lookup(v, &added));
            let p = local[0].0;
            if local.iter().any(|&(k, _)| k != p) {
                return Err(conflict("a rebuilt triangle crosses a material seam")
                    .details(json!({"vertices":face})));
            }
            plans[p].triangles.push(local.map(|(_, v)| v));
            plans[p].strip_count += usize::from(i < plan.strip_count);
        }
        Ok((plans, added))
    }
    fn project(
        &self,
        session: &mut Session,
        regions: &[Region],
        target: &Band,
        rows: &[Vec<V3>],
    ) -> Result<()> {
        let mut positions = BTreeMap::new();
        for (s, row) in target.sections.iter().zip(rows) {
            if s.ids.len() != row.len() {
                return Err(Error::new(
                    "fillet_topology_invalid",
                    "joint projection changed sample count",
                ));
            }
            for (&v, &point) in s.ids.iter().zip(row) {
                if positions
                    .insert(self.g.points[v], point)
                    .is_some_and(|p| p != point)
                {
                    return Err(conflict("shared station has incompatible projections"));
                }
            }
        }
        self.align_projection(&mut positions);
        for (region, r) in regions.iter().zip(&self.ranges) {
            let mut world_mm = BTreeMap::new();
            for v in 0..r.vertex_count {
                let id = r.first_vertex + v;
                let point = self.g.points[id];
                if let Some(&p) = positions.get(&point)
                    && p.distance_squared(point) != ZERO
                    && !self.g.removed.contains(&id)
                {
                    world_mm.insert(v, p);
                }
            }
            if !world_mm.is_empty() {
                Arc::make_mut(&mut session.current).region = Some(region.clone());
                session
                    .step(Command::SetPositions { world_mm })
                    .map_err(|e| {
                        Error::new("fillet_topology_invalid", e.message.clone())
                            .details(json!({"key":r.key,"error":e}))
                    })?;
                session.history.clear();
            }
        }
        Ok(())
    }
    pub(super) fn apply_plans(
        &self,
        session: &mut Session,
        regions: &mut [Region],
        plans: &mut [Plan],
    ) -> Result<Vec<AppliedEdit>> {
        self.prepare_plans(plans);
        let mut edits = vec![];
        for (r, plan) in regions.iter_mut().zip(plans) {
            if plan.remove.is_empty() && plan.moved.is_empty() && plan.triangles.is_empty() {
                edits.push((vec![], BTreeMap::new()));
                continue;
            }
            let key = r.key;
            let g = geometry(&session.current, key)?;
            Arc::make_mut(&mut session.current).region = Some(r.clone());
            edits.push(plan.apply(session, key, &g)?);
            session.history.clear();
            *r = Arc::make_mut(&mut session.current).region.take().unwrap();
        }
        Ok(edits)
    }
    fn rebuild(
        &self,
        session: &mut Session,
        regions: &mut [Region],
        target: &Band,
        rows: &[Vec<V3>],
    ) -> Result<(Assembly, Band)> {
        let mut sharp = false;
        if target.kind == "sharp" {
            for key in self.ranges.iter().map(|r| r.key) {
                let attrs = &session.current.src()?.binding(key)?.1["attributes"];
                sharp |= attrs.get("NORMAL").is_some() || attrs.get("TANGENT").is_some();
            }
        }
        let (mut result, plan) = reconstruction::plan(&self.g, target, rows, sharp)?;
        let (mut plans, added) = self.split(plan)?;
        let edits = self.apply_plans(session, regions, &mut plans)?;
        let next = Assembly::read(&session.current, self.ranges.iter().map(|r| r.key))?;
        if self.cross_node() {
            let mut samples = BTreeMap::new();
            for &(p, v) in &added {
                let target = plans[p].added[v - self.ranges[p].vertex_count].0;
                let actual = next.g.points[next.ranges[p].first_vertex + v];
                if samples
                    .insert(target, actual)
                    .is_some_and(|prior| prior != actual)
                {
                    return Err(conflict("stored copies of a strip sample diverge")
                        .details(json!({"key":self.ranges[p].key,"vertex":v})));
                }
            }
        }
        for section in &mut result.sections {
            for id in &mut section.ids {
                let (p, v) = if *id < self.g.points.len() {
                    self.vertex(*id)
                } else {
                    added[*id - self.g.points.len()]
                };
                *id = next.ranges[p].first_vertex + v;
            }
        }
        result.faces.clear();
        for (i, (slots, _)) in edits.iter().enumerate() {
            result.faces.extend(
                slots
                    .iter()
                    .take(plans[i].strip_count)
                    .map(|f| next.ranges[i].first_face + f),
            );
        }
        for faces in &mut result.supports {
            *faces = faces
                .iter()
                .filter_map(|&id| {
                    let (p, f) = self.face(id);
                    (!plans[p].remove.contains(&f)).then(|| {
                        next.ranges[p].first_face + edits[p].1.get(&f).copied().unwrap_or(f)
                    })
                })
                .collect();
        }
        Ok((next, result))
    }
    fn seams(&self, next: &Assembly) -> Result<()> {
        let mut changed = BTreeMap::new();
        for (r, n) in self.ranges.iter().zip(&next.ranges) {
            for v in 0..r.vertex_count {
                let id = r.first_vertex + v;
                let j = n.first_vertex + v;
                if self.g.removed.contains(&id) {
                    continue;
                }
                let point = self.g.points[id];
                if !next.g.removed.contains(&j) && next.g.points[j] != point {
                    changed.insert(point, next.g.points[j]);
                }
            }
        }
        if changed.is_empty() {
            return Ok(());
        }
        for (r, n) in self.ranges.iter().zip(&next.ranges) {
            for v in 0..r.vertex_count {
                let id = r.first_vertex + v;
                let j = n.first_vertex + v;
                if self.g.removed.contains(&id) || next.g.removed.contains(&j) {
                    continue;
                }
                let p = self.g.points[id];
                if changed
                    .get(&p)
                    .is_some_and(|&target| target != next.g.points[j])
                {
                    return Err(conflict("a retained seam would open")
                        .details(json!({"key":r.key,"vertex":v})));
                }
            }
        }
        Ok(())
    }
    fn attributes(&self, rev: &Revision, charts: &[Band], source: &Assembly) -> Result<Value> {
        let mut out = vec![];
        for ((range, b), original) in self.ranges.iter().zip(charts).zip(&source.ranges) {
            if !b.faces.is_empty() || original.vertex_count != range.vertex_count {
                let g = geometry(rev, range.key)?;
                let values = attributes::measure(rev, range.key, &g, b, original.vertex_count)?;
                out.push(json!({"key":range.key,"streams":values}));
            }
        }
        Ok(json!({"primitives":out}))
    }
}
