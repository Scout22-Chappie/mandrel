//! Joint edits have one geometric chart but disjoint source index spaces.
//! Concatenate only world geometry. Attribute bytes never leave their binding.
use super::*;
mod audit;
mod edit;
mod node;
mod patch;
#[cfg(test)]
pub(super) mod tests;

#[derive(Serialize)]
struct Range {
    key: Key,
    first_vertex: usize,
    vertex_count: usize,
    first_face: usize,
    face_count: usize,
    #[serde(skip)]
    transform: node::Transform,
}

struct Assembly {
    g: Geometry,
    ranges: Vec<Range>,
    raw: BTreeMap<usize, V3>,
    seam_gap: Q,
}

pub(in crate::studio) fn joined_geometry(rev: &Revision, keys: &[Key]) -> Result<Geometry> {
    Ok(Assembly::read(rev, keys.iter().copied())?.g)
}

type Frames = BTreeMap<usize, V3>;

impl Range {
    fn frames<'a>(&self, targets: &'a Frames) -> impl Iterator<Item = (usize, V3)> + 'a {
        let start = self.first_vertex;
        targets
            .range(start..start + self.vertex_count)
            .map(move |(&v, &n)| (v - start, n))
    }
}

impl Assembly {
    fn read(rev: &Revision, keys: impl Iterator<Item = Key>) -> Result<Self> {
        let mut ranges = vec![];
        let mut g = Geometry {
            points: vec![],
            faces: vec![],
            removed: BTreeSet::new(),
            indexed: true,
        };
        let mut primary = None;
        for key in keys {
            let mut part = geometry(rev, key)?;
            let transform = node::Transform::new(rev.src()?.world(key.node)?);
            if transform.mirrored != *primary.get_or_insert(transform.mirrored) {
                for f in &mut part.faces {
                    f.swap(1, 2);
                }
            }
            let first_vertex = g.points.len();
            ranges.push(Range {
                key,
                first_vertex,
                vertex_count: part.points.len(),
                first_face: g.faces.len(),
                face_count: part.faces.len(),
                transform,
            });
            g.indexed &= part.indexed;
            g.points.extend(part.points);
            g.faces
                .extend(part.faces.into_iter().map(|f| f.map(|v| v + first_vertex)));
            g.removed
                .extend(part.removed.into_iter().map(|v| v + first_vertex));
        }
        let mut a = Self {
            g,
            ranges,
            raw: BTreeMap::new(),
            seam_gap: ZERO,
        };
        if a.cross_node() {
            a.join_seams()?;
        }
        Ok(a)
    }
    fn vertex(&self, id: usize) -> (usize, usize) {
        let part = self.ranges.partition_point(|r| r.first_vertex <= id) - 1;
        (part, id - self.ranges[part].first_vertex)
    }
    fn face(&self, id: usize) -> (usize, usize) {
        let part = self.ranges.partition_point(|r| r.first_face <= id) - 1;
        (part, id - self.ranges[part].first_face)
    }
    // Detection chooses a representative at every coincident position. Recover
    // all copies on each side before reading or repairing the shading frame.
    fn charts(&self, band: &Band) -> Vec<Band> {
        let mut stations = BTreeMap::new();
        for (i, s) in band.sections.iter().enumerate() {
            for &v in &s.ids {
                stations.insert(self.g.points[v], i);
            }
        }
        let mut charts: Vec<_> = self
            .ranges
            .iter()
            .map(|_| Band {
                sections: vec![],
                faces: BTreeSet::new(),
                supports: Default::default(),
                kind: band.kind.clone(),
                confidence: band.confidence,
                ambiguity: vec![],
            })
            .collect();
        let mut copies = BTreeMap::<(usize, usize), BTreeSet<usize>>::new();
        for &id in &band.faces {
            let (p, f) = self.face(id);
            charts[p].faces.insert(f);
            for v in self.g.faces[id] {
                if let Some(&s) = stations.get(&self.g.points[v]) {
                    copies
                        .entry((p, s))
                        .or_default()
                        .insert(v - self.ranges[p].first_vertex);
                }
            }
        }
        for ((p, i), ids) in copies {
            charts[p].sections.push(Section {
                ids: ids.into_iter().collect(),
                ..band.sections[i]
            });
        }
        charts
    }
    fn frames(&self, band: &Band) -> Result<Option<Frames>> {
        if band.kind != "curvature_blend" {
            return Ok(None);
        }
        normals::joint_targets(&self.g, band, self.ranges[0].transform.mirrored).map(Some)
    }
    fn shading(&self, rev: &Revision, charts: &[Band], frames: Option<&Frames>) -> Result<Value> {
        let mut reports = vec![];
        let mut maximum = ZERO;
        let mut available = false;
        for (r, b) in self.ranges.iter().zip(charts) {
            if b.sections.is_empty() {
                continue;
            }
            let mut row = if let Some(targets) = frames {
                normals::inspect_targets(rev, r.key, r.frames(targets))?
            } else {
                normals::inspect(rev, r.key, b)?
            };
            row["key"] = json!(r.key);
            maximum = maximum.max(scalar(&row["max_normal_error_deg"])?);
            available |= row["available"] == true;
            reports.push(row);
        }
        Ok(json!({"available":available,"max_normal_error_deg":maximum,"primitives":reports}))
    }
}

