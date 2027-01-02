//! Read-only operation planning in source-slot space. Never publish a trial.
use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    path: Option<PathBuf>,
    operation: Option<String>,
    command: Option<Value>,
    key: Option<Key>,
    target_format: Option<String>,
    #[serde(default)]
    strict: bool,
    allow_loss: Option<Vec<String>>,
}

pub(super) const FORMATS: &[&str] = &["json", "mgb", "glb", "gltf", "obj", "stl", "ply"];
pub(super) const LOSSES: &[&str] = &[
    "source_vertices",
    "attribute_rounding",
    "opaque_interpolation",
    "native_preview",
    "unverified_transfer",
    "source_layout",
    "hierarchy",
    "attributes",
    "materials",
    "animations",
    "skins",
    "cameras",
    "morph_targets",
    "metadata",
    "linear_maps",
    "binary32",
];

// Report the cumulative exposure of publishing this revision, not just the last edit.
fn losses(rev: &Revision, exchange: &Value, preview: bool) -> Result<BTreeSet<String>> {
    let mut ids = BTreeSet::new();
    if preview && rev.native.is_some() {
        ids.insert("native_preview".into());
    }
    for id in exchange["loss_ids"].as_array().into_iter().flatten() {
        ids.insert(id.as_str().unwrap().to_owned());
    }
    for (&key, patch) in &rev.changes {
        let top = &patch.topology;
        if top
            .rounded
            .values()
            .any(|rows| rows.iter().any(|v| !top.removed.contains(v)))
        {
            ids.insert("attribute_rounding".into());
        }
        if top.added.is_empty() && top.removed.is_empty() {
            continue;
        }
        let src = rev.src()?;
        let count = src.triangle_streams(key)?.0.count;
        if top.removed.range(..count).next().is_some() {
            ids.insert("source_vertices".into());
        }
        if top
            .added
            .iter()
            .enumerate()
            .any(|(i, v)| !top.removed.contains(&(i + count)) && !v.bary.to_array().contains(&ONE))
        {
            for (path, stream) in src.attributes(key, count)? {
                if stream.normalized {
                    ids.insert("attribute_rounding".into());
                }
                if path.starts_with("/attributes/_") {
                    ids.insert("opaque_interpolation".into());
                }
            }
        }
    }
    Ok(ids)
}

fn authorize(
    report: &mut Value,
    ids: BTreeSet<String>,
    strict: bool,
    allow: Option<&[String]>,
) -> Result<()> {
    let mut permitted = BTreeSet::new();
    for id in allow.into_iter().flatten() {
        if !LOSSES.contains(&id.as_str()) || !permitted.insert(id.as_str()) {
            return Err(bad(format!("unknown or duplicate allow_loss ID {id}")));
        }
    }
    report["lossless_save"] = json!(ids.is_empty());
    report["loss_ids"] = json!(ids);
    let blocked: Vec<_> = ids
        .iter()
        .filter(|id| !permitted.contains(id.as_str()))
        .collect();
    report["strict_ok"] = json!(blocked.is_empty());
    if (strict || allow.is_some()) && !blocked.is_empty() {
        report["blocked_loss_ids"] = json!(blocked);
        report["parameter"] = json!("allow_loss");
        return Err(
            Error::new("operation_loss", "unapproved operation or delivery losses")
                .details(report.take()),
        );
    }
    Ok(())
}

pub(super) fn authorize_save(
    rev: &Revision,
    report: &mut Value,
    strict: bool,
    allow: Option<&[String]>,
) -> Result<()> {
    let ids = losses(rev, &report["exchange"], true)?;
    authorize(report, ids, strict, allow)
}

pub(super) fn needs_region(name: &str) -> bool {
    matches!(
        name,
        "move"
            | "set_positions"
            | "mesh_edit"
            | "retopology"
            | "rebuild"
            | "adaptive_refine"
            | "restore_region"
            | "repair"
            | "repair_auto"
            | "heal_mesh"
            | "propose_repair"
            | "fit"
    ) || fillet::edits(name)
}

