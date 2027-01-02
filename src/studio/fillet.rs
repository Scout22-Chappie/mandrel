//! Revision-bound reconstruction of supported blends in world millimetres.
use super::*;
mod attributes;
mod corner;
mod detection;
mod diagnostics;
mod fitting;
mod g2;
mod joint;
pub(super) use joint::joined_geometry;
mod local;
mod recovery;
pub(super) use local::Window;
mod normals;
mod protocol;
mod reconstruction;
mod stitch;
mod surface;
#[cfg(test)]
mod tests;
mod trial;
mod visual;
pub(super) use protocol::*;

#[derive(Clone)]
struct Band {
    sections: Vec<Section>,
    faces: BTreeSet<usize>,
    supports: [BTreeSet<usize>; 2],
    kind: String,
    confidence: Q,
    ambiguity: Vec<String>,
}
#[derive(Clone)]
struct Section {
    ids: Vec<usize>,
    center: V3,
    axis: V3,
    radius: Q,
    normals: [V3; 2],
}

fn scalar(v: &Value) -> Result<Q> {
    serde_json::from_value(v.clone()).map_err(bad)
}
fn parameter(c: &Value, name: &str, default: Q) -> Result<Q> {
    c.get(name).map_or(Ok(default), scalar)
}
use overview::world_geometry as geometry;
fn band_id(key: Key, b: &Band, rev: &str) -> Result<String> {
    let bytes = serde_json::to_vec(&(
        key,
        &b.faces,
        &b.supports,
        b.sections.iter().map(|s| &s.ids).collect::<Vec<_>>(),
    ))
    .map_err(bad)?;
    Ok(format!("fillet:{rev}:{}", artifact::hash(&bytes)))
}
fn classify(g: &Geometry, b: &Band, tolerance: Q) -> (Vec<usize>, Q, Q) {
    let mut damaged = vec![];
    let mut min = Q::MAX;
    let mut max = ZERO;
    for s in &b.sections {
        for &i in &s.ids {
            let r = (g.points[i] - s.center)
                .reject_from_normalized(s.axis)
                .length();
            min = min.min(r);
            max = max.max(r);
            if (r - s.radius).abs() > tolerance {
                damaged.push(i);
            }
        }
    }
    (damaged, min, max)
}
// Interior strip edges occur twice with opposite winding, including across
// split attribute rows. Open ends and the two trim lines are intentional.
fn broken_cells(g: &Geometry, b: &Band) -> Vec<[usize; 2]> {
    let mut incidences = BTreeMap::<_, usize>::new();
    for &face in &b.faces {
        for (a, c) in edges(g.faces[face]) {
            *incidences.entry((g.points[a], g.points[c])).or_default() += 1;
        }
    }
    let mut missing = vec![];
    let mut check = |i: usize, j: usize| {
        let (p, q) = (g.points[i], g.points[j]);
        if incidences.get(&(p, q)) != Some(&1) || incidences.get(&(q, p)) != Some(&1) {
            missing.push([i, j]);
        }
    };
    for s in b
        .sections
        .iter()
        .skip(1)
        .take(b.sections.len().saturating_sub(2))
    {
        for pair in s.ids.windows(2) {
            check(pair[0], pair[1]);
        }
    }
    for pair in b.sections.windows(2) {
        if pair[0].ids.len() == pair[1].ids.len() {
            for j in 1..pair[0].ids.len() - 1 {
                check(pair[0].ids[j], pair[1].ids[j]);
            }
        }
    }
    missing
}

