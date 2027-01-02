use super::*;
use heal::{Audit, count};

fn measure(
    rev: &Revision,
    key: Key,
    thresholds: &heal::Thresholds,
    index: &assembly::Index,
) -> Result<(Audit, Option<Q>)> {
    let mut gap = None;
    let audit = Audit::measure_using(rev, key, thresholds, || {
        let (report, d) = index.inspect(rev, key, true)?;
        gap = d;
        Ok(report)
    })?;
    Ok((audit, gap))
}
pub(super) fn summary(a: &Audit) -> Value {
    let mut v = json!({"area_mm2":a.findings["area_mm2"],"volume_mm3":a.findings["volume_mm3"],"self_intersections":count(&a.findings,"self_hit"),"degenerate_faces":count(&a.findings,"degenerate")});
    for name in [
        "nonmanifold",
        "boundary",
        "flipped",
        "invalid_weights",
        "duplicate_faces",
        "reversed_normals",
        "degenerate_uv",
        "uv_overlap",
        "thin_walls",
        "skinny_faces",
        "penetration",
    ] {
        v[name] = json!(count(&a.findings, name));
    }
    v
}
pub(super) fn audit(before: &Audit, after: &Audit) -> Result<()> {
    for name in [
        "self_hit",
        "penetration",
        "degenerate",
        "duplicate_faces",
        "opposite_faces",
        "repeated_indices",
        "nonmanifold",
        "flipped",
        "inward",
        "isolated_vertices",
        "invalid_material",
        "invalid_weights",
        "reversed_normals",
        "degenerate_uv",
        "uv_overlap",
        "thin_walls",
        "long_edges",
        "skinny_faces",
    ] {
        let n = count(&after.findings, name);
        let allowed = if matches!(
            name,
            "self_hit" | "degenerate" | "thin_walls" | "long_edges" | "skinny_faces"
        ) {
            0
        } else {
            count(&before.findings, name)
        };
        if n > allowed {
            let code = match name {
                "self_hit" | "penetration" => "fillet_self_intersection",
                "invalid_weights" | "invalid_material" | "degenerate_uv" | "uv_overlap"
                | "reversed_normals" => "fillet_attribute_conflict",
                _ => "fillet_topology_invalid",
            };
            return Err(
                Error::new(code, format!("post-repair {name} violates constraint")).details(
                    json!({"measured":n,"allowed":allowed,"locations":after.findings[name]}),
                ),
            );
        }
    }
    Ok(())
}
pub(super) fn budget(c: &Value) -> Result<(heal::Budget, Q)> {
    let mut limits = c.get("budget").cloned().unwrap_or_else(|| json!({}));
    let mut d = parameter(&limits, "max_displacement_mm", Q::MAX)?;
    if let Some(v) = c.get("max_displacement_mm") {
        d = d.min(scalar(v)?);
    }
    if d == Q::MAX {
        d = ZERO;
    }
    if d < ZERO
        || parameter(&limits, "max_area_change_mm2", ZERO)? < ZERO
        || parameter(&limits, "max_volume_change_mm3", ZERO)? < ZERO
    {
        return Err(bad("nonnegative fillet budgets required"));
    }
    limits["max_displacement_mm"] = json!(d);
    Ok((serde_json::from_value(limits).map_err(bad)?, d))
}
pub(super) fn project(s: &mut Session, g: &Geometry, b: &Band, rows: &[Vec<V3>]) -> Result<()> {
    let mut targets = BTreeMap::new();
    for (section, row) in b.sections.iter().zip(rows) {
        if section.ids.len() != row.len() {
            return Err(Error::new(
                "fillet_topology_invalid",
                "projection cannot change section sample count",
            ));
        }
        for (&id, &p) in section.ids.iter().zip(row) {
            if let Some(old) = targets.insert(g.points[id].to_array(), p)
                && old != p
            {
                return Err(Error::new(
                    "fillet_corner_unsolved",
                    "shared station has conflicting projections",
                )
                .details(json!({"vertex":id,"positions_mm":[p,old]})));
            }
        }
    }
    // Attribute seams keep distinct rows but the same geometric position. A locked copy blocks the entire edit.
    let mut world_mm = BTreeMap::new();
    for (id, &p) in g.points.iter().enumerate() {
        if let Some(&target) = targets.get(&p.to_array())
            // Do not rewrite a healthy row for arithmetic noise below the
            // squared-distance resolution of Q127.128 in world mm.
            && target.distance_squared(p) != ZERO
            && !g.removed.contains(&id)
        {
            world_mm.insert(id, target);
        }
    }
    if !world_mm.is_empty() {
        s.step(Command::SetPositions { world_mm }).map_err(|e| {
            Error::new("fillet_topology_invalid", e.message.clone()).details(json!(e))
        })?;
    }
    Ok(())
}
pub(super) fn topology(strategy: &str) -> bool {
    matches!(
        strategy,
        "adaptive_subdivide" | "local_rebuild" | "rolling_ball_rebuild" | "corner_blend"
    )
}
pub(super) fn strategies(c: &Value) -> Result<Vec<String>> {
    let op = c["op"].as_str().unwrap();
    if op == "repair_fillet_auto" {
        let list: Vec<String> = if let Some(v) = c.get("allowed_strategies") {
            serde_json::from_value(v.clone()).map_err(bad)?
        } else {
            [
                "normals_only",
                "project_to_arc",
                "project_to_cylinder",
                "constrained_refit",
                "adaptive_subdivide",
                "local_rebuild",
                "rolling_ball_rebuild",
                "corner_blend",
                "curvature_blend",
            ]
            .into_iter()
            .map(str::to_string)
            .collect()
        };
        if list.is_empty()
            || list.len() > 9
            || list.iter().collect::<BTreeSet<_>>().len() != list.len()
        {
            return Err(bad("expected 1..9 distinct allowed_strategies"));
        }
        return Ok(list);
    }
    let strategy = match op {
        "blend_corner" => "corner_blend",
        "rebuild_fillet"
            if matches!(c["method"].as_str(), Some("coons" | "hermite" | "bicubic")) =>
        {
            "corner_blend"
        }
        "rebuild_fillet" | "replace_fillet" | "remove_fillet" => "rolling_ball_rebuild",
        "refit_fillet" => "constrained_refit",
        _ if c["continuity"] == "g2" => "curvature_blend",
        _ => c["strategy"].as_str().unwrap_or("project_to_cylinder"),
    };
    if topology(strategy) && matches!(op, "repair_fillet" | "refit_fillet" | "variable_fillet") {
        return Err(bad("topology changes require rebuild_fillet"));
    }
    Ok(vec![strategy.into()])
}

