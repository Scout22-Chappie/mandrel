//! Presentation is per connection. Never add these options to a project or replay log.
use crate::error::{Error, Result};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;

fn bad(s: impl ToString) -> Error {
    Error::new("invalid_tool_input", s.to_string())
}
#[derive(Copy, Clone, Default, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    #[serde(alias = "summary")]
    Compact,
    #[serde(alias = "detailed")]
    Detail,
    Full,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    mode: Mode,
    transport: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Options {
    mode: Option<Mode>,
    sequence: Option<u64>,
    since_rev: Option<u64>,
    #[serde(default)]
    last: bool,
    steps: Option<Vec<usize>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    reference: String,
    pointer: Option<String>,
    fields: Option<Vec<String>>,
    part_id: Option<String>,
    curve_id: Option<String>,
    top_k: Option<usize>,
    #[serde(default)]
    offset: usize,
}
#[derive(Default)]
pub(crate) struct Feedback {
    config: Option<Config>,
    rev: u64,
    sequence: u64,
    serial: u64,
    bytes: usize,
    cache: VecDeque<(String, Value, usize)>,
}
const LIMIT: usize = 16 * 1024 * 1024;
impl Feedback {
    pub fn cli_batch(mut args: Value) -> Result<Value> {
        if args.is_array() {
            return crate::studio::Session::default().run(args);
        }
        if args.as_object().is_none_or(|m| {
            m.len() != 2 || !m.contains_key("commands") || !m.contains_key("output")
        }) {
            return Err(bad("expected commands array or {commands,output}"));
        }
        let mut state = Self::default();
        let opts = state.options(args.get("output"), &args)?;
        if opts.sequence.is_some() || opts.since_rev.is_some() {
            return Err(bad("revision and sequence require a connection"));
        }
        let v = crate::studio::Session::default().run(args["commands"].take())?;
        state.config = Some(Config::default());
        let mut out = state.present("studio", 0, opts, false, v);
        let obj = out.as_object_mut().unwrap();
        obj.remove("details");
        obj.remove("rev");
        Ok(out)
    }
    pub fn structured(&self) -> bool {
        self.config
            .as_ref()
            .is_some_and(|c| c.transport.as_deref() == Some("structured"))
    }
    pub fn configure(&mut self, args: Value) -> Result<Value> {
        let cfg: Config = serde_json::from_value(args).map_err(bad)?;
        if !matches!(cfg.transport.as_deref(), None | Some("structured" | "both")) {
            return Err(bad("transport: structured or both"));
        }
        self.config = Some(cfg);
        Ok(json!({"rev":self.rev,"sequence":self.sequence,"detail_bytes":LIMIT}))
    }
    pub fn options(&mut self, raw: Option<&Value>, args: &Value) -> Result<Options> {
        let opts = match raw {
            None => Options::default(),
            Some(v) => serde_json::from_value(v.clone()).map_err(bad)?,
        };
        if let Some(r) = opts.since_rev
            && r != self.rev
        {
            return Err(Error::new(
                "revision_mismatch",
                format!("expected current revision {}", self.rev),
            ));
        }
        if opts.last || opts.steps.is_some() {
            let n = args["commands"]
                .as_array()
                .ok_or_else(|| bad("result selection needs commands"))?
                .len();
            if n == 0
                || opts
                    .steps
                    .as_ref()
                    .is_some_and(|s| opts.last || s.is_empty() || s.iter().any(|i| *i >= n))
            {
                return Err(bad(
                    "choose last or nonempty zero-based steps inside this batch",
                ));
            }
        }
        if let Some(s) = opts.sequence {
            if s <= self.sequence {
                return Err(Error::new(
                    "duplicate_submission",
                    format!("sequence must exceed {}", self.sequence),
                ));
            }
            self.sequence = s;
        }
        Ok(opts)
    }
    pub fn details(&self, args: Value) -> Result<Value> {
        let q: Query = serde_json::from_value(args).map_err(bad)?;
        let Some((_, v, _)) = self.cache.iter().find(|(id, _, _)| *id == q.reference) else {
            let reason = match q.reference.split('.').collect::<Vec<_>>().as_slice() {
                [pid, _, _, _] if *pid != std::process::id().to_string() => "different_session",
                [_, rev, _, _] if *rev != self.rev.to_string() => "different_revision",
                _ => "unknown_or_evicted",
            };
            return Err(Error::new("expired_details", reason));
        };
        let item = v
            .pointer(q.pointer.as_deref().unwrap_or(""))
            .ok_or_else(|| bad("unknown JSON Pointer"))?;
        let project = |x: &Value| -> Result<Value> {
            let Some(fields) = &q.fields else {
                return Ok(x.clone());
            };
            let mut out = json!({});
            for k in fields {
                out[k] = x
                    .get(k)
                    .ok_or_else(|| bad(format!("unknown field {k}")))?
                    .clone();
            }
            Ok(out)
        };
        if let Some(rows) = item.as_array() {
            let limit = q.top_k.unwrap_or(50);
            if !(1..=1024).contains(&limit) {
                return Err(bad("top_k must be 1..1024"));
            }
            let mut rows: Vec<_> = rows
                .iter()
                .filter(|r| {
                    q.part_id
                        .as_ref()
                        .is_none_or(|p| r["part_id"] == *p || r["part"] == *p)
                        && q.curve_id.as_ref().is_none_or(|p| r["id"] == *p)
                })
                .collect();
            if rows.iter().all(|r| r["upper_px"].is_number()) {
                rows.sort_by(|a, b| severity(a, b));
            }
            let total = rows.len();
            if q.offset > total {
                return Err(bad("offset exceeds filtered total"));
            }
            let page = rows
                .into_iter()
                .skip(q.offset)
                .take(limit)
                .map(project)
                .collect::<Result<Vec<_>>>()?;
            let end = q.offset + page.len();
            Ok(
                json!({"items":page,"total":total,"omitted":total-page.len(),"next":(end<total).then_some(end)}),
            )
        } else if q.offset != 0 || q.top_k.is_some() || q.part_id.is_some() || q.curve_id.is_some()
        {
            Err(bad("filters and pagination require an array pointer"))
        } else {
            project(item)
        }
    }
    pub fn present(
        &mut self,
        name: &str,
        input: u64,
        opts: Options,
        changed: bool,
        v: Value,
    ) -> Value {
        if changed {
            self.rev += 1;
            self.cache.clear();
            self.bytes = 0;
        }
        let mode = opts
            .mode
            .or(self.config.as_ref().map(|c| c.mode))
            .unwrap_or(Mode::Full);
        if mode == Mode::Full && !opts.last && opts.steps.is_none() {
            return v;
        }
        let mut out = if let Some(rows) = v["results"].as_array() {
            let results = rows
                .iter()
                .enumerate()
                .filter(|(i, _)| {
                    (!opts.last || *i + 1 == rows.len())
                        && opts.steps.as_ref().is_none_or(|s| s.contains(i))
                })
                .map(|(i, r)| json!({"step":i,"result":summarize(r,mode)}))
                .collect::<Vec<_>>();
            json!({"results":results,"total_steps":rows.len()})
        } else if let Some(e) = v.get("error") {
            let mut error = e.clone();
            if let Some(d) = e.get("details") {
                let mut summary = if d.get("iterations").is_some() || d.get("curves").is_some() {
                    summarize(d, mode)
                } else {
                    d.clone()
                };
                if let Some(best) = d.get("best_draft") {
                    summary["best_draft"] = summarize(best, mode);
                }
                if let Some(r) = d.get("recovery") {
                    summary["recovery"] = json!({"rounds":r["revisions"].as_array().map(Vec::len),"pointer":"/error/details/recovery/resume"});
                }
                error["details"] = summary;
            }
            json!({"error":error,"rolled_back":matches!(name,"studio"|"topo_edit"|"scene_edit"|"material_edit"|"sculpt_stroke"|"undo"),
                "next":if e["details"].get("recovery").is_some(){"retrieve_recovery"}else{"review_error"}})
        } else {
            summarize(&v, mode)
        };
        out["rev"] = json!(self.rev);
        let size = serde_json::to_vec(&v).expect("serializable result").len();
        if size > LIMIT {
            // Never discard a proof for which we cannot issue a reference.
            let mut full = v;
            full["rev"] = json!(self.rev);
            full["uncached"] = json!("detail_budget");
            return full;
        }
        while self.bytes + size > LIMIT || self.cache.len() >= 32 {
            self.bytes -= self.cache.pop_front().unwrap().2;
        }
        self.serial += 1;
        let id = format!(
            "{}.{}.{}.{input:016x}",
            std::process::id(),
            self.rev,
            self.serial
        );
        out["details"] = json!(id);
        self.bytes += size;
        self.cache.push_back((id, v, size));
        out
    }
}
use crate::legacy_numeric::Measure;
fn severity(a: &Value, b: &Value) -> std::cmp::Ordering {
    b["upper_px"]
        .fixed_value()
        .cmp(&a["upper_px"].fixed_value())
        .then_with(|| a["id"].as_str().cmp(&b["id"].as_str()))
}
fn summarize(v: &Value, mode: Mode) -> Value {
    if mode == Mode::Full {
        return v.clone();
    }
    let Some(map) = v.as_object() else {
        return if let Some(rows) = v.as_array() {
            json!({"count":rows.len(),"first":rows.first()})
        } else {
            json!({"value":v})
        };
    };
    let mut r = json!({});
    for (k, x) in map {
        match k.as_str() {
            "analysis" if mode == Mode::Compact => {
                r[k] = json!({"bounds_px":x["bounds_px"],"loop_count":x["loops"].as_array().map(Vec::len),"palette":x["palette"],"vertical_symmetry":x["vertical_symmetry"],"risks":x["risks"],"camera_status":x["camera_status"],"direction_count":x["vanishing_points"].as_array().map(Vec::len),"structure_lines":x["structure_lines_px"].as_array().map(Vec::len),"unresolved_junctions":x["unresolved_junctions"].as_array().map(Vec::len)})
            }
            "views"
                if x.is_array() && v.get("contact_sheet").is_some() && mode == Mode::Compact =>
            {
                r["view_count"] = json!(x.as_array().unwrap().len())
            }
            "views" if x.is_array() && v.get("policy_hash").is_some() => {
                r[k]=Value::Array(x.as_array().unwrap().iter().map(|v|json!({"id":v["id"],"holdout":v["holdout"],"iou":v["passes"]["part_id"]["iou"],"wrong_id_pixels":v["passes"]["part_id"]["wrong_id_pixels"],"ssim":v["passes"]["shaded"]["foreground_ssim_8x8"],"worst":v["passes"]["shaded"]["worst_block"]})).collect());
            }
            "geometry" if x.is_array() && mode == Mode::Compact => {
                let rows = x.as_array().unwrap();
                r["geometry_count"] = json!(rows.len());
                r[k]=Value::Array(rows.iter().take(3).map(|item|if item.get("key").is_some(){json!({"key":item["key"],"vertices":item["vertices"].as_array().map(Vec::len),"faces":item["faces"].as_array().map(Vec::len)})}else{item.clone()}).collect());
            }
            "views" if x.is_array() => {
                r[k] = Value::Array(
                    x.as_array()
                        .unwrap()
                        .iter()
                        .map(|item| json!({"sheet":item["sheet"],"coverage":item["coverage"]}))
                        .collect(),
                )
            }
            "fillets" if x.is_array() && mode == Mode::Compact => {
                let rows = x.as_array().unwrap();
                r["fillet_count"] = json!(rows.len());
                r[k] = Value::Array(rows.iter().take(12).map(|row| {
                    let mut brief = json!({"fillet_id":row["fillet_id"],"fillet_type":row["fillet_type"],
                        "estimated_radius_mm":row["estimated_radius_mm"],"confidence":row["confidence"],
                        "ambiguity":row["ambiguity"],"recommended_actions":row["recommended_actions"]});
                    for key in ["geometry", "shading"] {
                        if let Some(metrics) = row.get(key) {
                            brief[key] = summarize(metrics, mode);
                        }
                    }
                    brief
                }).collect());
            }
            "candidates"
                if x.is_array() && v.get("fillet_id").is_some() && mode == Mode::Compact =>
            {
                r[k] = Value::Array(x.as_array().unwrap().iter().map(|c| {
                    json!({"strategy":c["strategy"],"accepted":c["accepted"],"score":c["score"],
                        "rejection":c["error"]["code"],"reason":c["error"]["message"]})
                }).collect());
            }
            "changes" if x.is_array() && mode == Mode::Compact => {
                let rows = x.as_array().unwrap();
                r["change_count"] = json!(rows.len());
                r["pointers"] = json!(
                    rows.iter()
                        .filter_map(|v| v.get("pointer"))
                        .take(12)
                        .collect::<Vec<_>>()
                );
            }
            "before_save" | "visibility" | "materials" | "meshes" | "accessors" | "assembly"
            | "uv" | "bake" | "graphs" | "sampling" | "catalog" | "solids" | "history"
            | "anchors" | "vertices" | "recovery" => {}
            "preview" | "effect"
                if x.is_object()
                    && (x.get("fillet_id").is_some()
                        || x.get("fillets").is_some()
                        || x.get("curvature").is_some()) =>
            {
                r[k] = summarize(x, mode)
            }
            "before" | "after" | "reload" | "scene" | "best_draft" | "curvature"
                if x.is_object() =>
            {
                r[k] = summarize(x, mode)
            }
            "iterations" if x.is_array() => {
                let a = x.as_array().unwrap();
                r[k] = json!(a.len());
                if let Some(last) = a.last() {
                    r["best_revision"] = last["revision"].clone();
                }
            }
            "render" => {
                r[k] = json!({"sheet":x["sheet"],"adapter":x["adapter"]["actual"],"coverage":x["coverage"],"iou":x["iou"],"fingerprint":x["readback_fingerprint"]})
            }
            "analytic" => {
                r[k] = json!({"model_bounds_px":x["model_bounds_px"],"redline_bounds_px":x["redline_bounds_px"],"complete":x["complete"]})
            }
            "total" if x.is_object() => {
                r[k] = json!({"vertices":x["vertices"],"triangles":x["triangles"]})
            }
            "curves" if x.is_array() => {
                let mut rows: Vec<_> = x.as_array().unwrap().iter().collect();
                rows.sort_by(|a, b| severity(a, b));
                r["curve_count"] = json!(rows.len());
                r["worst"]=Value::Array(rows.into_iter().take(3).map(|c|{
                    let d=if c["model_to_redline"]["lower_px"].fixed_value()>=c["redline_to_model"]["lower_px"].fixed_value(){"model_to_redline"}else{"redline_to_model"};
                    json!({"id":c["id"],"upper_px":c["upper_px"],"direction":d,"correction_px":c[d]["correction_px"]})
                }).collect());
            }
            "missing" | "extra" | "violations" | "unresolved" | "warnings" | "rejected"
                if x.is_array() =>
            {
                let rows = x.as_array().unwrap();
                if !rows.is_empty() {
                    r[k] = json!({"total":rows.len(),"first":rows.first()});
                }
            }
            "parts" | "nodes" if x.is_array() => r[k] = json!(x.as_array().unwrap().len()),
            _ if mode == Mode::Detail
                || !x.is_null()
                    && (x.is_number()
                        || x.is_boolean()
                        || x.is_string()
                        || matches!(
                            k.as_str(),
                            "key"
                                | "items"
                                | "operations"
                                | "fillet_operations"
                                | "preservation"
                                | "inputSchema"
                                | "outputSchema"
                                | "properties"
                                | "parameters"
                                | "required"
                                | "examples"
                                | "example"
                                | "matches"
                                | "elements"
                                | "selectors"
                                | "frame"
                                | "delta"
                                | "suggestions"
                                | "formats"
                                | "studio_open"
                                | "studio_save"
                                | "native"
                                | "textures"
                                | "presets"
                                | "entry_points"
                                | "discovery"
                                | "value"
                                | "confidence"
                                | "calibration"
                                | "pose"
                                | "error_bounds"
                                | "alternative_count"
                                | "reference"
                                | "views"
                                | "analysis"
                                | "choices"
                                | "constraints"
                                | "changes"
                                | "measured"
                                | "range_mm"
                                | "limits"
                                | "blockers"
                                | "risks"
                        )) =>
            {
                r[k] = x.clone()
            }
            _ => {}
        }
    }
    r
}