fn describe_band(
    rev: &Revision,
    key: Key,
    g: &Geometry,
    b: &Band,
    (id, revision): (&str, &str),
    tolerance: Q,
    analysis: bool,
) -> Result<Value> {
    let (damage, min, max) = classify(g, b, tolerance);
    let broken = broken_cells(g, b);
    let vertices: BTreeSet<_> = b
        .sections
        .iter()
        .flat_map(|s| s.ids.iter().copied())
        .collect();
    let mut radii: Vec<_> = b.sections.iter().map(|s| s.radius).collect();
    radii.sort();
    let sections:Vec<_>=b.sections.iter().map(|s|json!({"vertices":s.ids,"axis":s.axis,"radius_mm":s.radius,
        "contacts_mm":s.normals.map(|n|s.center+n*s.radius),"tangents":s.normals.map(|n|s.axis.cross(n)),
        "support_intersection_mm":(ONE+s.normals[0].dot(s.normals[1])>ZERO).then(||s.center+(s.normals[0]+s.normals[1])*(s.radius/(ONE+s.normals[0].dot(s.normals[1]))))})).collect();
    let mut result = json!({"fillet_id":id,"revision":revision,"fillet_type":b.kind,"convexity":detection::convexity(g,b),
        "vertices":vertices,"faces":b.faces,"support_faces":b.supports,"support_types":detection::support_kinds(g,b),
        "estimated_radius_mm":radii[radii.len()/2],"radius_range_mm":[min,max],"confidence":b.confidence,
        "centerline":b.sections.iter().map(|s|s.center).collect::<Vec<_>>(),"sections":sections,"ambiguity":b.ambiguity,
        "damaged_regions":damage,"recommended_actions":if !b.ambiguity.is_empty(){vec!["analyze_fillet"]}else if damage.is_empty(){vec!["analyze_curvature"]}else{vec!["repair_fillet","rebuild_fillet"]}});
    if !broken.is_empty() || b.kind == "recovered_plane_plane" {
        result["broken_edges"] = json!(broken);
        result["recommended_actions"] = json!(["rebuild_fillet"]);
    }
    if analysis {
        result["geometry"] = diagnostics::measure(g, b)?;
        result["shading"] = inspect_shading(rev, key, b)?;
    }
    Ok(result)
}
fn inspect_shading(rev: &Revision, key: Key, b: &Band) -> Result<Value> {
    if b.kind == "recovered_plane_plane" && b.sections.iter().all(|s| s.ids.len() == 2) {
        Ok(json!({"available":false,"reason":"absent_source_profile"}))
    } else {
        normals::inspect(rev, key, b)
    }
}
fn junctions(g: &Geometry, bands: &[Band], ids: &[String]) -> Vec<Value> {
    if bands.len() > 1 {
        let mut adjacency = BTreeMap::<V3, BTreeSet<usize>>::new();
        for (i, b) in bands.iter().enumerate() {
            for s in [b.sections.first().unwrap(), b.sections.last().unwrap()] {
                for &v in [s.ids.first().unwrap(), s.ids.last().unwrap()] {
                    adjacency.entry(g.points[v]).or_default().insert(i);
                }
            }
        }
        let mut graph = vec![BTreeSet::new(); bands.len()];
        for indices in adjacency.values().filter(|v| v.len() > 1) {
            for &i in indices {
                graph[i].extend(indices.iter().copied());
            }
        }
        let mut groups = vec![];
        for i in 0..graph.len() {
            if graph[i].is_empty() {
                continue;
            }
            let mut stack = vec![i];
            let mut group = BTreeSet::new();
            while let Some(j) = stack.pop() {
                if group.insert(j) {
                    stack.extend(std::mem::take(&mut graph[j]));
                }
            }
            groups.push(json!({"type":if group.len()==2{"two_way"}else{"multi_way"},"fillet_ids":group.iter().map(|&j|&ids[j]).collect::<Vec<_>>()}));
        }
        groups
    } else {
        vec![]
    }
}
fn execute(session: &mut Session, c: Value) -> Result<Value> {
    let key = match c.get("key") {
        Some(v) => serde_json::from_value(v.clone()).map_err(bad)?,
        None => {
            session
                .current
                .region
                .as_ref()
                .ok_or_else(|| bad("supply key or select a primitive"))?
                .key
        }
    };
    let outcome = if c["scope"] == "local" {
        local::run(session, key, &c)
    } else if c.get("primitives").is_some() {
        joint::run(session, key, &c)
    } else {
        process(session, key, &c)
    };
    outcome.map_err(|mut e|{
        let details=e.details.take();
        e.part(&format!("node:{}:primitive:{}",key.node,key.primitive)).details(json!({"key":key,"fillet_id":c["fillet_id"],"stage":c["op"],"evidence":details,"suggestion":"Analyze the current selection, inspect support contacts and measured constraints, then preview again."}))
    })
}
fn process(session: &mut Session, key: Key, c: &Value) -> Result<Value> {
    let revision = session.replay_identity()?;
    process_at(session, key, c, &revision, None)
}
fn process_at(
    session: &mut Session,
    key: Key,
    c: &Value,
    revision: &str,
    window: Option<&Window>,
) -> Result<Value> {
    let op = c["op"].as_str().ok_or_else(|| bad("missing op"))?;
    let rev = &session.current;
    let region = rev.region.as_ref().filter(|r| r.key == key);
    let whole = BTreeSet::new();
    let selected = match c["scope"].as_str() {
        Some("primitive") => &whole,
        Some("selection") => {
            &region
                .ok_or_else(|| bad("select a matching region"))?
                .selected
        }
        _ => region.map_or(&whole, |r| &r.selected),
    };
    let requested = c["fillet_id"].as_str();
    if c["revision"].as_str().is_some_and(|r| r != revision)
        || requested.is_some_and(|id| id.split(':').nth(1) != Some(revision))
    {
        return Err(Error::new(
            "fillet_stale_revision",
            "detect again after a session change",
        )
        .details(json!({"revision":revision,"expected":c["revision"]})));
    }
    let g = geometry(rev, key)?;
    if op == "analyze_curvature" {
        let all;
        let ids = if selected.is_empty() {
            all = (0..g.points.len())
                .filter(|i| !g.removed.contains(i))
                .collect();
            &all
        } else {
            selected
        };
        return Ok(
            json!({"key":key,"revision":revision,"curvature":diagnostics::curvature(&g,ids)?,"committed":false}),
        );
    }
    let tolerance = parameter(c, "detection_tolerance_mm", ONE / num(100))?;
    if tolerance <= ZERO {
        return Err(bad("positive detection_tolerance_mm required"));
    }
    let mut bands = if c.get("recovery").is_some() {
        recovery::recover(&g, selected, tolerance, c)?
    } else {
        let found = match window {
            None => detection::detect(&g, selected, tolerance)?,
            Some(window) => window.detect(&g, selected, tolerance)?,
        };
        if found.is_empty() && !selected.is_empty() && !detection::coplanar(&g.points) {
            recovery::recover(&g, selected, tolerance, c)?
        } else {
            found
        }
    };
    if matches!(op, "detect_fillet" | "analyze_fillet") {
        for band in &mut bands {
            fitting::apply(&g, band, c)?;
        }
    }
    bands.retain(|b| {
        let sign = detection::convexity(&g, b);
        !(sign == "convex" && c["include_convex"] == false
            || sign == "concave" && c["include_concave"] == false
            || c["include_damaged"] == false
                && (b.kind == "recovered_plane_plane"
                    || !classify(&g, b, tolerance).0.is_empty()
                    || !broken_cells(&g, b).is_empty()))
    });
    let mut ids = bands
        .iter()
        .map(|b| {
            let mut id = band_id(key, b, revision)?;
            if let Some(w) = window {
                id.push(':');
                id.push_str(&w.mapping_id);
            }
            Ok(id)
        })
        .collect::<Result<Vec<_>>>()?;
    if let Some(id) = requested {
        let i = ids
            .iter()
            .position(|s| s == id)
            .ok_or_else(|| Error::new("fillet_not_found", "ID not present in this scope"))?;
        bands.swap(0, i);
        ids.swap(0, i);
        if op != "blend_corner" {
            bands.truncate(1);
            ids.truncate(1);
        }
    }
    let read = matches!(op, "detect_fillet" | "analyze_fillet");
    let joint = op == "blend_corner"
        || op == "repair_fillet_auto" && c["allowed_strategies"] == json!(["corner_blend"]);
    let ambiguous = bands.iter().any(|b| !b.ambiguity.is_empty()) || (bands.len() > 1 && !joint);
    let junctions = junctions(&g, &bands, &ids);
    if read || ambiguous || bands.is_empty() {
        let fillets = bands
            .iter()
            .zip(&ids)
            .map(|(b, id)| {
                describe_band(
                    rev,
                    key,
                    &g,
                    b,
                    (id, revision),
                    tolerance,
                    op == "analyze_fillet",
                )
            })
            .collect::<Result<Vec<_>>>()?;
        let status = if bands.is_empty() {
            "fillet_not_found"
        } else if ambiguous {
            "fillet_ambiguous"
        } else {
            "success"
        };
        let mut result = json!({"status":status,"revision":revision,"key":key,"fillets":fillets,"junctions":junctions,"committed":false});
        if !read && op != "repair_fillet_auto" {
            return Err(
                Error::new(status, "select one unambiguous supported fillet").details(result),
            );
        }
        if let Some(opts) = c.get("visualization") {
            if bands.len() != 1 {
                return Err(Error::new(status, "visualization requires one band"));
            }
            result["visualization"] = visual::render(session, key, &bands[0], opts)?;
        }
        return Ok(result);
    }
    if rev.native.is_some() || !g.indexed || region.is_none_or(|r| r.free.is_empty()) {
        return Err(Error::new(
            "fillet_support_missing",
            "select and unlock a region on an editable indexed mesh",
        ));
    }
    trial::choose(session, key, &g, &bands, &ids[0], revision, c)
}
