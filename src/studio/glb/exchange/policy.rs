//! Ordered jobs retain the legacy pipeline (a prior output can feed the
//! next job). Dry runs and atomic batches always plan against one input set.
use super::*;
use std::time::Instant;
use transaction::Plan;

const LOSSES: &[&str] = &[
    "source_layout",
    "topology",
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
    "channels",
    "mipmaps",
    "origin",
    "compression",
    "color_transfer",
    "sample",
];

pub(crate) fn schema() -> Value {
    let operation = json!({"oneOf":[
        {"type":"object","additionalProperties":false,"required":["op"],"properties":{"op":{"enum":["flip_normal_y","mipmaps","srgb_to_linear","linear_to_srgb"]}}},
        {"type":"object","additionalProperties":false,"required":["op","index"],"properties":{"op":{"const":"channel"},"index":{"type":"integer","minimum":0,"maximum":3}}},
        {"type":"object","additionalProperties":false,"required":["op","roughness","metallic"],"properties":{"op":{"const":"pack_orm"},"roughness":{"type":"string"},"metallic":{"type":"string"}}}
    ]});
    let job = json!({"type":"object","required":["input","output"],"additionalProperties":false,"properties":{
        "input":{"type":"string","minLength":1},"output":{"type":"string","minLength":1},
        "preset":{"enum":["blender","maya","3ds_max","substance_painter","unity","unreal_engine","godot","three_js","strataweave"]},
        "metadata":{"type":"string","minLength":1,"description":"StrataWeave metadata JSON path"},
        "sample":{"enum":["unorm8","unorm16","float16","float32"]},
        "compression":{"type":"string"},"operations":{"type":"array","items":operation}
    }});
    let mut properties = json!({
        "jobs":{"type":"array","minItems":1,"items":job},
        "allow_loss":{"description":"Override strict for all losses or only listed loss_ids.","oneOf":[{"type":"boolean"},{"type":"array","items":{"enum":LOSSES},"uniqueItems":true}]},
        "max_output_bytes":{"type":"integer","minimum":1,"description":"Whole batch encoded bytes, including resources."}
    });
    for (key, description) in [
        (
            "dry_run",
            "Convert and preflight independent inputs without writing files.",
        ),
        ("strict", "Reject losses unless allowed explicitly."),
        ("overwrite", "Allow replacing existing files, never inputs."),
        (
            "atomic_batch",
            "Preflight independent jobs together, stage, verify and roll back on failure.",
        ),
        (
            "continue_on_error",
            "Collect job errors and process remaining jobs. Failures still return an error.",
        ),
        (
            "resume",
            "Recover an interrupted transaction and reuse byte-identical outputs.",
        ),
        (
            "verify_after_write",
            "Read back and verify delivered files in addition to mandatory atomic staging checks.",
        ),
    ] {
        properties[key] =
            json!({"type":"boolean","default":key=="overwrite","description":description});
    }
    json!({"type":"object","required":["jobs"],"additionalProperties":false,"properties":properties})
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Allow {
    All(bool),
    Only(Vec<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Batch {
    jobs: Vec<Job>,
    #[serde(default)]
    pub dry_run: bool,
    #[serde(default)]
    strict: bool,
    allow_loss: Option<Allow>,
    #[serde(default = "overwrite_default")]
    pub overwrite: bool,
    #[serde(default)]
    pub atomic_batch: bool,
    #[serde(default)]
    continue_on_error: bool,
    #[serde(default)]
    pub resume: bool,
    #[serde(default)]
    pub verify_after_write: bool,
    pub max_output_bytes: Option<u64>,
}
fn overwrite_default() -> bool {
    true
}
impl Batch {
    fn validate(&self) -> Result<()> {
        if self.jobs.is_empty() {
            return Err(error("empty exchange batch"));
        }
        if self.max_output_bytes == Some(0) {
            return Err(error("max_output_bytes must be positive"));
        }
        if let Some(Allow::Only(ids)) = &self.allow_loss {
            let mut seen = BTreeSet::new();
            for id in ids {
                if !LOSSES.contains(&id.as_str()) || !seen.insert(id) {
                    return Err(error(format!("unknown or duplicate allow_loss ID {id}")));
                }
            }
        }
        Ok(())
    }
    fn permits(&self, id: &str) -> bool {
        match &self.allow_loss {
            None => !self.strict,
            Some(Allow::All(ok)) => *ok,
            Some(Allow::Only(ids)) => ids.iter().any(|x| x == id),
        }
    }
    pub fn independent(&self) -> bool {
        self.dry_run || self.atomic_batch
    }
    fn check(&self, report: &Value) -> Result<()> {
        let blocked: Vec<_> = list(report, "loss_ids")?
            .iter()
            .filter(|v| !self.permits(v.as_str().unwrap()))
            .collect();
        if !blocked.is_empty() {
            return Err(Error::new("exchange_loss", "conversion would incur unapproved losses")
                .details(json!({"blocked_loss_ids":blocked,"parameter":"allow_loss","precision":report["precision"],"losses":report["losses"]})));
        }
        if self.strict {
            target::require_supported(&report["compatibility"])?;
        }
        Ok(())
    }
    fn prepare(&self, index: usize, job: Job, plan: &mut Plan, report: &mut Value) -> Result<()> {
        let mut inputs = Inputs::tracked();
        let inspect_images = self.independent() || self.verify_after_write || self.strict;
        let Package {
            files,
            report: info,
        } = prepare(job, &mut inputs, inspect_images)?;
        *report = info;
        report["status"] = json!("planned");
        report["verification"] = json!("not_written");
        self.check(report)?;
        plan.add(
            self,
            if self.independent() { index } else { 0 },
            inputs,
            files,
            report,
        )
    }
}

pub(super) fn deliver(
    pkg: Package,
    inputs: Inputs,
    control: Option<&Path>,
    dry_run: bool,
    strict: bool,
    allow_loss: bool,
) -> Result<Value> {
    let batch = Batch {
        jobs: vec![],
        dry_run,
        strict,
        allow_loss: allow_loss.then_some(Allow::All(true)),
        overwrite: true,
        atomic_batch: true,
        continue_on_error: false,
        resume: false,
        verify_after_write: true,
        max_output_bytes: None,
    };
    let mut plan = Plan::new(control)?;
    let Package { files, mut report } = pkg;
    batch.check(&report)?;
    plan.add(&batch, 0, inputs, files, &mut report)?;
    plan.deliver(&batch, std::slice::from_mut(&mut report))?;
    Ok(report)
}

pub(super) fn run(value: Value, control: Option<&Path>) -> Result<Value> {
    for field in ["allow_loss", "max_output_bytes"] {
        if value.get(field).is_some_and(Value::is_null) {
            return Err(error(format!("null {field}")));
        }
    }
    let mut batch: Batch = serde_json::from_value(value).map_err(error)?;
    batch.validate()?;
    if batch
        .jobs
        .iter()
        .any(|j| j.preset.as_deref() == Some("strataweave"))
    {
        batch.verify_after_write = true;
    }
    let mut plan = Plan::new(control)?;
    let mut results = Vec::with_capacity(batch.jobs.len());
    let mut failures = 0;
    let started = Instant::now();
    for (index, job) in std::mem::take(&mut batch.jobs).into_iter().enumerate() {
        let t = Instant::now();
        let mut report = json!({"input":job.input,"output":job.output});
        let prepared = batch.prepare(index, job, &mut plan, &mut report);
        report["index"] = json!(index);
        report["conversion_ms"] = json!(t.elapsed().as_millis() as u64);
        let result = prepared.and_then(|()| {
            if !batch.independent() {
                plan.deliver(&batch, std::slice::from_mut(&mut report))?;
            }
            Ok(())
        });
        if let Err(mut e) = result {
            failures += 1;
            e.message = format!("job {index}: {}", e.message);
            report["status"] = json!("failed");
            report["error"] = json!(e);
            let rollback = e
                .details
                .as_deref()
                .and_then(|d| d.get("rollback_status"))
                .cloned()
                .unwrap_or_else(|| json!("not_written"));
            report["rollback_status"] = rollback.clone();
            if batch.continue_on_error && !batch.independent() {
                plan.block_failed(&report);
            }
            results.push(report);
            if !batch.continue_on_error
                || matches!(
                    e.code,
                    "rollback_failed" | "exchange_cleanup" | "exchange_recovery"
                )
            {
                let cause = e.details.take();
                return Err(e.details(
                    json!({"operation":"exchange","job":index,"cause":cause,"results":results,
                    "rollback_status":rollback}),
                ));
            }
        } else {
            results.push(report);
        }
    }
    if failures != 0 {
        return Err(Error::new("exchange_batch_failed",format!("{failures} exchange jobs failed"))
            .details(json!({"operation":"exchange","failed":failures,"results":results,
                "rollback_status":if batch.independent(){"not_written"}else{"successful_jobs_retained"}})));
    }
    if batch.independent()
        && let Err(mut cause) = plan.deliver(&batch, &mut results)
    {
        let mut details = cause
            .details
            .take()
            .map(|v| *v)
            .unwrap_or_else(|| json!({"rollback_status":"not_written"}));
        details["operation"] = json!("exchange");
        details["results"] = Value::Array(results);
        return Err(cause.details(details));
    }
    Ok(
        json!({"results":results,"dry_run":batch.dry_run,"atomic_batch":batch.atomic_batch,
        "output_bytes":plan.output_bytes,"elapsed_ms":started.elapsed().as_millis() as u64,
        "fingerprint_algorithm":"fnv1a64_hex"}),
    )
}
