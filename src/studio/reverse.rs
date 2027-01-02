//! Model-only extraction. Reference evidence first enters at comparison.
use super::*;
use crate::cli::Adapter;
use subpixel::{nearest, segments};

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Source {
    Geometry,
    Clay,
    Manual,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Reverse {
    reference: String,
    source: Source,
    path: PathBuf,
    model_lines: Option<PathBuf>,
    adapter: Option<Adapter>,
    supersample: Option<usize>,
    tile_px: Option<usize>,
    crease_deg: Option<Q>,
    pose: Option<glb::Pose>,
    overlay: Option<PathBuf>,
    svg: Option<PathBuf>,
    clay: Option<PathBuf>,
    #[serde(default)]
    edits: Vec<Edit>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Edit {
    Draw {
        id: String,
        key: Key,
        role: String,
        closed: bool,
        points_px: Vec<V2>,
    },
    Replace {
        id: String,
        start: usize,
        end: usize,
        points_px: Vec<V2>,
    },
    Remove {
        id: String,
    },
    Undo,
}
#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Blue {
    id: String,
    source: String,
    key: Key,
    part: String,
    role: String,
    closed: bool,
    points_px: Vec<V2>,
    confidence: Q,
    visible_intervals: Vec<Value>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: String,
    model: String,
    camera: String,
    size: [usize; 2],
    pose: Option<glb::Pose>,
    projection_px: Q,
    parameters: Value,
    render: Value,
    automatic: Vec<Blue>,
    lines: Vec<Blue>,
    history: Vec<Vec<Blue>>,
    hidden: Vec<Value>,
    ambiguous: Vec<Value>,
    clipped: Vec<Value>,
}
fn fingerprint(value: &impl Serialize) -> Result<String> {
    Ok(artifact::hash(&serde_json::to_vec(value).map_err(bad)?))
}
fn frame(rev: &Revision, reference: &str) -> Result<[usize; 2]> {
    let r = rev.view.reference()?;
    if r.id != reference {
        return Err(bad("wrong reference"));
    }
    rev.view.camera()?;
    Ok(r.size)
}
fn part(src: &glb::Source, key: Key) -> String {
    src.doc["nodes"][key.node]["name"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("node.{}", key.node))
}
fn identity(rev: &Revision, pose: Option<&glb::Pose>) -> Result<(String, String)> {
    let src = rev.src()?;
    let mut hashes = vec![];
    for key in blockout::keys(src)? {
        let g = if let Some(p) = pose {
            p.evaluate(src, &rev.changes, key)?
        } else {
            src.geometry(key, &rev.changes)?
        };
        hashes.push(fingerprint(&(
            key,
            part(src, key),
            g.points,
            g.faces,
            g.removed,
            src.world(key.node)?.columns(),
        ))?);
    }
    Ok((
        fingerprint(&hashes)?,
        fingerprint(&(rev.view.camera()?, rev.view.reference()?.size))?,
    ))
}
fn read(rev: &Revision, path: &Path, pose: Option<&glb::Pose>) -> Result<Document> {
    let d: Document =
        serde_json::from_value(strict_json(&crate::script::read(path)?)?).map_err(bad)?;
    let (model, camera) = identity(rev, pose)?;
    let keys = blockout::keys(rev.src()?)?;
    for piece in d.hidden.iter().chain(&d.clipped) {
        let key: Key = serde_json::from_value(piece["key"].clone()).map_err(bad)?;
        if !keys.contains(&key) {
            return Err(bad("unknown visibility key"));
        }
    }
    if d.projection_px < ZERO {
        return Err(bad("negative projection uncertainty"));
    }
    if d.model != model
        || d.camera != camera
        || json!(d.pose) != json!(pose)
        || d.size != rev.view.reference()?.size
        || d.version != env!("CARGO_PKG_VERSION")
    {
        return Err(Error::new(
            "stale_model_lines",
            "model, camera, pose, dimensions or version changed",
        )
        .details(json!({"expected":[model,camera,pose],"actual":[d.model,d.camera,d.pose]})));
    }
    for list in d.history.iter().chain([&d.automatic, &d.lines]) {
        let mut ids = BTreeSet::new();
        for l in list {
            redline::id(&l.id)?;
            if !ids.insert(&l.id)
                || !keys.contains(&l.key)
                || part(rev.src()?, l.key) != l.part
                || !(ZERO..=ONE).contains(&l.confidence)
            {
                return Err(bad(format!("invalid model line {}", l.id)));
            }
            validate(l, d.size)?;
        }
    }
    Ok(d)
}
fn validate(l: &Blue, [w, h]: [usize; 2]) -> Result<()> {
    if l.points_px.len() < (if l.closed { 3 } else { 2 })
        || l.points_px
            .iter()
            .any(|p| p.min_element() < ZERO || p.x > num(w) || p.y > num(h))
        || segments(&l.points_px, l.closed).any(|(a, b)| a == b)
        || !matches!(
            l.role.as_str(),
            "outer" | "hole" | "crease" | "seam" | "boundary" | "occlusion" | "shading"
        )
    {
        return Err(bad(format!("invalid role or points for {}", l.id)));
    }
    Ok(())
}
fn destinations(paths: &[(Option<&Path>, &str)]) -> Result<()> {
    let mut used = BTreeSet::new();
    for &(p, ext) in paths {
        if let Some(p) = p {
            let full = std::path::absolute(p).map_err(bad)?;
            if p.extension().is_none_or(|s| s != ext)
                || p.exists()
                || !used.insert(full.to_string_lossy().to_lowercase())
            {
                return Err(bad(format!(
                    "expected distinct new .{ext} output {}",
                    p.display()
                )));
            }
        }
    }
    Ok(())
}
fn save(path: &Path, v: &impl Serialize) -> Result<()> {
    output(path, &serde_json::to_vec_pretty(v).map_err(bad)?)
}
fn pair(piece: &Value) -> Result<[V2; 2]> {
    serde_json::from_value(piece["points_px"].clone()).map_err(bad)
}
// Test a projected feature against the measured mask/ID discontinuity.
// Subpixel centre of a transition is halfway between adjacent texel centres.
fn support(f: &clay::Exposure, id: u32, [a, b]: [V2; 2], s: usize) -> (Q, Q) {
    let [w, h] = f.size;
    let n = (a.distance(b) * num(s)).ceil().int().max(1) as usize;
    let normal = (b - a).normalize().perp() * num(3) / TWO;
    let mut hits = 0usize;
    let mut offset = ZERO;
    for i in 0..n {
        let p = a.lerp(b, (num(i) + MID) / num(n)) * num(s);
        let sample = |p: V2| {
            if p.min_element() < ZERO || p.x >= num(w) || p.y >= num(h) {
                0
            } else {
                f.ids[p.y.int() as usize * w + p.x.int() as usize]
            }
        };
        if (sample(p - normal) == id) != (sample(p + normal) == id) {
            let (mut l, mut h) = (-ONE, ONE);
            let inside = sample(p - normal) == id;
            for _ in 0..10 {
                let m = (l + h) * MID;
                if (sample(p + normal * m) == id) == inside {
                    l = m
                } else {
                    h = m
                }
            }
            offset += (l + h) * MID * num(3) / TWO;
            hits += 1
        }
    }
    (
        num(hits) / num(n),
        if hits > 0 {
            offset / num(hits) / num(s)
        } else {
            ZERO
        },
    )
}
fn extract(rev: &Revision, args: &Reverse) -> Result<(Document, Vec<u8>)> {
    let size = frame(rev, &args.reference)?;
    let [w, h] = size;
    let s = args.supersample.unwrap_or(1);
    let plan = clay::plan(size, s, args.tile_px)?;
    let angle = args.crease_deg.unwrap_or(num(35));
    if !(ZERO < angle && angle < num(180)) || args.adapter.is_some_and(|a| a != Adapter::Hardware) {
        return Err(bad("crease_deg in (0,180), hardware adapter only"));
    }
    let src = rev.src()?;
    let pose = args.pose.as_ref();
    let (model, camera) = identity(rev, pose)?;
    let mut canvas = vec![255; w * h * 4];
    let exposure = if args.source != Source::Geometry || args.clay.is_some() {
        let f = clay::expose(src, &rev.changes, rev.view.camera()?, pose, plan, s)?;
        for (k, p) in canvas.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0u32; 3];
            for j in 0..s {
                for i in 0..s {
                    let index = ((k / w * s + j) * w * s + k % w * s + i) * 4;
                    for c in 0..3 {
                        sum[c] += if f.rgba[index + 3] == 0 {
                            255
                        } else {
                            u32::from(f.rgba[index + c])
                        }
                    }
                }
            }
            for c in 0..3 {
                p[c] = (sum[c] / (s * s) as u32) as u8
            }
        }
        Some(f)
    } else {
        None
    };
    let mut vis = if args.source == Source::Manual {
        silhouette::Visibility::default()
    } else {
        silhouette::independent(rev, pose, angle)?
    };
    let keys = blockout::keys(src)?;
    for clip in &mut vis.clipped {
        let key: Key = serde_json::from_value(clip["key"].clone()).map_err(bad)?;
        clip["part"] = json!(part(src, key));
    }
    let mut lines = vec![];
    let mut edges = vec![];
    for mut v in vis.visible.drain(..) {
        let key: Key = serde_json::from_value(v["key"].clone()).map_err(bad)?;
        let [a, b] = pair(&v)?;
        if a == b {
            continue;
        }
        let role = v["role"].as_str().unwrap().to_owned();
        if args.source == Source::Clay {
            let (confidence, offset) = support(
                exposure.as_ref().unwrap(),
                (keys.iter().position(|k| *k == key).unwrap() + 1) as u32,
                [a, b],
                s,
            );
            v["mask_support"] = json!(confidence);
            v["normal_offset_px"] = json!(offset);
            if role == "outer" && confidence == ZERO && v["scene_boundary"] == true {
                v["reason"] = json!("no raster support");
                vis.ambiguous.push(v);
                continue;
            }
        }
        edges.push((key, role, a, b, v));
    }
    // Join only unique continuations with an identical endpoint, preserving
    // the original directed source intervals and all occlusion cuts.
    let mut starts = BTreeMap::<_, Vec<usize>>::new();
    let mut ends = BTreeMap::<_, usize>::new();
    for (i, (k, r, a, b, _)) in edges.iter().enumerate() {
        starts.entry((*k, r, a.to_array())).or_default().push(i);
        *ends.entry((*k, r, b.to_array())).or_default() += 1;
    }
    let mut order: Vec<_> = (0..edges.len()).collect();
    order.sort_by_key(|&i| {
        let (k, r, a, _, _) = &edges[i];
        ends.contains_key(&(*k, r, a.to_array()))
    });
    let mut used = vec![false; edges.len()];
    for mut i in order {
        if used[i] {
            continue;
        }
        let (key, role, a, _, _) = &edges[i];
        let mut points = vec![*a];
        let mut pieces = vec![];
        let closed = loop {
            used[i] = true;
            let (_, _, _, b, v) = &edges[i];
            pieces.push(v.clone());
            if b == a && points.len() >= 3 {
                break true;
            }
            points.push(*b);
            let at = (*key, role, b.to_array());
            let Some(next) = starts.get(&at) else {
                break false;
            };
            // An occluder's triangulation can subdivide a fully visible
            // crease. Preserve the pieces, but do not start a new chain at
            // a cut unless the source edge changes or visibility breaks.
            if next.len() != 1
                || ends[&at] != 1
                || used[next[0]]
                || role == "crease" && v["edge"] != edges[next[0]].4["edge"]
            {
                break false;
            }
            i = next[0];
        };
        let hole = closed && role == "outer" && redline::area(&points) > ZERO;
        if args.source == Source::Clay && role == "outer" {
            let normals = segments(&points, closed)
                .zip(&pieces)
                .map(|((a, b), v)| {
                    (
                        (b - a).normalize().perp(),
                        v["normal_offset_px"].fixed_value().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            for (j, p) in points.iter_mut().enumerate() {
                let (u, x) = normals[(j + normals.len() - 1) % normals.len()];
                let (v, y) = normals[j % normals.len()];
                let delta = if !closed && j == 0 {
                    v * y
                } else if !closed && j == normals.len() {
                    u * x
                } else if u.perp_dot(v).abs() < ONE / num(10) {
                    (u * x + v * y) * MID
                } else {
                    (u.perp() * y - v.perp() * x) / u.perp_dot(v)
                };
                let q = *p + delta;
                if q.min_element() >= ZERO
                    && q.x <= num(w)
                    && q.y <= num(h)
                    && delta.length() <= ONE / num(s)
                {
                    *p = q
                }
            }
        }
        let origin = if args.source == Source::Clay {
            "clay"
        } else {
            "geometry"
        };
        lines.push(Blue {
            id: format!("auto.{}.{}.{}", key.node, key.primitive, lines.len()),
            source: origin.into(),
            key: *key,
            part: part(src, *key),
            role: if hole { "hole".into() } else { role.clone() },
            closed,
            points_px: points,
            confidence: ONE,
            visible_intervals: pieces,
        });
    }
    if args.source == Source::Clay {
        for (index, seg, rms) in vision::shading(exposure.as_ref().unwrap(), s) {
            let key = keys[index];
            if seg[0] == seg[1]
                || seg
                    .iter()
                    .any(|p| p.min_element() < ZERO || p.x > num(w) || p.y > num(h))
            {
                continue;
            }
            lines.push(Blue {
                id: format!("shade.{}", lines.len()),
                source: "photometric_candidate".into(),
                key,
                part: part(src, key),
                role: "shading".into(),
                closed: false,
                points_px: seg.to_vec(),
                confidence: ONE / num(4),
                visible_intervals: vec![json!({"fit_rms_px":rms,"interval":[0,1]})],
            });
        }
    }
    let render = exposure.map_or(Value::Null, |f| f.info);
    Ok((
        Document {
            version: env!("CARGO_PKG_VERSION").into(),
            model,
            camera,
            size,
            pose: args.pose.clone(),
            projection_px: vis.projection_px,
            parameters: json!({"source":args.source,"supersample":s,"tile_px":plan[2],"crease_deg":angle,"origin":"upper_left","pixel_center":[MID,MID],"units":"px"}),
            render,
            automatic: lines.clone(),
            lines,
            history: vec![],
            hidden: vis.hidden,
            ambiguous: vis.ambiguous,
            clipped: vis.clipped,
        },
        canvas,
    ))
}
const BLUE: [u8; 4] = [0, 85, 255, 255];
pub(super) fn run(rev: &Revision, args: Reverse) -> Result<Value> {
    destinations(&[
        (Some(&args.path), "json"),
        (args.svg.as_deref(), "svg"),
        (args.overlay.as_deref(), "png"),
        (args.clay.as_deref(), "png"),
    ])?;
    let (mut doc, mut canvas) = extract(rev, &args)?;
    if let Some(p) = &args.model_lines {
        if args.source != Source::Manual {
            return Err(bad("reload edits with source manual"));
        }
        doc = read(rev, p, args.pose.as_ref())?;
    }
    let keys = blockout::keys(rev.src()?)?;
    for edit in args.edits {
        if matches!(edit, Edit::Undo) {
            doc.lines = doc.history.pop().ok_or_else(|| bad("empty blue history"))?;
            continue;
        }
        doc.history.push(doc.lines.clone());
        match edit {
            Edit::Draw {
                id,
                key,
                role,
                closed,
                points_px,
            } => {
                redline::id(&id)?;
                if !keys.contains(&key) || doc.lines.iter().any(|l| l.id == id) {
                    return Err(bad("unknown key or duplicate blue ID"));
                }
                doc.lines.push(Blue {
                    id,
                    key,
                    role,
                    part: part(rev.src()?, key),
                    source: "manual".into(),
                    points_px,
                    closed,
                    visible_intervals: vec![],
                    confidence: ONE,
                });
            }
            Edit::Replace {
                id,
                start,
                end,
                points_px,
            } => {
                let l = doc
                    .lines
                    .iter_mut()
                    .find(|l| l.id == id)
                    .ok_or_else(|| bad("unknown blue ID"))?;
                if start > end || end > l.points_px.len() {
                    return Err(bad("invalid replacement range"));
                }
                l.points_px.splice(start..end, points_px);
                l.source = "revised".into();
                l.visible_intervals.clear();
            }
            Edit::Remove { id } => {
                let i = doc
                    .lines
                    .iter()
                    .position(|l| l.id == id)
                    .ok_or_else(|| bad("unknown blue ID"))?;
                doc.lines.remove(i);
            }
            Edit::Undo => unreachable!(),
        }
        for l in &doc.lines {
            validate(l, doc.size)?
        }
    }
    if let Some(p) = args.clay {
        clay::png(&p, doc.size, &canvas)?
    }
    let [w, h] = doc.size;
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" fill="none" stroke="blue">"#
    );
    for l in &doc.lines {
        redline::paint(&mut canvas, doc.size, &l.points_px, l.closed, BLUE);
        let d = l
            .points_px
            .iter()
            .map(|p| format!("{} {}", p.x, p.y))
            .collect::<Vec<_>>()
            .join(" L ");
        svg.push_str(&format!(
            r#"<path id="{}" d="M {}{}"/>"#,
            l.id,
            d,
            if l.closed { " Z" } else { "" }
        ));
    }
    if let Some(p) = args.svg {
        output(&p, format!("{svg}</svg>").as_bytes())?
    }
    if let Some(p) = args.overlay {
        clay::png(&p, doc.size, &canvas)?
    }
    save(&args.path, &doc)?;
    Ok(
        json!({"path":args.path,"model":doc.model,"camera":doc.camera,"count":doc.lines.len(),"adapter":doc.render["adapter"],"status":if doc.lines.is_empty(){"inconclusive"}else{"extracted"}}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Compare {
    reference: String,
    model_lines: PathBuf,
    pose: Option<glb::Pose>,
    limit_px: Q,
    overlay: Option<PathBuf>,
    heatmap: Option<PathBuf>,
    report: Option<PathBuf>,
    correction: Option<Value>,
    redrawn: Option<PathBuf>,
}
type Segment = (V2, V2);
fn distance(p: V2, lines: &[Segment]) -> Q {
    lines
        .iter()
        .map(|&(a, b)| p.distance_squared(nearest(p, a, b).0))
        .min()
        .unwrap()
        .sqrt()
}
fn metrics(a: &[Segment], b: &[Segment], limit: Q) -> Result<(Value, Q, Q)> {
    let bound = subpixel::sets(a, b, limit, 4096, 8)?;
    let mut samples = vec![];
    let (mut total, mut covered, mut sq) = (ZERO, ZERO, ZERO);
    for &(p, r) in a {
        let length = p.distance(r);
        let n = length.ceil().int().max(1) as usize;
        let weight = length / num(n);
        for i in 0..n {
            let d = distance(p.lerp(r, (num(i) + MID) / num(n)), b);
            if d <= limit {
                covered += weight
            }
            sq += weight * d * d;
            samples.push((d, weight));
        }
        total += length;
    }
    samples.sort_unstable();
    let mut arc = ZERO;
    let p95 = samples
        .iter()
        .find(|(_, weight)| {
            arc += *weight;
            arc * num(100) >= total * num(95)
        })
        .unwrap()
        .0;
    Ok((
        json!({"lower_px":bound.lower_px,"upper_px":bound.upper_px,"worst_px":bound.worst_px,"nearest_px":bound.nearest_px,"correction_px":bound.correction_px,"source_segment":bound.source_segment,"target_segment":bound.target_segment,"visible_arc_px":total,"coverage":covered/total,"samples":samples.len(),"p95_px":p95,"rms_px":(sq/total).sqrt()}),
        bound.lower_px,
        bound.upper_px,
    ))
}
fn compatible(role: &str, l: &Blue, closed: bool) -> bool {
    if l.role == "shading" || l.closed && !closed {
        return false;
    }
    match role {
        "outer" | "hole" => l.role == role || !l.closed && l.role == "outer",
        "seam" | "section" | "tangent" => matches!(l.role.as_str(), "crease" | "seam"),
        "boundary" | "occlusion" => l.role != "hole",
        _ => l.role == role,
    }
}
fn score((p, r): Segment, targets: &[Segment]) -> Option<Q> {
    let u = (r - p).normalize();
    targets
        .iter()
        .filter_map(|&(a, b)| {
            let v = (b - a).normalize();
            let dot = u.dot(v).abs();
            let (x, y) = ((p - a).dot(v), (r - a).dot(v));
            if dot < num(94) / num(100) || x.max(y) <= ZERO || x.min(y) >= a.distance(b) {
                return None;
            }
            let d = ((p + r) * MID - a).perp_dot(v).abs();
            (d <= num(16)).then_some(d + (ONE - dot) * num(16))
        })
        .min()
}
fn draw_segment(buf: &mut [u8], size: [usize; 2], (a, b): Segment, c: [u8; 4]) {
    redline::paint(buf, size, &[a, b], false, c)
}
fn diagnose(rev: &Revision, d: &Document, limit: Q) -> Result<Value> {
    let refs: Vec<_> = rev.view.lines.iter().filter(|(_, l)| l.locked).collect();
    let red: Vec<Vec<_>> = refs
        .iter()
        .map(|(_, r)| segments(&r.points_px, r.closed).collect())
        .collect();
    let mut matched: Vec<Vec<(Segment, Value)>> = vec![vec![]; refs.len()];
    let mut extras = vec![];
    let mut ambiguity = d
        .ambiguous
        .iter()
        .filter(|v| v.get("points_px").is_some())
        .cloned()
        .collect::<Vec<_>>();
    let mut candidates = vec![];
    for l in &d.lines {
        if l.role == "shading" {
            candidates.push(&l.id);
            continue;
        }
        for (j, s) in segments(&l.points_px, l.closed).enumerate() {
            let mut choices = vec![];
            for (i, (_, r)) in refs.iter().enumerate() {
                if r.part == l.part
                    && compatible(&r.role, l, r.closed)
                    && let Some(cost) = score(s, &red[i])
                {
                    choices.push((cost, i))
                }
            }
            choices.sort_unstable();
            let fragment = json!({"id":l.id,"part":l.part,"key":l.key,"segment":j,"points_px":s,"origin":l.visible_intervals.get(j)});
            if choices.len() > 1 && choices[1].0 - choices[0].0 <= num(1) / num(100) {
                ambiguity.push(fragment);
            } else if let Some(&(_, i)) = choices.first() {
                matched[i].push((s, fragment))
            } else {
                extras.push(fragment)
            }
        }
    }
    // Two overlapping, parallel model tracks cannot occupy the same
    // reference run. Keep the closest and expose ties for manual review.
    for (i, items) in matched.iter_mut().enumerate() {
        if refs[i].1.closed {
            continue;
        }
        let mut accepted: Vec<(Segment, Value)> = vec![];
        items.sort_by_key(|x| score(x.0, &red[i]));
        for (s, v) in items.drain(..) {
            let axis = (s.1 - s.0).normalize();
            if let Some((other, prior)) = accepted.iter().find(|((a, b), _)| {
                let x = (*a - s.0).dot(axis);
                let y = (*b - s.0).dot(axis);
                x.max(y).min(s.0.distance(s.1)) - x.min(y).max(ZERO) > ONE / num(100)
                    && axis.dot((*b - *a).normalize()).abs() > num(99) / num(100)
            }) {
                if score(*other, &red[i]) == score(s, &red[i]) {
                    ambiguity.push(json!({"alternatives":[prior,v]}));
                } else {
                    extras.push(v)
                }
            } else {
                accepted.push((s, v))
            }
        }
        *items = accepted;
    }
    let mut rows = vec![];
    let mut missing = vec![];
    let mut uncertain = !ambiguity.is_empty() || refs.is_empty() || d.lines.is_empty();
    let mut failed = false;
    let mut maximum = ZERO;
    let mut lower = ZERO;
    for (i, (id, r)) in refs.iter().enumerate() {
        let blue: Vec<_> = matched[i].iter().map(|e| e.0).collect();
        let mut target = vec![];
        let mut occluded = vec![];
        for &(a, b) in &red[i] {
            let mut spans = vec![];
            for h in &d.hidden {
                let key: Key = serde_json::from_value(h["key"].clone()).map_err(bad)?;
                if part(rev.src()?, key) != r.part || h["occluder"]["key"] == h["key"] {
                    continue;
                }
                let [p, q] = pair(h)?;
                let (u, v) = (nearest(p, a, b), nearest(q, a, b));
                if u.0.distance(p).max(v.0.distance(q)) <= ONE / num(1000) {
                    spans.push((u.1.min(v.1), u.1.max(v.1)));
                }
            }
            spans.sort_unstable();
            let mut at = ZERO;
            for (lo, hi) in spans {
                if lo > at {
                    target.push((a.lerp(b, at), a.lerp(b, lo)))
                }
                if hi > at {
                    occluded.push((a.lerp(b, lo.max(at)), a.lerp(b, hi)))
                }
                at = at.max(hi);
            }
            if at < ONE {
                target.push((a.lerp(b, at), b))
            }
        }
        let mut row = json!({"id":id,"part":r.part,"role":r.role,"closed":r.closed,"visible_red":target,"occluded":occluded,"fragments":matched[i].iter().map(|e|&e.1).collect::<Vec<_>>(),"discretization_px":r.approximation_px});
        if target.is_empty() {
            row["status"] = json!("occluded");
            uncertain = true
        } else if blue.is_empty() {
            let status = if ambiguity
                .iter()
                .any(|frag| frag["part"] == r.part || frag["alternatives"][0]["part"] == r.part)
            {
                "ambiguous"
            } else if d.clipped.iter().any(|v| v["part"] == r.part)
                && !d.lines.iter().any(|l| l.part == r.part)
            {
                "out_of_frame"
            } else {
                missing.push(*id);
                "missing"
            };
            row["status"] = json!(status);
            uncertain = true;
        } else {
            let (a, x, y) = metrics(&target, &blue, limit)?;
            let (b, u, v) = metrics(&blue, &target, limit)?;
            lower = lower.max(x.max(u));
            maximum = maximum.max(y.max(v));
            row["red_to_blue"] = a;
            row["blue_to_red"] = b;
            let status = if x.max(u) > limit + r.approximation_px + d.projection_px {
                failed = true;
                "fail"
            } else if y.max(v) + r.approximation_px + d.projection_px > limit {
                uncertain = true;
                "inconclusive"
            } else {
                "pass"
            };
            row["status"] = json!(status);
        }
        rows.push(row);
    }
    if !refs.is_empty()
        && d.lines.iter().any(|l| l.role != "shading")
        && (!extras.is_empty() || !missing.is_empty())
    {
        failed = true
    }
    let status = if failed {
        "fail"
    } else if uncertain {
        "inconclusive"
    } else {
        "pass"
    };
    let scale = d.parameters["supersample"]
        .as_u64()
        .ok_or_else(|| bad("missing supersampling factor"))?;
    if scale == 0 {
        return Err(bad("zero supersampling factor"));
    }
    Ok(
        json!({"status":status,"verified":false,"scope":"projected polylines only","model_to_image":"not_measured","units":"original px","limit_px":limit,"max_upper_px":maximum,"max_lower_px":lower,"sampling":"arc weighted segment midpoints at spacing <=1 px; coverage within limit; continuous bounds on segment sets","errors":{"vertex_projection_bound_px":d.projection_px,"projection_scope":"evaluated mesh vertices only","detection_estimate_px":if d.parameters["source"]=="clay"{Some(MID/num(scale))}else{None},"estimate_is_bound":false},"lines":rows,"missing":missing,"extra":extras,"occluded":d.hidden,"out_of_frame":d.clipped,"ambiguous":ambiguity,"candidates":candidates,"model":d.model,"camera":d.camera}),
    )
}
fn graphics(rev: &Revision, report: &Value, args: &Compare) -> Result<()> {
    let img = rev.view.reference()?;
    let mut overlay = img.rgba.as_ref().clone();
    let mut heat = vec![0; overlay.len()];
    for p in heat.as_chunks_mut::<4>().0 {
        p[3] = 255
    }
    for row in report["lines"].as_array().unwrap() {
        let red: Vec<Segment> = serde_json::from_value(row["visible_red"].clone()).map_err(bad)?;
        let blue: Vec<Segment> = row["fragments"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| pair(v).map(|[a, b]| (a, b)))
            .collect::<Result<_>>()?;
        for (lines, other, color) in [(&red, &blue, [255, 0, 0, 255]), (&blue, &red, BLUE)] {
            for &(a, b) in lines {
                if other.is_empty() {
                    draw_segment(&mut overlay, img.size, (a, b), [170, 0, 240, 255]);
                    draw_segment(&mut heat, img.size, (a, b), [255, 0, 255, 255]);
                    continue;
                }
                let n = a.distance(b).ceil().int().max(1) as usize;
                for i in 0..n {
                    let s = (a.lerp(b, num(i) / num(n)), a.lerp(b, num(i + 1) / num(n)));
                    let d = distance((s.0 + s.1) * MID, other);
                    let t = (d / args.limit_px).min(ONE);
                    draw_segment(
                        &mut overlay,
                        img.size,
                        s,
                        if d <= args.limit_px {
                            [0, 210, 65, 255]
                        } else {
                            color
                        },
                    );
                    draw_segment(
                        &mut heat,
                        img.size,
                        s,
                        [
                            (t * num(255)).int() as u8,
                            ((ONE - t) * num(255)).int() as u8,
                            0,
                            255,
                        ],
                    );
                }
            }
        }
    }
    for v in report["extra"].as_array().unwrap() {
        let [a, b] = pair(v)?;
        for buf in [&mut overlay, &mut heat] {
            draw_segment(buf, img.size, (a, b), [255, 135, 0, 255])
        }
    }
    if let Some(p) = &args.overlay {
        clay::png(p, img.size, &overlay)?
    }
    if let Some(p) = &args.heatmap {
        clay::png(p, img.size, &heat)?
    }
    Ok(())
}
pub(super) fn compare(session: &mut Session, args: Compare) -> Result<Value> {
    frame(&session.current, &args.reference)?;
    if args.limit_px <= ZERO || args.correction.is_some() != args.redrawn.is_some() {
        return Err(bad("positive limit_px, correction requires redrawn path"));
    }
    destinations(&[
        (args.overlay.as_deref(), "png"),
        (args.heatmap.as_deref(), "png"),
        (args.report.as_deref(), "json"),
        (args.redrawn.as_deref(), "json"),
    ])?;
    let doc = read(&session.current, &args.model_lines, args.pose.as_ref())?;
    let mut result = diagnose(&session.current, &doc, args.limit_px)?;
    if let (Some(command), Some(out)) = (&args.correction, &args.redrawn) {
        if !matches!(command["op"].as_str(), Some("move" | "align_step"))
            || !doc.history.is_empty()
            || doc.parameters["source"] == "manual"
        {
            return Err(bad(
                "correction needs automatic lines and move or align_step",
            ));
        }
        let preview = session.dispatch(&json!({"op":"preview","command":command}), false)?;
        let mut trial = session.clone();
        trial.dispatch(command, false)?;
        if let Some(c) = &session.current.view.frozen {
            c.protect(&trial.current)?;
            for s in &c.view.solids {
                s.check(&trial.current)?;
            }
        }
        let request=serde_json::from_value(json!({"reference":args.reference,"source":doc.parameters["source"],"path":out,"pose":args.pose,"crease_deg":doc.parameters["crease_deg"],"tile_px":doc.parameters["tile_px"],"supersample":doc.parameters["supersample"]})).map_err(bad)?;
        let (next, _) = extract(&trial.current, &request)?;
        let after = diagnose(&trial.current, &next, args.limit_px)?;
        let improve = after["status"] != "inconclusive"
            && ["extra", "missing", "ambiguous"].iter().all(|k| {
                after[*k].as_array().unwrap().len() <= result[*k].as_array().unwrap().len()
            })
            && after["max_upper_px"].fixed_value() < result["max_upper_px"].fixed_value();
        if improve {
            save(out, &next)?;
            *session = trial;
            result = after
        }
        result["correction"] = json!({"committed":improve,"preview":preview});
    }
    if args.overlay.is_some() || args.heatmap.is_some() {
        graphics(&session.current, &result, &args)?
    }
    if let Some(p) = &args.report {
        save(p, &result)?
    }
    Ok(result)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Project {
    reference: String,
    id: String,
    line: String,
    model_lines: Option<PathBuf>,
    confirmed: bool,
    key: Key,
    pose: Option<glb::Pose>,
    #[serde(default)]
    transfer_mm: Q,
}
pub(super) fn project(session: &mut Session, args: Project) -> Result<Value> {
    let rev = &session.current;
    frame(rev, &args.reference)?;
    if !args.confirmed {
        return Err(bad("confirm line before projection"));
    }
    let (points, closed) = if let Some(path) = args.model_lines {
        let d = read(rev, &path, args.pose.as_ref())?;
        let l = d
            .lines
            .into_iter()
            .find(|l| l.id == args.line)
            .ok_or_else(|| bad("unknown blue ID"))?;
        if l.key != args.key {
            return Err(bad("blue part differs from requested key"));
        }
        (l.points_px, l.closed)
    } else {
        let r = rev.view.line(&args.line)?;
        if !r.locked {
            return Err(bad("lock red line before projection"));
        }
        (r.points_px.clone(), r.closed)
    };
    let (runs, gaps) = silhouette::cast(rev, args.pose.as_ref(), args.key, &points, closed)?;
    let mut paths = vec![];
    for (i, sites) in runs.into_iter().enumerate() {
        let id = if i == 0 {
            args.id.clone()
        } else {
            format!("{}.{i}", args.id)
        };
        session.path_bind(id.clone(), sites, args.transfer_mm)?;
        paths.push(session.current.path_report(&id, args.pose.as_ref())?);
    }
    Ok(json!({"paths":paths,"gaps":gaps,"units":"mm","pose":args.pose}))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Material {
    id: String,
    radius_mm: Q,
    hardness: Q,
    path: PathBuf,
}
pub(super) fn material(rev: &Revision, args: Material) -> Result<Value> {
    destinations(&[(Some(&args.path), "json")])?;
    let sites = &rev
        .paths
        .get(&args.id)
        .ok_or_else(|| bad("missing surface path"))?
        .sites;
    let key = sites[0].key;
    let src = rev.src()?;
    let g = src.geometry(key, &rev.changes)?;
    if !g.removed.is_empty() {
        return Err(bad(
            "save and reload compacted mesh and paths before graph transfer",
        ));
    }
    let mut pieces = vec![];
    for pair in sites.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if a.key != key || b.key != key {
            return Err(bad("split cross-part paths first"));
        }
        let pos = |s: &surface_path::Station| {
            s.vertices
                .iter()
                .enumerate()
                .map(|(i, &k)| g.points[k] * s.weights[i])
                .sum::<V3>()
        };
        if pos(a).distance(pos(b)) < ONE / num(1000000) {
            continue;
        }
        if a.vertices != b.vertices {
            return Err(bad(
                "insert a station pair on each crossed face using path_project",
            ));
        }
        pieces.push(json!({"vertices":a.vertices,"barycentric":[a.weights,b.weights]}));
    }
    if pieces.is_empty() || args.radius_mm <= ZERO || !(ZERO..ONE).contains(&args.hardness) {
        return Err(bad(
            "need nonempty stroke, radius_mm > 0 and hardness in [0,1)",
        ));
    }
    let geometry = crate::graph::stroke_geometry(&g.points, &g.faces, src.world(key.node)?)?;
    let node = json!({"op":"surface_stroke","part":part(src,key),"geometry":geometry,"radius_mm":args.radius_mm,"hardness":args.hardness,"segments":pieces});
    save(&args.path, &node)?;
    Ok(
        json!({"node":node,"path":args.path,"native":rev.native.is_some(),"apply":"insert node into matching native part material graph, world millimetres; MGB has no native graph"}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextureReview {
    reference: String,
    adapter: Adapter,
    directory: PathBuf,
    #[serde(default)]
    truth: BTreeMap<String, PathBuf>,
    #[serde(default)]
    pattern_colors: BTreeMap<String, pattern::Colors>,
    maps_from: Option<PathBuf>,
    crop_px: Option<[usize; 4]>,
}
fn registered_camera(
    rev: &Revision,
    scene: &crate::scene::Scene,
    [w, h]: [usize; 2],
) -> Result<crate::camera::Camera> {
    let cam = rev.view.camera()?;
    let c = cam.projection()?;
    let target = cam.target_mm / num(1000);
    let mut eye = c.origin / num(1000);
    let mut lo = Q::MAX;
    let mut hi = -Q::MAX;
    for p in scene.parts.iter().flat_map(|p| p.positions()) {
        let z = c.back.dot(eye - p);
        lo = lo.min(z);
        hi = hi.max(z);
    }
    if !c.perspective {
        let offset = ONE + lo.abs();
        eye += c.back * offset;
        lo += offset;
        hi += offset;
    }
    if lo <= ZERO {
        return Err(bad("geometry crosses camera plane"));
    }
    let (near, far) = (lo * MID, hi + ONE);
    let z = (-c.back).extend(c.back.dot(eye));
    let one = V3::ZERO.extend(ONE);
    let depth = if c.perspective {
        (z - one * near) * (far / (far - near))
    } else {
        (z - one * near) / (far - near)
    };
    let divisor = if c.perspective { z } else { one };
    let f = if c.perspective {
        c.focal
    } else {
        c.focal * num(1000)
    };
    let row = |v: V3, n: usize, d: Q| v.extend(-v.dot(eye)) * (TWO * f / num(n)) + divisor * d;
    let matrix = crate::camera::Matrix4::from_rows(
        row(c.right, w, TWO * c.principal.x / num(w) - ONE),
        row(-c.down, h, ONE - TWO * c.principal.y / num(h)),
        depth,
        divisor,
    );
    Ok(crate::camera::Camera {
        name: "reference",
        tile: [0, 0, w as u32, h as u32],
        eye,
        target,
        up: -c.down,
        near,
        far,
        ortho_span: (!c.perspective).then_some(num(h) / f),
        fov_y_deg: None,
        lens_mm: c.perspective.then_some(f * num(36) / num(w)),
        view_projection: matrix,
        part_id: None,
        face: None,
        anchor: None,
    })
}
pub(super) fn texture_review(rev: &Revision, args: TextureReview) -> Result<Value> {
    use crate::cli::{Options, Pass, View};
    let size = frame(rev, &args.reference)?;
    let [w, h] = size;
    if args.adapter != Adapter::Hardware || w.max(h) > 4096 {
        return Err(bad(
            "texture_review requires hardware and <=4096 dimensions",
        ));
    }
    if let Some([x, y, a, b]) = args.crop_px
        && (a == 0 || b == 0 || a > w || b > h || x > w - a || y > h - b)
    {
        return Err(bad("crop outside reference"));
    }
    let p = rev.project()?;
    let disk = crate::script::read(&p.path)?;
    let bytes = if crate::storage::project_input(strict_json(&disk)?)? == p.doc {
        disk
    } else {
        p.bytes()?
    };
    let scene = crate::scene::Scene::incremental(crate::script::expand(&p.path, bytes)?, &p.path)?;
    pattern::validate(&args.pattern_colors)?;
    let maps = if let Some(file) = &args.maps_from {
        if scene.bake.as_ref().is_none_or(|b| b.precision.is_none()) {
            return Err(bad("maps_from needs a linear master contract"));
        }
        crate::maps::Maps::embedded(&scene, file)?
    } else {
        crate::maps::Maps::load(&scene, &scene.maps_path(&p.path))?
    };
    let camera = registered_camera(rev, &scene, size)?;
    let opts = Options {
        motion: None,
        clip: None,
        only: vec![],
        through_glass: false,
        adapter: args.adapter,
        pass: Pass::Shaded,
        view: View::Front,
        size: w as u32,
        focus: Default::default(),
    };
    let mut renderer = crate::render::Renderer::with_layout(
        &scene,
        &opts,
        Some(&maps),
        (w as u32, h as u32, vec![camera]),
    )?;
    let dir = args.directory;
    std::fs::create_dir(&dir).map_err(|e| Error::file(&dir, e))?;
    renderer.draw(Pass::PartId)?;
    let ids = renderer.readback()?;
    clay::png(&dir.join("part_id.png"), size, &ids)?;
    let mut result = json!({"camera":renderer.cameras,"adapter":renderer.gpu.info,"verified":false,"photo":"lighting and reflectance inseparable; no photo channel ground truth","maps_from":args.maps_from,"sampling":"RGB half contrast; component moments and visible edges; contiguous chords in original px; clockwise axes; consecutive or phase-consistent visible pairs","parts":{}});
    let mut truth = args.truth;
    let mut visible = vec![];
    for (i, p) in scene.parts.iter().enumerate() {
        let pixels: Vec<_> = ids
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter(|(_, v)| v[3] > 0 && v[..3] == renderer.colors[i])
            .map(|(k, _)| k)
            .collect();
        if !pixels.is_empty() {
            visible.push((&p.id, pixels))
        }
    }
    for pass in [
        Pass::BaseColor,
        Pass::Roughness,
        Pass::Metallic,
        Pass::TangentNormal,
        Pass::Ao,
        Pass::Shaded,
    ] {
        let name = json!(pass).as_str().unwrap().to_owned();
        renderer.draw(pass)?;
        let image = renderer.readback()?;
        clay::png(&dir.join(format!("{name}.png")), size, &image)?;
        let reference = truth
            .remove(&name)
            .map(|path| alignment::Reference::open(name.clone(), path))
            .transpose()?;
        if reference.as_ref().is_some_and(|r| r.size != size) {
            return Err(bad("truth must match original camera dimensions"));
        }
        for (part, pixels) in &visible {
            let colors = args.pattern_colors.get(&name);
            let srgb = pass == Pass::BaseColor;
            let mut row = json!({"samples":pixels.len(),"footprint":pattern::measure(&image,pixels,size,colors,srgb),"error":"unmeasured"});
            if let Some(r) = &reference {
                let valid: Vec<_> = pixels
                    .iter()
                    .copied()
                    .filter(|&k| r.rgba[k * 4 + 3] != 0)
                    .collect();
                if !valid.is_empty() {
                    let sum: usize = valid
                        .iter()
                        .map(|&k| {
                            (0..3)
                                .map(|c| image[4 * k + c].abs_diff(r.rgba[4 * k + c]) as usize)
                                .sum::<usize>()
                        })
                        .sum();
                    let a = if valid.len() == pixels.len() {
                        row["footprint"].clone()
                    } else {
                        pattern::measure(&image, &valid, size, colors, srgb)
                    };
                    let b = pattern::measure(&r.rgba, &valid, size, colors, srgb);
                    let shift = if a["centroid_px"].is_array() && b["centroid_px"].is_array() {
                        Some(
                            serde_json::from_value::<V2>(a["centroid_px"].clone()).map_err(bad)?
                                - serde_json::from_value::<V2>(b["centroid_px"].clone())
                                    .map_err(bad)?,
                        )
                    } else {
                        None
                    };
                    row["error"] = json!({"domain":"declared matching display AOV","samples":valid.len(),"mae_rgb8":num(sum)/num(3*valid.len()),"shift_px":shift,"pattern":pattern::compare(&a,&b),"truth":b,"observed":a});
                }
            }
            result["parts"][part.as_str()][&name] = row;
        }
        if let Some([x, y, a, b]) = args.crop_px {
            let other = reference.as_ref().unwrap_or(rev.view.reference()?);
            let mut pair = vec![];
            for j in y..y + b {
                let start = 4 * (j * w + x);
                pair.extend_from_slice(&other.rgba[start..start + 4 * a]);
                pair.extend_from_slice(&image[start..start + 4 * a]);
            }
            clay::png(&dir.join(format!("{name}-crop.png")), [2 * a, b], &pair)?;
        }
    }
    if !truth.is_empty() {
        return Err(bad("unknown truth pass"));
    }
    save(&dir.join("review.json"), &result)?;
    Ok(result)
}
