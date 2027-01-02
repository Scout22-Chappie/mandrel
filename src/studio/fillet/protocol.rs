//! Fillet commands share Studio's serde schema projection and transaction log.
use super::*;
use serde_json::Number;

pub(in crate::studio) const OPS: &[&str] = &[
    "detect_fillet",
    "analyze_fillet",
    "analyze_curvature",
    "repair_fillet",
    "refit_fillet",
    "rebuild_fillet",
    "replace_fillet",
    "remove_fillet",
    "variable_fillet",
    "blend_corner",
    "repair_fillet_auto",
];

pub(in crate::studio) fn edits(name: &str) -> bool {
    OPS.contains(&name)
        && !matches!(
            name,
            "detect_fillet" | "analyze_fillet" | "analyze_curvature"
        )
}

pub(in crate::studio) fn topology(name: &str) -> bool {
    matches!(
        name,
        "rebuild_fillet"
            | "replace_fillet"
            | "remove_fillet"
            | "blend_corner"
            | "repair_fillet_auto"
    )
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::studio) enum Op {
    DetectFillet(Box<Inspection>),
    AnalyzeFillet(Box<Inspection>),
    AnalyzeCurvature {
        key: Option<Key>,
        primitives: Option<Vec<Companion>>,
        local_margin_mm: Option<Number>,
        scope: Option<Scope>,
        revision: Option<String>,
    },
    RepairFillet(Box<Edit>),
    RefitFillet(Box<Edit>),
    RebuildFillet(Box<Edit>),
    ReplaceFillet(Box<Edit>),
    RemoveFillet(Box<Edit>),
    VariableFillet(Box<Edit>),
    BlendCorner(Box<Edit>),
    RepairFilletAuto(Box<Edit>),
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::studio) struct Inspection {
    primitives: Option<Vec<Companion>>,
    local_margin_mm: Option<Number>,
    recovery: Option<Recovery>,
    key: Option<Key>,
    scope: Option<Scope>,
    fillet_id: Option<String>,
    revision: Option<String>,
    include_concave: Option<bool>,
    include_convex: Option<bool>,
    include_damaged: Option<bool>,
    detection_tolerance_mm: Option<Number>,
    radius_mm: Option<Number>,
    fit: Option<Fit>,
    visualization: Option<Visualization>,
}