fn category(path: &str) -> &'static str {
    if path.starts_with("/targets/") {
        return "morph";
    }
    match path.rsplit('/').next().unwrap() {
        "POSITION" => "positions",
        "NORMAL" => "normals",
        "TANGENT" => "tangents",
        n if n.starts_with("TEXCOORD_") => "uv",
        n if n.starts_with("COLOR_") => "colors",
        n if n.starts_with("JOINTS_") || n.starts_with("WEIGHTS_") => "skin_weights",
        _ => "custom",
    }
}

#[derive(Default)]
struct Scope {
    present: BTreeSet<&'static str>,
    normalized: BTreeSet<&'static str>,
    vertices: usize,
    triangles: usize,
    indexed: usize,
    bindings: usize,
    stream_bytes: u128,
    shared: bool,
    unsupported: Vec<Value>,
}
impl Scope {
    fn inspect(rev: &Revision, key: Option<Key>) -> Result<Self> {
        let src = rev.src()?;
        let doc = &src.doc;
        let mut scope = Self::default();
        let mut uses = BTreeMap::<u64, usize>::new();
        for n in doc["nodes"].as_array().into_iter().flatten() {
            if let Some(mesh) = n["mesh"].as_u64() {
                *uses.entry(mesh).or_default() += 1;
            }
        }
        let keys = if let Some(k) = key {
            vec![k]
        } else {
            asset::keys(src)?
        };
        let mut checked = asset::Checked::default();
        for k in keys {
            let patch = rev.changes.get(&k);
            let (count, vertices, triangles, indexed) = match checked.inspect(src, k, patch) {
                Ok(v) => v,
                Err(e) => {
                    scope.unsupported.push(json!({"key":k,"reason":e.message}));
                    continue;
                }
            };
            let (mesh, p) = src.binding(k)?;
            scope.shared |= uses[&(mesh as u64)] > 1;
            scope.bindings += 1;
            scope.vertices += vertices;
            scope.triangles += triangles;
            scope.indexed += usize::from(indexed);
            if p.get("material").is_some() || patch.is_some_and(|p| p.material.is_some()) {
                scope.present.insert("materials");
            }
            let streams = src.attributes(k, count)?;
            glb::stream::skin_sets(&streams)?;
            for (path, a) in streams {
                scope.present.insert(category(&path));
                if a.normalized {
                    scope.normalized.insert(category(&path));
                }
                scope.stream_bytes += vertices as u128 * a.size as u128;
            }
        }
        if doc["animations"]
            .as_array()
            .is_some_and(|clips| !clips.is_empty())
        {
            scope.present.insert("animation");
        }
        if let Some(project) = &rev.native {
            if project.doc["materials"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
            {
                scope.present.insert("materials");
            }
            if project.doc["morphs"]
                .as_array()
                .is_some_and(|items| !items.is_empty())
            {
                scope.present.insert("morph");
            }
        }
        if scope.shared {
            scope.present.insert("shared_instances");
        }
        Ok(scope)
    }

    fn resources(&self, rev: &Revision) -> Result<Value> {
        // Logical dense geometry only: no allocator, image, BVH or peak-RSS assumptions.
        let geometry = self.vertices as u128 * size_of::<V3>() as u128
            + self.triangles as u128 * size_of::<[usize; 3]>() as u128;
        Ok(
            json!({"basis":"selected instance bindings; one dense geometry, not peak memory or elapsed time",
            "source_mgb_bytes":rev.src()?.bytes.len(),"bindings":self.bindings,"indexed_bindings":self.indexed,
            "vertices":self.vertices,"triangles":self.triangles,"geometry_bytes":geometry,
            "vertex_stream_bytes":self.stream_bytes,"selected_vertices":rev.region.as_ref().map(|r|r.selected.len()),
            "unlocked_vertices":rev.region.as_ref().map(|r|r.free.len())}),
        )
    }

    fn preservation(
        &self,
        name: &str,
        command: &Value,
        topology: bool,
        target: &str,
        lost: &Value,
    ) -> Value {
        let static_mesh = matches!(target, "obj" | "stl" | "ply");
        let local = matches!(
            name,
            "asset_edit"
                | "move"
                | "set_positions"
                | "mesh_edit"
                | "repair"
                | "rebuild"
                | "retopology"
                | "adaptive_refine"
                | "heal_mesh"
                | "restore_region"
        ) || fillet::edits(name);
        let mut edits = BTreeSet::new();
        for e in command["edits"].as_array().into_iter().flatten() {
            edits.insert(match e["kind"].as_str() {
                Some("attribute") => category(e["name"].as_str().unwrap()),
                Some("recalculate_normals") => "normals",
                Some("skin" | "rebind_skin") => "skin_weights",
                Some("material") => "materials",
                Some("morph") => "morph",
                _ => "uv",
            });
        }
        let mut out = json!({});
        for field in [
            "positions",
            "normals",
            "tangents",
            "uv",
            "colors",
            "skin_weights",
            "morph",
            "custom",
            "animation",
            "materials",
            "shared_instances",
        ] {
            let removed = lost
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|n| match n {
                    "skins" => field == "skin_weights",
                    "morph_targets" => field == "morph",
                    "animations" => field == "animation",
                    "materials" => field == "materials",
                    "nodes" | "scenes" => field == "shared_instances",
                    _ => category(n) == field,
                });
            out[field] = json!(if !self.present.contains(field) {
                "absent"
            } else if removed {
                "lost_or_reconstructed"
            } else if static_mesh && field == "positions" {
                "world_baked"
            } else if matches!(name, "native_edit" | "solve_constraints") {
                "reevaluated"
            } else if field == "shared_instances" && local {
                "copy_on_write"
            } else if name == "node_edit" && field == "shared_instances" {
                "action_dependent"
            } else if fillet::edits(name) && matches!(field, "normals" | "tangents") {
                "may_be_recomputed"
            } else if fillet::edits(name)
                && field == "positions"
                && command["strategy"] == "normals_only"
            {
                "preserved"
            } else if edits.contains(field) {
                "edited"
            } else if name == "asset_edit"
                && command.is_null()
                && !matches!(field, "positions" | "animation")
            {
                "edit_dependent"
            } else if matches!(field, "animation" | "shared_instances" | "materials") {
                "preserved"
            } else if topology && field == "custom" {
                "nearest_corner_on_insertion"
            } else if topology && self.normalized.contains(field) {
                "transfer_may_round"
            } else if topology {
                "transfer_or_remap"
            } else if local && field == "positions" && name != "asset_edit" {
                "edited"
            } else {
                "preserved"
            });
        }
        out
    }
}