struct Context<'a> {
    prior: &'a Revision,
    key: Key,
    g: &'a Geometry,
    bands: &'a [Band],
    before: &'a Audit,
    thresholds: &'a heal::Thresholds,
    policy: heal::DeltaPolicy<'a>,
    distance: Q,
    gap: Option<Q>,
    has_normals: bool,
    index: assembly::Index,
}
struct Candidate {
    state: Arc<Revision>,
    band: Band,
    report: Value,
    score: [Q; 8],
}
pub(super) fn options(
    g: &Geometry,
    original: &Band,
    opts: &mut Value,
    strategy: &str,
) -> Result<Band> {
    let auto = opts["op"] == "repair_fillet_auto";
    let mut band = original.clone();
    match strategy {
        "project_to_arc" => {
            if band.kind == "variable_radius" {
                return Err(Error::new(
                    "fillet_radius_conflict",
                    "variable radius requires envelope",
                ));
            }
        }
        "project_to_cylinder" => {
            if auto
                && band.sections.iter().any(|s| {
                    s.axis.cross(band.sections[0].axis).length() > parameter_angle(opts).sin()
                })
            {
                return Err(Error::new(
                    "fillet_ambiguous",
                    "not a straight cylindrical band",
                ));
            }
        }
        "constrained_refit" => {
            if opts.get("fit").is_none() {
                opts["fit"] = json!({"method":"tangents","joint_radius":true});
            }
        }
        "adaptive_subdivide" => {
            opts["distribution"] = json!("adaptive");
            opts["min_segments"] = json!(
                band.sections
                    .iter()
                    .map(|s| s.ids.len())
                    .max()
                    .unwrap()
                    .max(opts["min_segments"].as_u64().unwrap_or(0) as usize)
            );
        }
        "local_rebuild" => {
            opts["segments"] = json!(band.sections[0].ids.len() - 1);
        }
        "rolling_ball_rebuild" => (),
        "curvature_blend" => {
            if auto && opts["continuity"] != "g2" {
                return Err(Error::new(
                    "fillet_curvature_conflict",
                    "G2 transition not requested",
                ));
            }
            opts["continuity"] = json!("g2");
        }
        _ => return Err(bad("unknown fillet strategy")),
    }
    if opts["preserve_features"] == true && opts.get("distribution").is_none() {
        opts["distribution"] = json!("preserve_features");
    }
    fitting::apply(g, &mut band, opts)?;
    if opts.get("fit").is_some() {
        let tol = parameter(opts, "radius_tolerance_mm", ONE / num(100))?.min(ONE / num(1000));
        for (station, (source, target)) in original.sections.iter().zip(&band.sections).enumerate()
        {
            for n in source.normals {
                let residual =
                    ((target.center - source.center).dot(n) + target.radius - source.radius).abs();
                if residual > tol {
                    return Err(Error::new("fillet_tangent_conflict","circle fit would move a support plane").details(json!({"station":station,"vertices":source.ids,"offset_mm":residual,"allowed_mm":tol})));
                }
            }
        }
    }

    Ok(band)
}
pub(super) fn check_precision(
    measured: &Value,
    c: &Value,
    radial: Q,
    tangent: Q,
    chord: Q,
) -> Result<()> {
    for side in measured["continuity"]["sides"].as_array().unwrap() {
        if side["unshared_contacts"]
            .as_array()
            .is_some_and(|ids| !ids.is_empty())
        {
            return Err(
                Error::new("fillet_topology_invalid", "unstitched support contact")
                    .details(side.clone()),
            );
        }
    }
    let contact = scalar(&measured["g0_error_mm"])?;
    if contact > ONE / num(1000) {
        return Err(Error::new(
            "fillet_precision_exceeded",
            "contact departs from design boundary",
        )
        .details(json!({"contact_error_mm":contact,"allowed_mm":ONE/num(1000)})));
    }
    if measured["sections"].as_array().unwrap().iter().any(|v| {
        ["coincident_segments", "reversed_segments"]
            .iter()
            .any(|&name| v[name].as_array().is_some_and(|a| !a.is_empty()))
    }) {
        return Err(Error::new(
            "fillet_topology_invalid",
            "reversed or collapsed section interval",
        )
        .details(measured["sections"].clone()));
    }
    let tol = parameter(c, "radius_tolerance_mm", ONE / num(100))?;
    let angle = parameter(c, "tangent_tolerance_deg", MID)?;
    let sag = parameter(c, "chord_tolerance_mm", Q::MAX)?;
    if radial > tol
        || chord > sag
        || (!matches!(c["continuity"].as_str(), Some("g0")) && tangent > angle)
    {
        return Err(Error::new(if tangent>angle{"fillet_tangent_conflict"}else{"fillet_precision_exceeded"},"measured section exceeds requested tolerance").details(json!({"radial_mm":radial,"allowed_mm":tol,"tangent_deg":tangent,"allowed_deg":angle,"chord_mm":chord,"chord_limit_mm":c["chord_tolerance_mm"]})));
    }
    Ok(())
}
impl Context<'_> {
    fn run(&self, original: &Arc<Revision>, strategy: &str, c: &Value) -> Result<Candidate> {
        let mut trial = Session {
            current: original.clone(),
            ..Default::default()
        };
        let mut opts = c.clone();
        let input = self.prior.region.as_ref().unwrap();
        if !topology(strategy) && strategy != "normals_only" {
            let mut locked: BTreeSet<usize> = serde_json::from_value(
                c.get("fixed_vertices")
                    .cloned()
                    .unwrap_or_else(|| json!([])),
            )
            .map_err(bad)?;
            for &id in self.bands[0].sections.iter().flat_map(|s| &s.ids) {
                if !input.free.contains(&id) {
                    locked.insert(id);
                }
            }
            opts["fixed_vertices"] = json!(locked);
        }
        let auto = c["op"] == "repair_fillet_auto";
        let rebuild = topology(strategy);
        let corner = strategy == "corner_blend";
        let sharp = c["op"] == "remove_fillet";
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
        let key = self.key;
        let mut band = self.bands[0].clone();
        if band.kind == "recovered_plane_plane"
            && (!rebuild
                || corner
                || c.get("radius_profile").is_some()
                || c["continuity"] == "g2"
                || sharp)
        {
            return Err(Error::new(
                "fillet_topology_invalid",
                "missing contact rails require constant radius strip reconstruction",
            ));
        }
        if auto && !rebuild {
            let broken = broken_cells(self.g, &band);
            if !broken.is_empty() {
                return Err(Error::new(
                    "fillet_topology_invalid",
                    "interrupted strip requires a topology repair",
                )
                .details(json!({"broken_edges":broken})));
            }
        }
        let mut action = Value::Null;
        let mut encoding = ZERO;
        if corner {
            action = corner::blend(&mut trial, key, self.g, self.bands, c)?;
            encoding = scalar(&action["encoding_max_error_mm"])?;
        } else if strategy != "normals_only" {
            band = options(self.g, &band, &mut opts, strategy)?;
            let (target, rows) = surface::generate(self.g, &band, &opts, rebuild)?;
            band = if rebuild {
                reconstruction::rebuild(&mut trial, key, self.g, &target, &rows)?
            } else {
                project(&mut trial, self.g, &target, &rows)?;
                target
            };
            let src = trial.current.src()?;
            let world = src.world(key.node)?;
            let local = src.geometry(key, &trial.current.changes)?;
            for (section, row) in band.sections.iter().zip(&rows) {
                for (&id, &p) in section.ids.iter().zip(row) {
                    encoding = encoding.max(world.transform_point3(local.points[id]).distance(p));
                }
            }
        } else if c.get("radius_mm").is_some()
            || c.get("radius_profile").is_some()
            || c["continuity"] == "g2"
        {
            return Err(Error::new(
                "fillet_radius_conflict",
                "normal-only correction cannot change design geometry",
            ));
        }
        let shading = if !corner && (self.has_normals || strategy == "normals_only") {
            let mode = c["normal_mode"]
                .as_str()
                .unwrap_or(if sharp { "area" } else { "analytic" });
            normals::fix(&mut trial, key, &band, mode)?
        } else {
            Value::Null
        };
        if !trial.current.view.constraints.is_empty() {
            trial.current.check_constraints()?;
        }
        if !trial.current.paths.is_empty() {
            let mut validation = Session {
                current: trial.current.clone(),
                ..Default::default()
            };
            validation.remap_paths(self.prior)?;
        }
        self.index
            .protect_seams(self.prior, &trial.current, &[key])?;
        let (after, gap) = measure(&trial.current, key, self.thresholds, &self.index)?;
        audit(self.before, &after)?;
        let mut delta = self
            .policy
            .diff(self.prior, &trial.current, self.before, &after)
            .map_err(|e| {
                let excess = e
                    .details
                    .as_ref()
                    .and_then(|d| d.pointer("/actual/max_displacement_mm"))
                    .is_some_and(|v| scalar(v).is_ok_and(|x| x > self.distance));
                let code = if excess {
                    "fillet_displacement_exceeded"
                } else if e.code == "repair_budget_exceeded" {
                    "fillet_budget_exceeded"
                } else {
                    "fillet_attribute_conflict"
                };
                Error::new(code, e.message.clone()).details(json!(e))
            })?;
        let g = geometry(&trial.current, key)?;
        if rebuild {
            stitch::check(self.g, &g)?;
        }
        if corner {
            let by_face: BTreeMap<_, _> = g
                .faces
                .iter()
                .copied()
                .enumerate()
                .map(|(i, f)| (f, i))
                .collect();
            for set in std::iter::once(&mut band.faces).chain(&mut band.supports) {
                *set = set
                    .iter()
                    .filter_map(|&i| by_face.get(&self.g.faces[i]).copied())
                    .collect();
            }
        }
        if delta["removed_vertices"] != 0 {
            for (flag, prefix) in [
                ("preserve_uv", "/attributes/TEXCOORD_"),
                ("preserve_skin", "/attributes/WEIGHTS_"),
                ("preserve_morph", "/targets/"),
            ] {
                if c[flag] == true
                    && delta["attributes"]["streams"]
                        .as_object()
                        .unwrap()
                        .keys()
                        .any(|k| k.starts_with(prefix))
                {
                    return Err(Error::new(
                        "fillet_attribute_conflict",
                        format!("{flag} forbids discarding source rows"),
                    ));
                }
            }
        }
        if let Some(d) = gap
            && d < parameter(c, "min_clearance_mm", ZERO)?
        {
            return Err(
                Error::new("fillet_radius_too_large", "assembly clearance violated")
                    .details(json!({"measured_mm":d,"minimum_mm":c["min_clearance_mm"]})),
            );
        }
        if let Some(ids) = c["fixed_vertices"].as_array() {
            for id in ids {
                let i = id.as_u64().ok_or_else(|| bad("fixed vertex index"))? as usize;
                if i >= self.g.points.len()
                    || g.removed.contains(&i)
                    || g.points[i] != self.g.points[i]
                {
                    return Err(Error::new(
                        "fillet_displacement_exceeded",
                        "fixed station changed or removed",
                    )
                    .details(json!({"vertex":i})));
                }
            }
        }
        let moved = delta["scope"]["moved_vertices"].as_array().unwrap().len();
        delta["moved_vertices"] = json!(moved);
        let displacement = scalar(&delta["max_displacement_mm"])?;
        let mut measured = if sharp {
            json!({"surface":"sharp_support_intersection"})
        } else {
            diagnostics::measure(&g, &band)?
        };
        if corner {
            measured["corner"] = action.clone();
        }
        measured["audit"] = summary(&after);
        measured["attributes"] =
            attributes::measure(&trial.current, key, &g, &band, self.g.points.len())?;
        measured["clearance_mm"] = json!(gap);
        measured["encoding_max_error_mm"] = json!(encoding);
        if !sharp {
            measured["shading"] = normals::inspect(&trial.current, key, &band)?;
        }
        let radial = parameter(
            &measured,
            if band.kind == "curvature_blend" {
                "profile_max_error_mm"
            } else {
                "radius_max_error_mm"
            },
            ZERO,
        )?;
        let tangent = parameter(&measured, "tangent_error_deg", ZERO)?;
        let chord = parameter(
            if corner { &action } else { &measured },
            "chord_error_mm",
            ZERO,
        )?;
        if !corner && !sharp {
            check_precision(&measured, c, radial, tangent, chord)?;
        }
        let topology = delta["topology_changed"] == true;
        let changes = [
            "added_faces",
            "removed_faces",
            "added_vertices",
            "removed_vertices",
        ]
        .iter()
        .map(|&k| delta[k].as_u64().unwrap())
        .sum::<u64>();
        let volume = if delta["volume_change_mm3"].is_null() {
            ZERO
        } else {
            scalar(&delta["volume_change_mm3"])?.abs()
        };
        let gap_change = self.gap.zip(gap).map_or(ZERO, |(a, b)| (a - b).abs());
        let quality = if measured["mesh"]["max_aspect_ratio"].is_null() {
            ONE
        } else {
            scalar(&measured["mesh"]["max_aspect_ratio"])?
        };
        let score = [
            radial,
            tangent,
            displacement,
            num(delta["removed_vertices"].as_u64().unwrap()),
            num(changes),
            chord * quality,
            volume,
            gap_change,
        ];
        let report = json!({"strategy":strategy,"after":measured,"changes":delta,"action":action,"normal_repair":shading,
            "preservation":{"topology":!topology,"uv":delta["attributes"]["uv_rows_changed"]==0,"skin":delta["attributes"]["weight_rows_changed"]==0,"morph":!topology,"materials":delta["attributes"]["material_changed"]==false,"scope":"retained rows; see changes.attributes for transfers"},
            "unverified":["animated poses","continuous minimum wall thickness","export format rounding"]});
        Ok(Candidate {
            state: trial.current,
            band,
            report,
            score,
        })
    }
}
pub(super) fn parameter_angle(c: &Value) -> Q {
    c.get("tangent_tolerance_deg")
        .map_or(MID, |x| scalar(x).expect("validated tangent tolerance"))
        .to_radians()
}