// Retain decimal tokens until the respective fixed-point solver consumes them.
// A Q serialized as a report number is not an exact input round trip.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::studio) struct Edit {
    primitives: Option<Vec<Companion>>,
    local_margin_mm: Option<Number>,
    recovery: Option<Recovery>,
    key: Option<Key>,
    scope: Option<Scope>,
    fillet_id: Option<String>,
    revision: Option<String>,
    detection_tolerance_mm: Option<Number>,
    include_concave: Option<bool>,
    include_convex: Option<bool>,
    include_damaged: Option<bool>,
    preview_only: Option<bool>,
    fit: Option<Fit>,
    visualization: Option<Visualization>,
    strategy: Option<Strategy>,
    allowed_strategies: Option<Vec<Strategy>>,
    method: Option<Method>,
    normal_mode: Option<NormalMode>,
    allow_topology_change: Option<bool>,
    allow_deforming_topology: Option<bool>,
    allow_drop_attributes: Option<bool>,
    preserve_features: Option<bool>,
    preserve_topology: Option<bool>,
    preserve_uv: Option<bool>,
    preserve_skin: Option<bool>,
    preserve_morph: Option<bool>,
    radius_mode: Option<RadiusMode>,
    radius_mm: Option<Number>,
    radius_profile: Option<Vec<Station>>,
    interpolation: Option<Interpolation>,
    lock_endpoints: Option<bool>,
    continuity: Option<Continuity>,
    distribution: Option<Distribution>,
    fixed_vertices: Option<Vec<usize>>,
    feature_vertices: Option<Vec<usize>>,
    weights: Option<Weights>,
    boundary: Option<Vec<usize>>,
    boundary_width: Option<usize>,
    corner_faces: Option<Vec<usize>>,
    min_segments: Option<usize>,
    max_segments: Option<usize>,
    segments: Option<usize>,
    chord_tolerance_mm: Option<Number>,
    normal_tolerance_deg: Option<Number>,
    radius_tolerance_mm: Option<Number>,
    tangent_tolerance_deg: Option<Number>,
    max_edge_mm: Option<Number>,
    max_aspect_ratio: Option<Number>,
    max_displacement_mm: Option<Number>,
    min_wall_mm: Option<Number>,
    min_clearance_mm: Option<Number>,
    budget: Option<Budget>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::studio) struct Companion {
    pub(super) key: Key,
    pub(super) vertices: Vec<usize>,
}
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recovery {
    pub(super) support_faces: Option<[usize; 2]>,
    pub(super) fragment_faces: Option<Vec<usize>>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Fit {
    method: Option<FitMethod>,
    centers_mm: Option<Vec<[Number; 3]>>,
    weights: Option<Vec<Number>>,
    iterations: Option<usize>,
    convergence_mm: Option<Number>,
    outlier_mm: Option<Number>,
    joint_radius: Option<bool>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Visualization {
    directory: PathBuf,
    adapter: Option<Hardware>,
    size: Option<usize>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Station {
    t: Number,
    radius_mm: Number,
    derivative: Option<Number>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Weights {
    radius: Option<Number>,
    tangent: Option<Number>,
    curvature: Option<Number>,
    displacement: Option<Number>,
    spacing: Option<Number>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Budget {
    max_added_vertices: Option<usize>,
    max_removed_vertices: Option<usize>,
    max_added_faces: Option<usize>,
    max_removed_faces: Option<usize>,
    max_displacement_mm: Option<Number>,
    max_area_change_mm2: Option<Number>,
    max_volume_change_mm3: Option<Number>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::studio) enum Scope {
    Local,
    Primitive,
    Selection,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Hardware {
    Hardware,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum FitMethod {
    ThreePoint,
    LeastSquares,
    Robust,
    Endpoints,
    Tangents,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum NormalMode {
    Analytic,
    Cylinder,
    Sphere,
    Fitted,
    Area,
    Angle,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Strategy {
    NormalsOnly,
    ProjectToArc,
    ProjectToCylinder,
    ConstrainedRefit,
    AdaptiveSubdivide,
    LocalRebuild,
    RollingBallRebuild,
    CornerBlend,
    CurvatureBlend,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Method {
    Auto,
    Sphere,
    RollingBall,
    Setback,
    MultiBoundary,
    Coons,
    Hermite,
    Bicubic,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RadiusMode {
    Infer,
    Fixed,
    Constant,
    Profile,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Interpolation {
    Linear,
    MonotoneCubic,
    Hermite,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Continuity {
    G0,
    G1,
    G2,
}
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Distribution {
    PreserveAngle,
    UniformAngle,
    UniformArc,
    Adaptive,
    PreserveFeatures,
}

impl Op {
    pub(in crate::studio) fn run(self, session: &mut Session) -> Result<Value> {
        fn omit_absent(value: &mut Value) {
            match value {
                Value::Object(m) => m.retain(|_, v| {
                    omit_absent(v);
                    !v.is_null()
                }),
                Value::Array(a) => a.iter_mut().for_each(omit_absent),
                _ => (),
            }
        }
        let mut command = serde_json::to_value(self).map_err(bad)?;
        omit_absent(&mut command);
        super::execute(session, command)
    }
}

fn permitted(name: &str, field: &str) -> bool {
    match field {
        "strategy" => name == "repair_fillet",
        "allowed_strategies" => name == "repair_fillet_auto",
        "boundary" | "boundary_width" | "corner_faces" => {
            matches!(
                name,
                "blend_corner" | "rebuild_fillet" | "repair_fillet_auto"
            )
        }
        "method" => matches!(
            name,
            "blend_corner" | "rebuild_fillet" | "replace_fillet" | "repair_fillet_auto"
        ),
        _ => true,
    }
}

pub(in crate::studio) fn validate_fields(name: &str, command: &Value) -> Result<()> {
    // An explicit null must never turn a requested lock, ID or budget into an omitted field.
    fn check(value: &Value) -> Result<()> {
        if let Some(object) = value.as_object() {
            for (field, item) in object {
                if item.is_null() {
                    return Err(bad(format!("unexpected null for {field}"))
                        .details(json!({"parameter":field,"actual":null})));
                }
                check(item)?;
            }
        } else if let Some(items) = value.as_array() {
            for item in items {
                check(item)?;
            }
        }
        Ok(())
    }
    check(command)?;
    for field in command.as_object().unwrap().keys() {
        if !permitted(name, field) {
            return Err(bad(format!("unknown field `{field}` for {name}")));
        }
    }
    if let Some(method) = command["method"].as_str()
        && (name == "replace_fillet" && method != "rolling_ball"
            || name == "rebuild_fillet"
                && !matches!(method, "rolling_ball" | "coons" | "hermite" | "bicubic"))
    {
        return Err(bad(format!("method {method} does not apply to {name}")));
    }
    if name == "replace_fillet" && command.get("radius_mm").is_none() {
        return Err(Error::new(
            "fillet_invalid_radius",
            "missing field `radius_mm`",
        ));
    }
    if name == "variable_fillet" && command.get("radius_profile").is_none() {
        return Err(Error::new(
            "fillet_radius_conflict",
            "missing field `radius_profile`",
        ));
    }
    if command.get("local_margin_mm").is_some() && command["scope"] != "local" {
        return Err(bad("local_margin_mm requires scope local"));
    }
    if command.get("recovery").is_some()
        && (command.get("radius_profile").is_some()
            || command["continuity"] == "g2"
            || matches!(name, "blend_corner" | "variable_fillet" | "remove_fillet"))
    {
        return Err(Error::new(
            "fillet_radius_conflict",
            "rail recovery requires a constant circular section",
        ));
    }
    if !edits(name)
        && command.get("radius_mm").is_some()
        && command.get("fit").is_none()
        && command.get("recovery").is_none()
    {
        return Err(bad("inspection radius_mm requires a fit specification"));
    }
    Ok(())
}

pub(in crate::studio) fn parameters(name: &str, schema: &mut Value) {
    let p = &mut schema["properties"];
    p["key"]["description"] =
        json!("Source node and primitive. Defaults to the active region key.");
    p["revision"]["description"] =
        json!("Revision returned by fillet inspection. Redetect after edits.");
    p["scope"]["description"] = json!(
        "selection: bands intersecting the region; primitive: entire primitive; local: selection plus bounded spatial neighbourhood, with source ID map."
    );
    p["local_margin_mm"] = json!({"type":"number","minimum":0,"unit":"mm","description":"Extra world-space margin beyond incident triangles, same value for detection and application."});
    p["primitives"]["description"] = json!(
        "Additional node/primitive keys and their authorized source vertex rows. Supports cross-node world-space edits, joint local windows and corner patches. Material ownership follows the rim or removed faces."
    );
    if name == "analyze_curvature" {
        return;
    }
    p["recovery"]["description"] = json!(
        "Recover missing rails from support evidence; optional support_faces seed pair and explicit fragment_faces."
    );
    p["fillet_id"]["description"] =
        json!("Revision-bound ID from detect_fillet. Do not reuse after geometry changes.");
    p["fit"]["properties"]["iterations"] =
        json!({"type":"integer","minimum":1,"maximum":64,"default":32});
    p["fit"]["properties"]["weights"]["items"]["exclusiveMinimum"] = json!(0);
    p["detection_tolerance_mm"]["exclusiveMinimum"] = json!(0);
    p["visualization"]["properties"]["size"] =
        json!({"type":"integer","minimum":128,"maximum":2048,"default":768,"unit":"px"});
    p["visualization"]["description"] = json!(
        "Write hardware diagnostics into an existing directory with new file names. Use directly on an inspection or preview_only edit, not in nested previews. Images are not replayed or undone."
    );
    if !edits(name) {
        schema["dependentSchemas"] =
            json!({"radius_mm":{"anyOf":[{"required":["fit"]},{"required":["recovery"]}]}});
        return;
    }
    p.as_object_mut()
        .unwrap()
        .retain(|field, _| permitted(name, field));
    match name {
        "replace_fillet" => p["method"] = json!({"const":"rolling_ball"}),
        "rebuild_fillet" => {
            p["method"] = json!({"enum":["rolling_ball","coons","hermite","bicubic"]})
        }
        _ => (),
    }
    p["preview_only"]["description"] =
        json!("Return the trial without changing the model, undo stack or operation history.");
    p["radius_profile"]["minItems"] = json!(2);
    p["radius_profile"]["items"]["properties"]["t"] =
        json!({"type":"number","minimum":0,"maximum":1});
    p["radius_profile"]["items"]["properties"]["derivative"]["description"] =
        json!("Hermite derivative dr/dt in mm.");
    if let Some(width) = p.get_mut("boundary_width") {
        width["minimum"] = json!(1);
    }
    if let Some(strategies) = p.get_mut("allowed_strategies") {
        strategies["uniqueItems"] = json!(true);
        strategies["minItems"] = json!(1);
    }
    for field in ["min_segments", "max_segments", "segments"] {
        p[field]["minimum"] = json!(1);
    }
    for field in [
        "radius_mm",
        "max_edge_mm",
        "chord_tolerance_mm",
        "normal_tolerance_deg",
        "radius_tolerance_mm",
        "tangent_tolerance_deg",
        "min_wall_mm",
        "min_clearance_mm",
    ] {
        p[field]["exclusiveMinimum"] = json!(0);
    }
    if matches!(
        name,
        "blend_corner" | "repair_fillet_auto" | "rebuild_fillet"
    ) {
        p["chord_tolerance_mm"]["description"] = json!(
            "World-space chord limit. Omit segments for adaptive corner and rim subdivision. Check after.corner.chord_measure for the measured domain."
        );
    }
    p["normal_tolerance_deg"]["maximum"] = json!(180);
    p["tangent_tolerance_deg"]["maximum"] = json!(180);
    p["max_aspect_ratio"]["minimum"] = json!(1);
    p["max_displacement_mm"]["minimum"] = json!(0);
    p["radius_profile"]["items"]["properties"]["radius_mm"]["exclusiveMinimum"] = json!(0);
    for field in p["budget"]["properties"]
        .as_object_mut()
        .unwrap()
        .values_mut()
    {
        field["minimum"] = json!(0);
    }
    match name {
        "variable_fillet" => schema["required"] = json!(["op", "radius_profile"]),
        "replace_fillet" => schema["required"] = json!(["op", "radius_mm"]),
        _ => (),
    }
}

pub(in crate::studio) fn describe(name: &str) -> Value {
    let edit = edits(name);
    let description = match name {
        "detect_fillet" => {
            "Find supported arc bands and return revision-bound candidates without editing."
        }
        "analyze_fillet" => {
            "Measure fitted sections, damage, continuity and shading independently."
        }
        "analyze_curvature" => {
            "Measure discrete curvature and local sampling on a triangle primitive or selection."
        }
        "repair_fillet" => {
            "Project unlocked vertices onto fitted sections without changing topology, or correct shading alone."
        }
        "refit_fillet" => "Refit radius and section constraints on an existing band.",
        "rebuild_fillet" => "Reconstruct a damaged band under chord, normal and topology budgets.",
        "replace_fillet" => "Replace a detected fillet at a new radius.",
        "remove_fillet" => "Recover a sharp support intersection in place of a fillet.",
        "variable_fillet" => "Apply a radius profile along the fitted centerline.",
        "blend_corner" => {
            "Jointly solve intersecting fillets across nodes. Set chord_tolerance_mm to 0.01 and omit segments to refine the corner and stitch its rim to incident faces."
        }
        "repair_fillet_auto" => {
            "Evaluate allowed strategies in isolation and report candidates if no unambiguous repair qualifies."
        }
        _ => unreachable!(),
    };
    let mut example = json!({"op":name,"key":{"node":0,"primitive":0},"scope":if edit {"selection"} else {"primitive"}});
    if edit {
        example["max_displacement_mm"] = json!(1);
        if topology(name) {
            example["budget"] = json!({"max_added_vertices":2000,"max_removed_vertices":500,"max_added_faces":4000,"max_removed_faces":1000,"max_displacement_mm":1});
        }
    }
    match name {
        "repair_fillet_auto" => {
            example["preview_only"] = json!(true);
            example["allowed_strategies"] =
                json!(["normals_only", "project_to_arc", "constrained_refit"]);
        }
        "repair_fillet" => example["distribution"] = json!("preserve_angle"),
        "refit_fillet" => example["fit"] = json!({"method":"robust","joint_radius":true}),
        "replace_fillet" => example["radius_mm"] = json!(3),
        "rebuild_fillet" => example["method"] = json!("rolling_ball"),
        "blend_corner" => example["method"] = json!("auto"),
        "variable_fillet" => {
            example["radius_profile"] = json!([{"t":0,"radius_mm":2},{"t":1,"radius_mm":3}]);
            example["interpolation"] = json!("monotone_cubic");
        }
        _ => (),
    }
    let mut output = json!({"type":"object","required":["key","revision","committed"],"properties":{
        "key":{"type":"object"},"revision":{"type":"string"},"committed":{"type":"boolean"}
    }});
    if edit {
        let fields = &mut output["properties"];
        for field in ["status", "fillet_id", "strategy"] {
            fields[field] = json!({"type":"string"});
        }
        for field in ["before", "after", "changes", "preservation"] {
            fields[field] = json!({"type":"object"});
        }
        fields["candidates"] = json!({"type":"array"});
    } else if name == "analyze_curvature" {
        output["required"]
            .as_array_mut()
            .unwrap()
            .push(json!("curvature"));
        output["properties"]["curvature"] = json!({"type":"object","properties":{
            "method":{"type":"string"},"vertices":{"type":"array"},"wall":{"type":"object"},
            "max_abs_principal_per_mm":{"type":"number"},"max_curvature_gradient_per_mm2":{"type":"number"}
        }});
    } else {
        output["required"]
            .as_array_mut()
            .unwrap()
            .push(json!("fillets"));
        output["properties"]["fillets"] = json!({"type":"array","items":{"type":"object","properties":{
            "fillet_id":{"type":"string"},"fillet_type":{"type":"string"},"vertices":{"type":"array"},"faces":{"type":"array"},
            "estimated_radius_mm":{"type":"number"},"confidence":{"type":"number"},"recommended_actions":{"type":"array"}
        }}});
    }
    json!({"description":description,"documentation":"docs/FILLET_REPAIR.md","example":example,
        "changes_topology":topology(name),"affects_attributes":edit,"undoable":edit,"outputSchema":output,
        "asset_types":if edit {json!(["mgb","glb","gltf","obj","mobj","stl","ply"])} else {json!(["json","mgb","glb","gltf","obj","mobj","stl","ply"])},
        "limits":{"units":"world mm; angles in degrees","identity":"revision and primitive specific","displacement":"nonnegative; smaller of command and budget limits; defaults to zero","topology":"added and removed counts default to zero"},
        "preconditions":if edit {"Open an editable indexed triangle mesh and select a matching unlocked region."} else {"Open a triangle primitive. Selection scope requires a matching region."},
        "postconditions":if edit {"Only a committed repair changes the revision. Review asset_fidelity before delivery."} else {"The geometry and history remain unchanged."},
        "error_codes":["invalid_studio","fillet_not_found","fillet_ambiguous","fillet_insufficient_samples","fillet_support_missing","fillet_invalid_radius","fillet_radius_conflict","fillet_radius_too_large","fillet_offset_singularity","fillet_tangent_conflict","fillet_curvature_conflict","fillet_corner_unsolved","fillet_self_intersection","fillet_topology_invalid","fillet_attribute_conflict","fillet_displacement_exceeded","fillet_budget_exceeded","fillet_precision_exceeded","fillet_stale_revision","fillet_non_convergence"]})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn damaged() -> Session {
        super::super::tests::fixture(num(5), 8, 2, ONE / num(20))
    }

    #[test]
    fn fillet_contract_preflight_rejects_misplaced_and_unknown_controls() {
        let mut s = Session::default();
        for (name, field, value) in [
            ("detect_fillet", "allow_topology_change", json!(true)),
            (
                "repair_fillet",
                "allowed_strategies",
                json!(["local_rebuild"]),
            ),
            ("repair_fillet_auto", "strategy", json!("normals_only")),
            ("repair_fillet", "max_displacement_mm", Value::Null),
            (
                "refit_fillet",
                "fit",
                json!({"method":"tangents","weigths":[1]}),
            ),
            (
                "variable_fillet",
                "radius_profile",
                json!([{"t":0,"radius_mm":2,"slope":1}]),
            ),
            (
                "blend_corner",
                "visualization",
                json!({"directory":".","adapter":"warp"}),
            ),
        ] {
            let mut c = json!({"op":name});
            c[field] = value;
            // No opening I/O should occur before the complete batch parses.
            let err = s
                .run(json!([{"op":"open","path":"absent.mgb"},c]))
                .unwrap_err();
            let d = err.details.unwrap();
            assert_eq!(
                d["rollback_status"], "not_started",
                "{name}: {}",
                err.message
            );
            assert_eq!(d["operation"], name);
        }
    }

    #[test]
    fn fillet_resolved_id_survives_preview_undo_and_persistent_replay() {
        let dir = std::env::temp_dir().join(format!(
            "mandrel-fillet-session-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("input.mgb");
        let log = dir.join("session.json");
        let mut source = damaged();
        let region = source.current.region.as_ref().unwrap();
        let select = json!({"op":"region","key":region.key,"vertices":region.selected,"lock_boundary":false});
        source.run(json!([{"op":"save","path":path}])).unwrap();
        let mut s = Session::default();
        s.run(json!([{"op":"open","path":path},select])).unwrap();
        let original = s.current.clone();
        let repair = json!({"op":"repair_fillet","fillet_id":{"$step":0,"pointer":"/fillets/0/fillet_id"},
            "revision":{"$step":0,"pointer":"/revision"},"max_displacement_mm":ONE/num(5)});
        let r = s
            .run(json!([
                {"op":"detect_fillet","scope":"selection"},
                {"op":"preview_operation","command":repair},
                {"op":"query_operation_support","command":repair,"strict":true},
                {"op":"estimate_effect","command":repair},
                repair,
                {"op":"scene_query","section":"history"},
                {"op":"asset_fidelity","strict":true},
                {"op":"session_save","path":log}
            ]))
            .unwrap()["results"]
            .take();
        assert_eq!(r[1]["preview"]["would_commit"], true);
        assert_eq!(r[1]["preview"]["committed"], false);
        assert_eq!(r[1]["preview"]["changes"], r[4]["changes"]);
        assert_eq!(r[2]["checked"], "disposable_trial");
        assert_eq!(r[2]["changes_topology"], false);
        assert_eq!(r[3]["before"], json!([]));
        assert!(r[3]["after"][0]["positions"].as_u64().unwrap() > 0);
        assert_eq!(
            r[5]["items"][2]["fillet_id"],
            r[0]["fillets"][0]["fillet_id"]
        );
        assert_eq!(r[6]["strict_ok"], true);
        assert_eq!(r[7]["commands"], 3);
        let key = original.region.as_ref().unwrap().key;
        let points = |rev: &Revision| super::super::geometry(rev, key).unwrap().points;
        let edited = points(&s.current);
        assert_ne!(edited, points(&original));
        let mut loaded = Session::default();
        loaded
            .run(json!([{"op":"session_load","path":log}]))
            .unwrap();
        assert_eq!(
            loaded.replay_identity().unwrap(),
            s.replay_identity().unwrap()
        );
        loaded.run(json!([{"op":"undo"}])).unwrap();
        assert_eq!(points(&loaded.current), points(&original));
        loaded.run(json!([{"op":"redo"}])).unwrap();
        assert_eq!(points(&loaded.current), edited);
        s.run(json!([{"op":"amend","index":2,"enabled":false}]))
            .unwrap();
        assert_eq!(points(&s.current), points(&original));
        // A supplied replay must not be able to turn an edit into a file producer.
        let mut forged = strict_json(&fs::read(&log).unwrap()).unwrap();
        forged["commands"][2]["visualization"] = json!({"directory":dir});
        fs::write(&log, serde_json::to_vec(&forged).unwrap()).unwrap();
        let e = loaded
            .run(json!([{"op":"session_load","path":log}]))
            .unwrap_err();
        assert!(e.message.contains("side effects in replay"), "{e:?}");
        assert_eq!(points(&loaded.current), edited);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fillet_stack_recomputes_after_toggle_without_stale_cached_geometry() {
        let mut s = damaged();
        let region = s.current.region.as_ref().unwrap();
        let key = region.key;
        let input =
            json!({"op":"region","key":key,"vertices":region.selected,"lock_boundary":false});
        let positions = |s: &Session| super::super::geometry(&s.current, key).unwrap().points;
        let original = positions(&s);
        s.run(json!([{"op":"stack_add","id":"restore_arc","input":input,
            "command":{"op":"repair_fillet","max_displacement_mm":1}}]))
            .unwrap();
        let restored = positions(&s);
        assert_ne!(restored, original);
        s.run(json!([{"op":"stack_edit","id":"restore_arc","enabled":false}]))
            .unwrap();
        assert_eq!(positions(&s), original);
        s.run(json!([{"op":"stack_edit","id":"restore_arc","enabled":true}]))
            .unwrap();
        assert_eq!(positions(&s), restored);
    }
}
