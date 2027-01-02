//! Optional analytic ground truth, separately controlled from drawing and
//! solving. Its measurement never modifies the model-to-redline verdict.
use super::*;
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(super) struct Edges {
    pub file: PathBuf,
    pub fingerprint: String,
    truth: Oracle,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Oracle {
    reference_fingerprint: String,
    edges: BTreeMap<String, Target>,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Target {
    part: String,
    role: String,
    closed: bool,
    points_px: Vec<V2>,
}
impl Edges {
    pub fn open(file: PathBuf, v: &alignment::View) -> Result<Self> {
        let bytes = crate::script::read(&file)?;
        let truth: Oracle = serde_json::from_value(strict_json(&bytes)?).map_err(bad)?;
        if v.reference()?.fingerprint != truth.reference_fingerprint || truth.edges.is_empty() {
            return Err(bad(
                "analytic evidence requires matching original reference",
            ));
        }
        for (id, t) in &truth.edges {
            let l = v.line(id)?;
            if l.closed != t.closed || l.part != t.part || l.role != t.role || !l.required {
                return Err(bad(format!("wrong analytic target {id}")));
            }
            redline::simple(&t.points_px, t.closed)?;
        }
        Ok(Self {
            file,
            fingerprint: artifact::hash(&bytes),
            truth,
        })
    }
    pub fn compare(&self, v: &alignment::View, report: &mut Value) -> Result<()> {
        let current = Self::open(self.file.clone(), v)?;
        if json!(current) != json!(self) {
            return Err(Error::new(
                "post_save_mismatch",
                "analytic evidence changed",
            ));
        }
        let mut lines = vec![];
        let limit = v.contract()?.limit_px;
        let mut overall = [[num(0); 2]; 2];
        for (id, t) in &self.truth.edges {
            let l = v.line(id)?;
            let Some(row) = report["curves"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == *id)
            else {
                continue;
            };
            let actual: Vec<V2> = serde_json::from_value(row["actual_px"].clone()).map_err(bad)?;
            let mut intervals = vec![];
            for (j, (p, err)) in [
                (&l.points_px, l.approximation_px),
                (
                    &actual,
                    row["budget_px"]["projection"].fixed_value().unwrap(),
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let a = subpixel::directed(p, &t.points_px, t.closed, limit, 4096)?;
                let b = subpixel::directed(&t.points_px, p, t.closed, limit, 4096)?;
                let lo = (a.lower_px.max(b.lower_px) - err).next_down().max(ZERO);
                let hi = (a.upper_px.max(b.upper_px) + err).next_up();
                intervals.push(json!({"lower_px":lo,"upper_px":hi,"to_image":a,"from_image":b}));
                overall[j][0] = overall[j][0].max(lo);
                overall[j][1] = overall[j][1].max(hi);
            }
            lines.push(json!({"id":id,"redline":intervals[0],"model":intervals[1]}))
        }
        let complete = lines.len() == v.lines.values().filter(|l| l.required).count();
        let decide = |[lo, hi]: [Q; 2]| {
            if lo > limit {
                "fail"
            } else if !complete || hi > limit {
                "inconclusive"
            } else {
                "pass"
            }
        };
        report["redline_to_image"] = json!(decide(overall[0]));
        report["model_to_image"] = json!(if report["extra"] != json!([])
            || report["missing"] != json!([])
            || report["violations"] != json!([])
        {
            "fail"
        } else if report["unresolved"] != json!([]) {
            "inconclusive"
        } else {
            decide(overall[1])
        });
        report["image_edge_status"] = json!("declared_analytic");
        report["analytic"] = json!({"source":self.file,"fingerprint":self.fingerprint,"redline_bounds_px":overall[0],"model_bounds_px":overall[1],"complete":complete,"lines":lines});
        Ok(())
    }
}