pub(super) fn choose(
    session: &mut Session,
    key: Key,
    g: &Geometry,
    bands: &[Band],
    id: &str,
    rev: &str,
    c: &Value,
) -> Result<Value> {
    let auto = c["op"] == "repair_fillet_auto";
    let (limits, distance) = budget(c)?;
    for name in [
        "radius_tolerance_mm",
        "tangent_tolerance_deg",
        "chord_tolerance_mm",
        "min_clearance_mm",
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
    let thresholds:heal::Thresholds=serde_json::from_value(json!({"max_edge_mm":c["max_edge_mm"],"max_aspect":c["max_aspect_ratio"],"min_wall_mm":c["min_wall_mm"]})).map_err(bad)?;
    let index = assembly::Index::new(&session.current, std::iter::once(key))?;
    let (start, gap) = measure(&session.current, key, &thresholds, &index)?;
    let ctx = Context {
        prior: &session.current,
        key,
        g,
        bands,
        before: &start,
        thresholds: &thresholds,
        policy: heal::DeltaPolicy::fillet(
            key,
            &limits,
            c["allow_deforming_topology"] == true,
            c["allow_drop_attributes"] == true,
        ),
        distance,
        gap,
        index,
        has_normals: normals::available(&session.current, key)?,
    };
    let mut before = diagnostics::measure(g, &bands[0])?;
    before["audit"] = summary(&start);
    before["clearance_mm"] = json!(ctx.gap);
    before["attributes"] =
        attributes::measure(&session.current, key, g, &bands[0], g.points.len())?;
    before["shading"] = inspect_shading(&session.current, key, &bands[0])?;
    let mut best: Option<Candidate> = None;
    let mut tied = false;
    let mut candidates = vec![];
    for strategy in strategies(c)? {
        match ctx.run(&session.current, &strategy, c) {
            Err(e) if auto => {
                candidates.push(json!({"strategy":strategy,"accepted":false,"error":e}))
            }
            Err(e) => return Err(e),
            Ok(candidate) => {
                candidates.push(json!({"strategy":strategy,"accepted":true,"score":candidate.score,"changes":candidate.report["changes"]}));
                match &best {
                    Some(b) if candidate.score == b.score => {
                        if candidate.state.src()?.encode(&candidate.state.changes)?.0
                            != b.state.src()?.encode(&b.state.changes)?.0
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
    let mut result = json!({"key":key,"revision":rev,"fillet_id":id,"before":before,"committed":false,"candidates":candidates,
        "score_order":["radial_mm","tangent_deg","displacement_mm","removed_vertices","topology_changes","chord_mm_times_aspect","absolute_volume_delta_mm3_if_closed","clearance_delta_mm_if_present"]});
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
    let preview = c["preview_only"] == true;
    if let Some(opts) = c.get("visualization") {
        let mut trial = Session {
            current: winner.state.clone(),
            ..Default::default()
        };
        result["visualization"] = visual::compare(
            &session.current,
            &bands[0],
            &mut trial,
            key,
            &winner.band,
            opts,
        )?;
        for (path, data) in trial.staged {
            session.stage(path, data)?;
        }
    }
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