impl Request {
    pub(super) fn run(self, session: &Session) -> Result<Value> {
        let command = self.command.as_ref().unwrap_or(&Value::Null);
        let op = command["op"].as_str();
        let name = self
            .operation
            .as_deref()
            .or(op)
            .ok_or_else(|| bad("provide operation or command.op"))?;
        if self.command.is_some() && op != Some(name) {
            return Err(bad("command.op must match operation"));
        }
        let info = discovery::operation(name)?;
        let parsed = self
            .command
            .as_ref()
            .map(alignment::parse_command)
            .transpose()?;
        let mut isolated = Session::default();
        let s = if let Some(path) = &self.path {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                isolated.native_open(path.clone())?;
            } else {
                Arc::make_mut(&mut isolated.current).source =
                    Some(Arc::new(glb::Source::open(path)?));
            }
            &isolated
        } else {
            session
        };
        let rev = &s.current;
        let native = rev.native.is_some();
        let region = rev.region.as_ref();
        let region_op = needs_region(name);
        let fillet = fillet::OPS.contains(&name);
        let selection = fillet && matches!(command["scope"].as_str(), Some("selection" | "local"));
        let cmd_key: Option<Key> = command
            .get("key")
            .map(|k| serde_json::from_value(k.clone()).map_err(bad))
            .transpose()?;
        let bound = cmd_key.or_else(|| {
            region
                .filter(|_| region_op || selection || fillet && self.key.is_none())
                .map(|r| r.key)
        });
        if self.key.zip(bound).is_some_and(|(k, b)| k != b) {
            return Err(bad("key conflicts with command or active region"));
        }
        let key = self.key.or(bound);
        let scope = Scope::inspect(rev, key)?;
        let path_format = command
            .get("path")
            .and_then(Value::as_str)
            .filter(|_| matches!(name, "save" | "native_save" | "finish_asset"))
            .map(|p| {
                Path::new(p)
                    .extension()
                    .and_then(|s| s.to_str())
                    .ok_or_else(|| bad("missing save extension"))
            })
            .transpose()?;
        if self
            .target_format
            .as_deref()
            .zip(path_format)
            .is_some_and(|(a, b)| !a.eq_ignore_ascii_case(b))
        {
            return Err(bad("target_format conflicts with command.path"));
        }
        let target = self
            .target_format
            .as_deref()
            .or(path_format)
            .unwrap_or(if native && !matches!(name, "save" | "finish_asset") {
                "json"
            } else {
                "mgb"
            })
            .to_ascii_lowercase();
        if !FORMATS.contains(&target.as_str()) {
            return Err(bad(format!("unknown target_format {target}")));
        }
        let mut reasons = vec![];
        if name == "runtime_asset" {
            if let Some(action) = command.get("action").and_then(Value::as_str) {
                if !exchange::game::is_tool(action) {
                    return Err(bad(format!("unknown runtime_asset action {action}")));
                }
                if self.path.as_deref().is_some_and(|path| {
                    command["path"]
                        .as_str()
                        .is_none_or(|p| Path::new(p) != path)
                }) {
                    return Err(bad("runtime_asset input must match query path"));
                }
            }
            if self.path.is_none() || native {
                reasons.push("runtime_asset requires an independent exchange file path");
            }
        }
        if !native
            && (name.starts_with("native_")
                || matches!(name, "validate" | "solve_constraints")
                || target == "json")
        {
            reasons.push("native JSON project required");
        }
        if native && (matches!(name, "node_edit" | "asset_edit") || fillet::edits(name)) {
            reasons.push("use native_edit for part, material and instance fields; edit evaluated streams after export");
        }
        if (name == "native_save" && target != "json")
            || (matches!(name, "save" | "finish_asset") && target == "json")
        {
            reasons.push("use native_save for JSON and save for an exchange asset");
        }
        if (key.is_some() || region_op || name == "asset_edit") && scope.bindings == 0 {
            reasons.push("no editable triangle binding in scope");
        }
        if (fillet::edits(name)
            || matches!(
                name,
                "mesh_edit"
                    | "retopology"
                    | "rebuild"
                    | "adaptive_refine"
                    | "heal_mesh"
                    | "propose_repair"
            ))
            && scope.indexed == 0
        {
            reasons.push("requires indexed triangles");
        }
        if name == "asset_edit"
            && scope
                .present
                .iter()
                .all(|k| matches!(*k, "positions" | "shared_instances" | "animation"))
            && rev.src()?.doc["materials"]
                .as_array()
                .is_none_or(Vec::is_empty)
        {
            reasons.push("no editable attribute or material slot; use move for positions");
        }
        let mut supported = reasons.is_empty();
        if fillet && command.get("visualization").is_some() {
            reasons.push("omit visualization for a CPU-only operation support trial");
        }
        if region_op && region.is_none_or(|r| r.free.is_empty()) {
            reasons.push("select an unlocked region with region or selector_apply");
        }
        if (selection || fillet && region_op) && region.is_none_or(|r| Some(r.key) != key) {
            reasons.push("select a matching fillet region");
        } else if fillet && key.is_none() {
            reasons.push("provide a primitive key or an active region");
        }
        let mut trial = None;
        let mut failure = None;
        let mut topology = info["changes_topology"] == true;
        if let Some(parsed) = parsed
            && reasons.is_empty()
            && discovery::previewable(name)
        {
            let mut state = s.trial();
            match state.execute(command, parsed, false) {
                Ok(effect) => {
                    if fillet::edits(name) {
                        if command["preview_only"] == true {
                            topology = false;
                        } else if effect["committed"] != true {
                            reasons.push("trial did not commit; inspect fillet candidates");
                        } else if let Some(preserved) = effect["preservation"]["topology"].as_bool()
                        {
                            topology = !preserved;
                        }
                    }
                    if matches!(name, "native_edit" | "solve_constraints") {
                        topology = effect["rebind_required"] == true;
                    }
                    if name == "mesh_edit"
                        && matches!(
                            command["action"]["kind"].as_str(),
                            Some(
                                "repair_uv"
                                    | "repair_positions"
                                    | "repair_weights"
                                    | "edge_slide"
                                    | "stroke"
                            )
                        )
                    {
                        topology = false;
                    }
                    trial = Some(state);
                }
                Err(e) => {
                    supported = false;
                    reasons.push("command trial rejected; inspect failure");
                    failure = Some(e);
                }
            }
        }
        let after = trial.as_ref().map_or(rev, |s| &s.current);
        let mut resources = scope.resources(rev)?;
        let mut export = Value::Null;
        if !matches!(target.as_str(), "json" | "mgb") && supported {
            let path = PathBuf::from("asset").with_extension(&target);
            let (bytes, _) = after.src()?.encode(&after.changes)?;
            let package = exchange::package(bytes, &path)?;
            resources["encoded_output_bytes"] =
                json!(package.files.iter().map(|(_, b)| b.len()).sum::<usize>());
            export = package.report;
        } else if target == "mgb" && supported {
            let src = after.src()?;
            resources["encoded_output_bytes"] = json!(if after.changes.is_empty() {
                src.bytes.len()
            } else {
                src.encode(&after.changes)?.0.len()
            });
        } else if target == "json" && supported {
            resources["encoded_output_bytes"] = json!(after.project()?.bytes()?.len());
        }
        let mut ids = losses(after, &export, target != "json")?;
        if name == "node_edit" && command["action"]["kind"] == "delete" {
            ids.insert("hierarchy".into());
        }
        if topology && trial.is_none() && !matches!(name, "native_edit" | "solve_constraints") {
            ids.insert("unverified_transfer".into());
        }
        let preservation = scope.preservation(
            name,
            command,
            topology,
            &target,
            &export["attributes"]["lost_or_reconstructed"],
        );
        let added = after
            .changes
            .values()
            .map(|p| p.topology.added.len())
            .sum::<usize>();
        let removed = after
            .changes
            .values()
            .map(|p| p.topology.removed.len())
            .sum::<usize>();
        let mut report = json!({"requested_operation":name,"supported":supported,"ready":reasons.is_empty(),"reasons":reasons,
            "checked":if trial.is_some(){"disposable_trial"}else if failure.is_some(){"rejected_trial"}else{"structural"},"committed":false,
            "asset_type":if native {"native_json"}else{"mgb_working_scene"},"key":key,"target_format":target,
            "preconditions":info["preconditions"],"postconditions":info["postconditions"],"side_effects":info["side_effects"],
            "undoable":info["undoable"],"previewable":info["previewable"],"changes_topology":topology,
            "vertex_numbering":if matches!(target.as_str(),"stl"|"obj"|"ply") {"flattened"}else if removed!=0 {"compact_on_save"}else if added!=0 {"append_source_slots"}else if topology {"may_change"}else{"preserved"},
            "added_slots":added,"removed_slots":removed,"attribute_preservation":preservation,
            "resource_estimate":resources,"unsupported_bindings":scope.unsupported,"recovery_actions":info["recovery_actions"],
            "precision":"Q127.128 working geometry; exchange.precision measures output conversion"});
        if !export.is_null() {
            report["exchange"] = export;
        }
        if let Some(e) = failure {
            report["failure"] = json!(e);
        }
        let strict = self.strict || name == "save" && command["strict"] == true;
        if strict && !reasons.is_empty() {
            return Err(Error::new(
                "operation_unavailable",
                "operation prerequisites or trial failed",
            )
            .details(report));
        }
        let command_allow: Option<Vec<String>> = command
            .get("allow_loss")
            .filter(|_| name == "save")
            .map(|v| serde_json::from_value(v.clone()).map_err(bad))
            .transpose()?;
        if let Some(allowed) = command_allow.as_deref() {
            authorize(&mut report, ids.clone(), strict, Some(allowed))?;
        }
        if self.allow_loss.is_some() || command_allow.is_none() || self.strict {
            authorize(&mut report, ids, strict, self.allow_loss.as_deref())?;
        }
        if !supported {
            report["strict_ok"] = json!(false);
            report["lossless_save"] = Value::Null;
        }
        Ok(report)
    }
}
