//! Registration of ordered source edge chains to independently labelled curves.
use super::*;
use crate::fit::Projection;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Fit {
    views: Vec<View>,
    iterations: usize,
    tolerance_px: Q,
    require_rms_px: Option<Q>,
    #[serde(default)]
    rigid: Vec<Vec<usize>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct View {
    name: String,
    camera: Camera,
    size: [usize; 2],
    svg: Option<PathBuf>,
    image: Option<PathBuf>,
    #[serde(default)]
    holdout: bool,
    #[serde(default)]
    calibrate: Vec<(V3, V2)>,
    curves: Vec<Chain>,
    baseline: Option<PathBuf>,
    overlay: Option<PathBuf>,
    heatmap: Option<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chain {
    id: String,
    vertices: Vec<usize>,
    threshold: Option<Q>,
    #[serde(default)]
    bottom: bool,
}
struct Curve {
    chain: Chain,
    path: Vec<V2>,
    weight: Q,
}
struct Frame {
    name: String,
    cam: Projection,
    holdout: bool,
    curves: Vec<Curve>,
    size: [usize; 2],
    bg: Vec<u8>,
    baseline: Option<PathBuf>,
    overlay: Option<PathBuf>,
    heatmap: Option<PathBuf>,
    calibration: Value,
}
pub(super) fn svg_path(doc: &roxmltree::Document, id: &str) -> Result<(Vec<V2>, Q)> {
    let mut matches = doc.descendants().filter(|n| n.attribute("id") == Some(id));
    let node = matches
        .next()
        .ok_or_else(|| bad(format!("missing SVG path/group {id}")))?;
    if matches.next().is_some() {
        return Err(bad(format!("duplicate SVG id {id}")));
    }
    let mut paths = node.descendants().filter(|n| n.has_tag_name("path"));
    let path = paths
        .next()
        .ok_or_else(|| bad("expected path or group containing one path"))?;
    if paths.next().is_some() {
        return Err(bad("ambiguous SVG group; address individual path IDs"));
    }
    let mut transform = svg::Map::IDENTITY;
    let mut dashed = false;
    for n in path
        .ancestors()
        .filter(|n| n.is_element())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        if let Some(t) = n.attribute("transform") {
            transform.transform(t)?;
        }
        if let Some(d) = n.attribute("stroke-dasharray") {
            dashed = d.trim() != "none"
        }
    }
    let out = svg::path(
        path.attribute("d").ok_or_else(|| bad("missing path d"))?,
        transform,
    )?;
    Ok((out, if dashed { num(15) / num(100) } else { ONE }))
}
pub(super) fn calibrate(cam: &mut Projection, marks: &[(V3, V2)]) -> Result<Value> {
    if marks.len() < 3 {
        return Err(bad(
            "need at least three known world-to-pixel pairs for scale and principal point",
        ));
    }
    use crate::fixed::*;
    cam.focal = ONE;
    cam.principal = V2::ZERO;
    let pairs = marks
        .iter()
        .map(|&(p, q)| Ok((cam.project(p)?.0, q)))
        .collect::<Result<Vec<_>>>()?;
    let n = num(pairs.len());
    let a = pairs.iter().map(|x| x.0).sum::<V2>() / n;
    let b = pairs.iter().map(|x| x.1).sum::<V2>() / n;
    let var = pairs.iter().map(|x| x.0.distance_squared(a)).sum::<Q>();
    if var <= (num(1) / num(1000000000000u128)) {
        return Err(bad("underdetermined calibration: coincident projections"));
    }
    cam.focal = pairs.iter().map(|x| (x.0 - a).dot(x.1 - b)).sum::<Q>() / var;
    cam.principal = b - a * cam.focal;
    if !cam.focal.is_finite() || cam.focal <= ZERO {
        return Err(bad("calibration incompatible with orientation"));
    }
    let rms = (pairs
        .iter()
        .map(|x| (x.0 * cam.focal + cam.principal).distance_squared(x.1))
        .sum::<Q>()
        / n)
        .sqrt();
    Ok(json!({"principal_px":cam.principal,"scale_or_focal":cam.focal,"rms_px":rms}))
}

impl View {
    fn prepare(self, count: usize) -> Result<Frame> {
        let [w, h] = self.size;
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || self.curves.is_empty() {
            return Err(bad("expected 1..4096 dimensions and curves"));
        }
        let mut cam = self.camera.projection()?;
        let calibration = if self.calibrate.is_empty() {
            if !self.camera.calibrated {
                return Err(bad("provide calibrated camera or calibration marks"));
            }
            Value::Null
        } else {
            calibrate(&mut cam, &self.calibrate)?
        };
        let image = if let Some(path) = self.image {
            let (x, y, data, _) = crate::sample::read(&path, false, None)?;
            if (w, h) != (x, y) {
                return Err(bad("reference dimensions differ from view"));
            }
            Some(data)
        } else {
            None
        };
        let bg = image.as_ref().map_or_else(
            || vec![245; w * h * 4],
            |data| {
                data.iter()
                    .flat_map(|p| {
                        [0, 1, 2, 3].map(|k| {
                            if k == 3 {
                                (p[3] * crate::fixed::q(255)).round().int() as u8
                            } else {
                                (p[k].pow_ratio(5, 11) * crate::fixed::q(255)).int() as u8
                            }
                        })
                    })
                    .collect()
            },
        );
        let text = self
            .svg
            .map(|path| std::fs::read_to_string(&path).map_err(|e| Error::file(&path, e)))
            .transpose()?;
        let doc = text
            .as_deref()
            .map(roxmltree::Document::parse)
            .transpose()
            .map_err(bad)?;
        if let Some(doc) = &doc {
            if !doc.root_element().has_tag_name("svg") {
                return Err(bad("expected SVG"));
            }
            for n in doc.descendants().filter(|n| n.is_element()) {
                if !matches!(n.tag_name().name(), "svg" | "g" | "path")
                    || n.attributes().any(|a| {
                        matches!(a.name(), "style" | "class" | "href" | "viewBox")
                            || a.name().starts_with("on")
                            || a.value().contains("url(")
                    })
                {
                    return Err(bad(
                        "only local svg/g/path in pixel coordinates; no viewBox, CSS, scripts or references",
                    ));
                }
            }
        }
        let mut curves = vec![];
        for chain in self.curves {
            if chain.vertices.len() < 2 || chain.vertices.iter().any(|&i| i >= count) {
                return Err(bad(format!("invalid chain {}", chain.id)));
            }
            let (mut path, weight) = if let Some(t) = chain.threshold {
                if !(ZERO..=ONE).contains(&t) {
                    return Err(bad("threshold must be linear luminance 0..1"));
                }
                let data = image
                    .as_ref()
                    .ok_or_else(|| bad("threshold requires image"))?;
                let mut pts = vec![];
                for x in 0..w {
                    if let Some(y) = (0..h)
                        .map(|y| if chain.bottom { h - 1 - y } else { y })
                        .find(|&y| {
                            let p = data[y * w + x];
                            p[3] > crate::fixed::ZERO && crate::sample::luminance(&p) >= t
                        })
                    {
                        pts.push(V2::new(num(x) + MID, num(y) + MID))
                    }
                }
                (pts, ONE)
            } else {
                svg_path(
                    doc.as_ref()
                        .ok_or_else(|| bad("expected svg or threshold"))?,
                    &chain.id,
                )?
            };
            path.dedup();
            if path.len() < 2
                || path
                    .iter()
                    .any(|p| !p.is_finite() || p.abs().max_element() > num(65536))
            {
                return Err(bad("invalid or empty traced path"));
            }
            curves.push(Curve {
                chain,
                path,
                weight,
            });
        }
        Ok(Frame {
            name: self.name,
            cam,
            holdout: self.holdout,
            curves,
            size: self.size,
            bg,
            baseline: self.baseline,
            overlay: self.overlay,
            heatmap: self.heatmap,
            calibration,
        })
    }
}
fn nearest(p: V2, line: &[V2]) -> V2 {
    line.windows(2)
        .map(|s| {
            let d = s[1] - s[0];
            if d == V2::ZERO {
                s[0]
            } else {
                s[0] + d * ((p - s[0]).dot(d) / d.length_squared()).clamp(ZERO, ONE)
            }
        })
        .min_by(|a, b| p.distance_squared(*a).cmp(&p.distance_squared(*b)))
        .unwrap()
}
fn samples(line: &[V2]) -> Result<Vec<V2>> {
    let mut out = vec![line[0]];
    for s in line.windows(2) {
        let n = s[0].distance(s[1]).ceil().int() as usize;
        if n > 65536 - out.len() {
            return Err(bad("chain length exceeds 65536 pixels"));
        }
        for i in 1..=n {
            out.push(s[0].lerp(s[1], num(i) / num(n)))
        }
    }
    Ok(out)
}
pub(super) fn mark(buf: &mut [u8], [w, h]: [usize; 2], p: V2, c: [u8; 4]) {
    for y in -1..=1 {
        for x in -1..=1 {
            let (x, y) = (
                p.x.floor().int() as isize + x,
                p.y.floor().int() as isize + y,
            );
            if (0..w as isize).contains(&x) && (0..h as isize).contains(&y) {
                let i = 4 * (y as usize * w + x as usize);
                buf[i..i + 4].copy_from_slice(&c)
            }
        }
    }
}
impl Frame {
    fn report(&self, points: &[V3], tol: Q, baseline: bool) -> Result<Value> {
        let path = if baseline {
            &self.baseline
        } else {
            &self.overlay
        };
        let draw = path.is_some() || (!baseline && self.heatmap.is_some());
        let mut overlay = if draw { self.bg.clone() } else { Vec::new() };
        let mut heat = vec![0; overlay.len()];
        let mut regions = vec![];
        let mut sum = ZERO;
        let mut n = 0;
        for c in &self.curves {
            let projected = c
                .chain
                .vertices
                .iter()
                .map(|&i| Ok(self.cam.project(points[i])?.0))
                .collect::<Result<Vec<_>>>()?;
            let mut errors = vec![];
            let mut worst = (ZERO, V2::ZERO, V2::ZERO);
            let mut directional = vec![];
            for (a, b, reverse) in [(&projected, &c.path, false), (&c.path, &projected, true)] {
                let mut sq = ZERO;
                let pts = samples(a)?;
                for (index, &p) in pts.iter().enumerate() {
                    let q = nearest(p, b);
                    let d = p.distance(q);
                    sq += d * d;
                    errors.push(d);
                    if d > worst.0 {
                        worst = if reverse {
                            (d, q, p - q)
                        } else {
                            (d, p, q - p)
                        }
                    }
                    if draw && (!reverse || c.weight == ONE || index % 10 < 6) {
                        mark(
                            &mut overlay,
                            self.size,
                            p,
                            if reverse {
                                [240, 44, 47, 255]
                            } else {
                                [24, 110, 255, 255]
                            },
                        );
                        let k = (num(255) * d / tol).int() as u8;
                        mark(&mut heat, self.size, p, [k, 255 - k, 30, 255])
                    }
                }
                directional.push((sq / num(pts.len())).sqrt());
                sum += sq;
                n += pts.len();
            }
            errors.sort_by(Q::cmp);
            let count = errors.len();
            regions.push(json!({"id":c.chain.id,"weight":c.weight,"median_px":(errors[(count-1)/2]+errors[count/2])*MID,"max_px":worst.0,"worst_px":worst.1,"correction_px":worst.2,
            "rms_px":(errors.iter().map(|&d|d*d).sum::<Q>()/num(count)).sqrt(),"forward_reverse_rms_px":directional,"coverage":num(errors.partition_point(|d|*d<=tol))/num(count)}))
        }
        if let Some(path) = path {
            clay::png(path, self.size, &overlay)?
        }
        if !baseline && let Some(path) = &self.heatmap {
            clay::png(path, self.size, &heat)?
        }
        Ok(
            json!({"view":self.name,"holdout":self.holdout,"calibration":self.calibration,"regions":regions,"rms_px":(sum/num(n)).sqrt()}),
        )
    }
}
impl Fit {
    pub fn solve(
        self,
        points: &mut [V3],
        free: &BTreeSet<usize>,
        removed: &BTreeSet<usize>,
    ) -> Result<Value> {
        if self.views.is_empty()
            || self.iterations > 100
            || self.tolerance_px <= ZERO
            || self.require_rms_px.is_some_and(|v| v < ZERO)
        {
            return Err(bad(
                "expected views, 0..100 iterations and positive tolerance_px",
            ));
        }
        if self
            .views
            .iter()
            .flat_map(|v| &v.curves)
            .flat_map(|c| &c.vertices)
            .any(|i| removed.contains(i))
        {
            return Err(bad("curve includes deleted vertex"));
        }
        let frames = self
            .views
            .into_iter()
            .map(|v| v.prepare(points.len()))
            .collect::<Result<Vec<_>>>()?;
        let mut groups = BTreeMap::new();
        for ids in self.rigid {
            if ids.len() < 2 {
                return Err(bad("rigid translation group needs two or more vertices"));
            }
            for &i in &ids {
                if !free.contains(&i) || groups.insert(i, ids[0]).is_some() {
                    return Err(bad(format!(
                        "rigid group conflicts with lock or group at vertex {i}"
                    )));
                }
            }
        }
        let group = |i| groups.get(&i).copied().unwrap_or(i);
        let reports = |pts: &[V3], baseline| {
            frames
                .iter()
                .map(|v| v.report(pts, self.tolerance_px, baseline))
                .collect::<Result<Vec<_>>>()
        };
        let before = reports(points, true)?;
        for _ in 0..self.iterations {
            let mut systems = BTreeMap::new();
            for v in frames.iter().filter(|v| !v.holdout) {
                for c in &v.curves {
                    for &i in c.chain.vertices.iter().filter(|i| free.contains(i)) {
                        let (p, j) = v.cam.project(points[i])?;

                        let r = nearest(p, &c.path) - p;
                        let (h, b) = systems.entry(group(i)).or_insert((Matrix3::ZERO, V3::ZERO));
                        for (g, e) in j.into_iter().zip(r.to_array()) {
                            *h += Matrix3::from_cols(g * g.x, g * g.y, g * g.z) * c.weight;
                            *b += g * (e * c.weight);
                        }
                    }
                }
            }
            if systems.is_empty() {
                return Err(bad("no editable training vertices"));
            }
            let mut steps = BTreeMap::new();
            for (id, (h, b)) in systems {
                if h.determinant()
                    <= (num(1) / num(1000000000u128)) * (h.0[0].x + h.0[1].y + h.0[2].z).powi(3)
                {
                    return Err(bad(format!(
                        "underdetermined projection for {id}: add a second independent training angle"
                    )));
                }
                steps.insert(id, h.inverse() * b);
            }
            for &i in free {
                if let Some(step) = steps.get(&group(i)) {
                    points[i] += *step;
                }
            }
        }
        let after = reports(points, false)?;
        if let Some(limit) = self.require_rms_px {
            for v in &after {
                if v["holdout"] == false && v["rms_px"].fixed_value().unwrap() > limit {
                    return Err(
                        bad("fit exceeds require_rms_px; revision rolled back").details(v.clone())
                    );
                }
            }
        }
        Ok(json!({"before":before,"after":after}))
    }
}