fn conflict(reason: &str) -> Error {
    Error::new("fillet_attribute_conflict", reason)
}

pub(super) fn run(session: &mut Session, key: Key, c: &Value) -> Result<Value> {
    let revision = session.replay_identity()?;
    run_at(session, key, c, &revision, None)
}

pub(super) fn run_at(
    session: &mut Session,
    key: Key,
    c: &Value,
    revision: &str,
    window: Option<&Window>,
) -> Result<Value> {
    let op = c["op"].as_str().unwrap();
    let write = protocol::edits(op);
    let requested = c["fillet_id"].as_str();
    if c["revision"].as_str().is_some_and(|x| x != revision)
        || requested.is_some_and(|x| x.split(':').nth(1) != Some(revision))
    {
        return Err(Error::new(
            "fillet_stale_revision",
            "detect again after a session change",
        )
        .details(json!({"revision":revision})));
    }
    let rev = &session.current;
    let primary = rev.region.as_ref().filter(|r| r.key == key);
    if write && (rev.native.is_some() || primary.is_none_or(|r| r.free.is_empty())) {
        return Err(Error::new(
            "fillet_support_missing",
            "select and unlock the primary primitive",
        ));
    }
    if c["scope"] == "selection" && primary.is_none() {
        return Err(bad("select a matching primary region"));
    }
    let mut extra = Vec::<protocol::Companion>::deserialize(&c["primitives"]).map_err(bad)?;
    extra.sort_unstable_by_key(|p| p.key);
    if extra.is_empty()
        || extra.iter().any(|p| p.key == key)
        || extra.windows(2).any(|p| p[0].key == p[1].key)
    {
        return Err(bad(
            "primitives requires distinct additional node/primitive keys",
        ));
    }
    let assembly = Assembly::read(rev, std::iter::once(key).chain(extra.iter().map(|p| p.key)))?;
    let g = &assembly.g;
    if write && !g.indexed {
        return Err(bad("joint writes require indexed triangles"));
    }
    let mut regions = vec![];
    if let Some(r) = primary {
        regions.push(r.clone());
    }
    for (p, range) in extra.into_iter().zip(&assembly.ranges[1..]) {
        let mut selected = BTreeSet::new();
        for v in p.vertices {
            if v >= range.vertex_count
                || g.removed.contains(&(range.first_vertex + v))
                || !selected.insert(v)
            {
                return Err(bad("expected distinct active primitive vertices")
                    .details(json!({"key":p.key,"vertex":v})));
            }
        }
        regions.push(Region {
            key: p.key,
            free: selected.clone(),
            selected,
            thickness: vec![],
        });
    }
    let mut selected = BTreeSet::new();
    if primary.is_some() && c["scope"] != "primitive" {
        for (r, range) in regions.iter().zip(&assembly.ranges) {
            selected.extend(r.selected.iter().map(|&v| range.first_vertex + v));
        }
    }
    if op == "analyze_curvature" {
        if selected.is_empty() {
            selected.extend((0..g.points.len()).filter(|i| !g.removed.contains(i)));
        }
        return Ok(
            json!({"key":key,"revision":revision,"primitive_ranges":assembly.ranges,"committed":false,"curvature":diagnostics::curvature(g,&selected)?}),
        );
    }
    let tolerance = parameter(c, "detection_tolerance_mm", ONE / num(100))?;
    if tolerance <= ZERO {
        return Err(bad("positive detection_tolerance_mm required"));
    }
    let mut bands = if c.get("recovery").is_some() {
        vec![]
    } else if let Some(w) = window {
        w.detect(g, &selected, tolerance)?
    } else {
        detection::detect(g, &selected, tolerance)?
    };
    if bands.is_empty() {
        bands = recovery::recover(g, &selected, tolerance, c)?;
    }
    if !write {
        for b in &mut bands {
            fitting::apply(g, b, c)?;
        }
    }
    bands.retain(|b| {
        let sign = assembly.convexity(b);
        !(sign == "convex" && c["include_convex"] == false
            || sign == "concave" && c["include_concave"] == false
            || c["include_damaged"] == false
                && (b.kind == "recovered_plane_plane"
                    || !classify(g, b, tolerance).0.is_empty()
                    || !broken_cells(g, b).is_empty()))
    });
    let binding = artifact::hash(&serde_json::to_vec(&assembly.ranges).map_err(bad)?);
    let mut ids = bands
        .iter()
        .map(|b| {
            let mut id = format!("{}:joint:{binding}", band_id(key, b, revision)?);
            if let Some(w) = window {
                id.push(':');
                id.push_str(&w.mapping_id);
            }
            Ok(id)
        })
        .collect::<Result<Vec<_>>>()?;
    let corner = op == "blend_corner"
        || op == "repair_fillet_auto" && c["allowed_strategies"] == json!(["corner_blend"])
        || op == "rebuild_fillet"
            && matches!(c["method"].as_str(), Some("coons" | "hermite" | "bicubic"));
    if let Some(id) = requested {
        let i = ids
            .iter()
            .position(|s| s == id)
            .ok_or_else(|| Error::new("fillet_not_found", "ID not present in this joint scope"))?;
        ids.swap(0, i);
        bands.swap(0, i);
        if !corner || op == "rebuild_fillet" {
            ids.truncate(1);
            bands.truncate(1);
        }
    }
    let ambiguous = (!corner && bands.len() > 1) || bands.iter().any(|b| !b.ambiguity.is_empty());
    if !write || ambiguous || bands.is_empty() {
        let fillets = bands
            .iter()
            .zip(&ids)
            .map(|(b, id)| {
                let mut v = describe_band(rev, key, g, b, (id, revision), tolerance, false)?;
                if assembly.ranges[0].transform.mirrored {
                    v["convexity"] = json!(assembly.convexity(b));
                }
                if op == "analyze_fillet" {
                    v["geometry"] = diagnostics::measure(g, b)?;
                    v["shading"] =
                        assembly.shading(rev, &assembly.charts(b), assembly.frames(b)?.as_ref())?;
                }
                Ok(v)
            })
            .collect::<Result<Vec<_>>>()?;
        let status = if bands.is_empty() {
            "fillet_not_found"
        } else if ambiguous {
            "fillet_ambiguous"
        } else {
            "success"
        };
        let mut report = json!({"key":key,"revision":revision,"primitive_ranges":assembly.ranges,"status":status,"fillets":fillets,"junctions":junctions(g,&bands,&ids),"committed":false});
        if write && op != "repair_fillet_auto" {
            return Err(Error::new(status, "select one unambiguous joint band").details(report));
        }
        if let Some(opts) = c.get("visualization") {
            if bands.len() != 1 {
                return Err(Error::new(status, "visualization requires one joint band"));
            }
            let keys: Vec<_> = assembly.ranges.iter().map(|r| r.key).collect();
            report["visualization"] = visual::joint(session, None, &keys, &bands[0], opts, None)?;
        }
        return Ok(report);
    }
    let mut report = edit::choose(session, &assembly, &regions, &bands, c)?;
    if corner {
        report["incident_fillet_ids"] = json!(ids);
    }
    report["key"] = json!(key);
    report["primitive_ranges"] = json!(assembly.ranges);
    report["revision"] = json!(revision);
    report["fillet_id"] = json!(ids[0]);
    Ok(report)
}
