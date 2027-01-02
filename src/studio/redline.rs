use super::*;
use alignment::{Reference, View};
use subpixel::{nearest, segments};
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(deserialize = "P: Deserialize<'de>, N: Deserialize<'de>"))]
pub(super) struct Line<P = V2, N = Q> {
    pub curve: Option<Curve<P, N>>,
    pub part: String,
    pub role: String,
    pub closed: bool,
    pub required: bool,
    pub points_px: Vec<P>,
    pub layer: String,
    pub locked: bool,
    pub revision: u64,
    pub anchors: Vec<usize>,
    pub approximation_px: N,
    pub confidence: Vec<N>,
    #[serde(default)]
    pub review_samples: Vec<(usize, N)>,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Edit {
    Arc {
        segment: usize,
        sagitta_px: Q,
    },
    IntersectionSnap {
        index: usize,
        first: String,
        second: String,
    },
    EndpointSnap {
        index: usize,
        to: String,
        end: bool,
    },
    Tangent {
        previous: String,
    },
    CurvatureContinuity {
        previous: String,
    },
    Handle {
        index: usize,
        point: V2,
    },
    ConvertToPolyline,
    Insert {
        index: usize,
        point: V2,
    },
    Remove {
        index: usize,
    },
    Set {
        index: usize,
        point: V2,
    },
    Replace {
        start: usize,
        end: usize,
        points_px: Vec<V2>,
    },
    Reverse,
    Close {
        closed: bool,
    },
    Layer {
        name: String,
    },
    Translate {
        delta_px: V2,
    },
    Scale {
        center: V2,
        factor: V2,
    },
    Rotate {
        center: V2,
        degrees: Q,
    },
    Mirror {
        origin: V2,
        axis: V2,
    },
    Offset {
        distance_px: Q,
    },
    Snap {
        index: usize,
        to: String,
    },
    Split {
        index: usize,
        new_id: String,
    },
    Merge {
        other: String,
    },
}
pub(super) fn area(p: &[V2]) -> Q {
    segments(p, true).map(|(a, b)| a.perp_dot(b)).sum::<Q>() * MID
}
pub(super) fn inside(p: V2, ring: &[V2]) -> bool {
    segments(ring, true)
        .filter(|&(a, b)| {
            (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y)
        })
        .count()
        % 2
        == 1
}
pub(super) fn intersects(a: V2, b: V2, c: V2, d: V2) -> bool {
    if (a.min(b) - c.max(d)).max_element() > ZERO || (c.min(d) - a.max(b)).max_element() > ZERO {
        return false;
    }
    (b - a).perp_dot(c - a) * (b - a).perp_dot(d - a) <= ZERO
        && (d - c).perp_dot(a - c) * (d - c).perp_dot(b - c) <= ZERO
}
pub(super) fn simple(points: &[V2], closed: bool) -> Result<()> {
    let n = points.len();
    if !(if closed { 3 } else { 2 }..=8192).contains(&n)
        || points
            .iter()
            .any(|p| !p.is_finite() || p.abs().max_element() > num(1000000000))
        || closed && area(points).abs() < (num(1) / num(10000000000u128))
    {
        return Err(bad("invalid curve size or area"));
    }
    for (i, (a, b)) in segments(points, closed).enumerate() {
        if a.distance(b) < (num(1) / num(1000000000u128)) {
            return Err(bad(format!("zero segment {i}")));
        }
        if i > 0 || closed {
            let u = points[(i + n - 1) % n] - a;
            if u.perp_dot(b - a) == ZERO && u.dot(b - a) > ZERO {
                return Err(bad("curve doubles back"));
            }
        }
        for (j, (c, d)) in segments(points, closed).enumerate().skip(i + 2) {
            if !(closed && i == 0 && j == n - 1) && intersects(a, b, c, d) {
                return Err(bad(format!("crossing segments {i},{j}")));
            }
        }
    }
    Ok(())
}
pub(super) fn id(s: &str) -> Result<()> {
    if s.is_empty() || !s.chars().all(|c| c.is_alphanumeric() || "_.-".contains(c)) {
        return Err(bad("expected alphanumeric ID or _.-"));
    }
    Ok(())
}
impl Line {
    pub fn validate(&self, size: [usize; 2]) -> Result<()> {
        id(&self.part)?;
        if self.revision == u64::MAX
            || self.revision == 0
            || self.confidence.iter().any(|x| !(ZERO..=ONE).contains(x))
        {
            return Err(bad("invalid revision or confidence"));
        }
        if let Some(curve) = &self.curve
            && (self.approximation_px != (num(1) / num(100))
                || curve.clone().flatten(self.closed)? != self.points_px)
        {
            return Err(bad("inconsistent parametric annotation"));
        }
        if !matches!(
            self.role.as_str(),
            "outer"
                | "hole"
                | "seam"
                | "occlusion"
                | "center"
                | "section"
                | "tangent"
                | "dimension"
                | "hidden"
                | "boundary"
        ) {
            return Err(bad("unknown line role"));
        }
        if self
            .points_px
            .iter()
            .any(|p| p.min_element() < ZERO || p.x > num(size[0]) || p.y > num(size[1]))
            || self.anchors.iter().any(|&i| i >= self.points_px.len())
            || self.anchors.iter().collect::<BTreeSet<_>>().len() != self.anchors.len()
            || !(ZERO..=MID).contains(&self.approximation_px)
        {
            return Err(bad("out of bounds annotation or anchors"));
        }
        simple(&self.points_px, self.closed)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Curve<P = V2, N = Q> {
    Cubic {
        controls: [P; 4],
    },
    Ellipse {
        center: P,
        radii: P,
        start_deg: N,
        sweep_deg: N,
    },
    BSpline {
        controls: Vec<P>,
    },
}
impl Curve {
    // Linear interpolation remainder <= sup |f''| h² / 8 for either direction.
    pub fn flatten(self, closed: bool) -> Result<Vec<V2>> {
        let mut out = vec![];
        let mut span = |second: Q, f: &dyn Fn(Q) -> V2| -> Result<()> {
            let n = (second / (num(8) / num(100))).sqrt().ceil().max(ONE).int() as usize;
            if n > 8191 || out.len() + n > 8191 {
                return Err(bad("curve budget exhausted"));
            }
            if !out.is_empty() {
                out.pop();
            }
            for j in 0..=n {
                out.push(f(num(j) / num(n)))
            }
            Ok(())
        };
        match self {
            Self::Ellipse {
                center,
                radii,
                start_deg,
                sweep_deg,
            } => {
                if radii.min_element() <= ZERO
                    || sweep_deg.abs() > num(360)
                    || closed != (sweep_deg.abs() == num(360))
                {
                    return Err(bad("invalid ellipse sweep"));
                }
                let w = sweep_deg.to_radians();
                span(w * w * radii.max_element(), &|t| {
                    center + radii * V2::from_angle(start_deg.to_radians() + w * t)
                })?;
            }
            Self::Cubic {
                controls: [a, b, c, d],
            } => span(
                num(6) * (a - TWO * b + c).length().max((b - TWO * c + d).length()),
                &|t| {
                    let s = ONE - t;
                    a * s * s * s + num(3) * b * s * s * t + num(3) * c * s * t * t + d * t * t * t
                },
            )?,
            Self::BSpline { controls } => {
                if controls.len() < 4 {
                    return Err(bad("cubic uniform spline needs four controls"));
                }
                for w in controls.windows(4) {
                    let (a, b, c, d) = (w[0], w[1], w[2], w[3]);
                    span(
                        (a - TWO * b + c).length().max((b - TWO * c + d).length()),
                        &|t| {
                            (a * (ONE - t).powi(3)
                                + b * (num(4) - num(6) * t * t + num(3) * t.powi(3))
                                + c * (ONE + num(3) * t + num(3) * t * t - num(3) * t.powi(3))
                                + d * t.powi(3))
                                / num(6)
                        },
                    )?
                }
            }
        }
        if closed {
            if out[0].distance(*out.last().unwrap()) > (num(1) / num(100000000u128)) {
                return Err(bad("curve endpoints are not closed"));
            }
            out.pop();
        }
        Ok(out)
    }
}
pub(super) fn edit(view: &mut View, key: String, edit: Edit) -> Result<()> {
    let mut line = view.unlocked(&key)?;
    if line.curve.is_some()
        && !matches!(
            edit,
            Edit::Layer { .. }
                | Edit::Handle { .. }
                | Edit::ConvertToPolyline
                | Edit::Tangent { .. }
                | Edit::CurvatureContinuity { .. }
        )
    {
        return Err(bad("edit a handle or explicitly convert_to_polyline first"));
    }
    line.revision += 1;
    line.confidence.clear();
    line.review_samples.clear();
    let p = &mut line.points_px;
    let n = p.len();
    let check = |i| {
        if i < n {
            Ok(())
        } else {
            Err(bad("unknown control point"))
        }
    };
    let unit = |d: V2| d.try_normalize().ok_or_else(|| bad("zero direction"));
    match edit {
        Edit::Arc {
            segment,
            sagitta_px: s,
        } => {
            if segment >= n - usize::from(!line.closed) || s == ZERO {
                return Err(bad("arc needs an existing span and nonzero signed sagitta"));
            }
            let a = p[segment];
            let b = p[(segment + 1) % n];
            let half = a.distance(b) * MID;
            if s.abs() > half {
                return Err(bad("arc exceeds a semicircle"));
            }
            let radius = (half * half + s * s) / (TWO * s.abs());
            let angle = num(4) * s.abs().atan2(half);
            let steps = ((angle * (radius / (num(8) * (num(9) / num(1000)))).sqrt())
                .ceil()
                .int() as usize)
                .max(2)
                .next_multiple_of(2);
            if !radius.is_finite() || steps + n > 8192 {
                return Err(bad("invalid arc or too many stations"));
            }
            let x = (b - a).normalize();
            let y = x.perp() * s.signum();
            let mid = (a + b) * MID + y * s.abs();
            let interior = (1..steps).map(|i| {
                let t = angle * (num(i) / num(steps) - MID);
                mid + radius * x * t.sin() - TWO * radius * y * (t * MID).sin().powi(2)
            });
            p.splice(segment + 1..segment + 1, interior);
            for j in &mut line.anchors {
                if *j > segment {
                    *j += steps - 1
                }
            }
            line.approximation_px = line.approximation_px.max(num(1) / num(100));
        }
        Edit::IntersectionSnap {
            index,
            first,
            second,
        } => {
            check(index)?;
            let l = view.line(&first)?;
            let r = view.line(&second)?;
            let mut hit = None;
            for (a, b) in segments(&l.points_px, l.closed) {
                for (c, d) in segments(&r.points_px, r.closed) {
                    if intersects(a, b, c, d) {
                        let det = (b - a).perp_dot(d - c);
                        if det == ZERO {
                            return Err(bad("ambiguous coincident lines"));
                        }
                        let q = a + (b - a) * ((c - a).perp_dot(d - c) / det);
                        if hit.is_none_or(|v: V2| {
                            v.distance_squared(p[index]) > q.distance_squared(p[index])
                        }) {
                            hit = Some(q)
                        }
                    }
                }
            }
            p[index] = hit.ok_or_else(|| bad("lines do not intersect"))?;
        }
        Edit::EndpointSnap { index, to, end } => {
            check(index)?;
            let l = view.line(&to)?;
            if l.closed {
                return Err(bad("closed line has no endpoints"));
            }
            p[index] = l.points_px[if end { l.points_px.len() - 1 } else { 0 }];
        }
        Edit::Tangent { ref previous } | Edit::CurvatureContinuity { ref previous } => {
            let prev = view.line(previous)?;
            let (Some(Curve::Cubic { controls: a }), Some(Curve::Cubic { controls: b })) =
                (&prev.curve, &mut line.curve)
            else {
                return Err(bad("continuity requires two cubic spans"));
            };
            if prev.closed || line.closed || a[3] != b[0] || a[3] == a[2] || previous == &key {
                return Err(bad("expected distinct joined regular cubic spans"));
            }
            b[1] = b[0] + (a[3] - a[2]);
            if matches!(edit, Edit::CurvatureContinuity { .. }) {
                // Match both parametric derivatives at the shared endpoint.
                b[2] = a[3] - TWO * a[2] + a[1] + TWO * b[1] - b[0];
            }
            let next = line.curve.clone().unwrap().flatten(false)?;
            if !line.anchors.is_empty() && next.len() != n {
                return Err(bad("changed tessellation needs new anchors"));
            }
            *p = next;
        }
        Edit::ConvertToPolyline => {
            if line.curve.take().is_none() {
                return Err(bad("expected parametric curve"));
            }
            line.approximation_px = ZERO;
        }
        Edit::Handle { index, point } => {
            let curve = line
                .curve
                .as_mut()
                .ok_or_else(|| bad("no editable curve handles"))?;
            match curve {
                Curve::Cubic { controls } => {
                    *controls
                        .get_mut(index)
                        .ok_or_else(|| bad("invalid cubic handle"))? = point
                }
                Curve::BSpline { controls } => {
                    *controls
                        .get_mut(index)
                        .ok_or_else(|| bad("invalid spline handle"))? = point
                }
                Curve::Ellipse { center, radii, .. } => match index {
                    0 => *center = point,
                    1 => *radii = point,
                    _ => return Err(bad("ellipse handles: center, radii")),
                },
            }
            let next = curve.clone().flatten(line.closed)?;
            if !line.anchors.is_empty() && next.len() != n {
                return Err(bad("changed tessellation needs new anchors"));
            }
            *p = next
        }
        Edit::Set { index, point } => {
            check(index)?;
            p[index] = point
        }
        Edit::Insert { index, point } => {
            if index > n {
                return Err(bad("insert index"));
            }
            p.insert(index, point);
            for i in &mut line.anchors {
                if *i >= index {
                    *i += 1
                }
            }
        }
        Edit::Remove { index } => {
            check(index)?;
            if line.anchors.contains(&index) {
                return Err(bad("cannot delete anchor"));
            }
            p.remove(index);
            for i in &mut line.anchors {
                if *i > index {
                    *i -= 1
                }
            }
        }
        Edit::Replace {
            start,
            end,
            points_px,
        } => {
            if end > n || start >= end || line.anchors.iter().any(|i| (start..end).contains(i)) {
                return Err(bad("cannot replace range or anchor"));
            }
            for i in &mut line.anchors {
                if *i >= end {
                    *i = *i - (end - start) + points_px.len()
                }
            }
            p.splice(start..end, points_px);
        }
        Edit::Close { closed } => line.closed = closed,
        Edit::Reverse => {
            p.reverse();
            for i in &mut line.anchors {
                *i = n - 1 - *i
            }
            line.anchors.reverse()
        }
        Edit::Layer { name } => line.layer = name,
        Edit::Translate { delta_px } => {
            for v in p {
                *v += delta_px
            }
        }
        Edit::Scale { center, factor } => {
            if factor.abs().min_element() == ZERO {
                return Err(bad("singular scale"));
            }
            for v in p {
                *v = center + (*v - center) * factor
            }
            line.approximation_px *= factor.abs().max_element()
        }
        Edit::Rotate { center, degrees } => {
            for v in p {
                *v = center + V2::from_angle(degrees.to_radians()).rotate(*v - center)
            }
        }
        Edit::Mirror { origin, axis } => {
            let u = unit(axis)?;
            for v in p {
                let q = *v - origin;
                *v = origin + TWO * u * q.dot(u) - q
            }
        }
        Edit::Snap { index, to } => {
            check(index)?;
            let l = view.line(&to)?;
            p[index] = segments(&l.points_px, l.closed)
                .map(|(a, b)| nearest(p[index], a, b).0)
                .min_by_key(|a| a.distance_squared(p[index]))
                .unwrap()
        }
        Edit::Offset { distance_px } => {
            let prev = p.clone();
            for (i, v) in p.iter_mut().enumerate() {
                let mut u = prev[i] - prev[(i + n - 1) % n];
                let mut w = prev[(i + 1) % n] - prev[i];
                if !line.closed && i == 0 {
                    u = w
                }
                if !line.closed && i == n - 1 {
                    w = u
                }
                let bis = unit((unit(u)? + unit(w)?).perp())?;
                *v += bis * distance_px / bis.dot(unit(u)?.perp());
            }
        }
        Edit::Split { index, new_id } => {
            id(&new_id)?;
            if line.closed || index == 0 || index >= n - 1 || view.lines.contains_key(&new_id) {
                return Err(bad("expected unique ID and open interior split"));
            }
            let mut other = line.clone();
            other.points_px.drain(..index);
            other.anchors = other
                .anchors
                .iter()
                .filter(|&&i| i >= index)
                .map(|i| i - index)
                .collect();
            line.points_px.truncate(index + 1);
            line.anchors.retain(|&i| i <= index);
            view.lines.insert(new_id, other);
        }
        Edit::Merge { other } => {
            let b = view.unlocked(&other)?;
            if b.curve.is_some()
                || other == key
                || line.closed
                || b.closed
                || line.part != b.part
                || line.role != b.role
                || line.required != b.required
                || p.last() != b.points_px.first()
            {
                return Err(bad("merge needs joined open lines with same semantics"));
            }
            p.extend_from_slice(&b.points_px[1..]);
            line.anchors.extend(b.anchors.iter().map(|i| i + n - 1));
            line.anchors.sort();
            line.anchors.dedup();
            line.approximation_px = line.approximation_px.max(b.approximation_px);
            view.lines.remove(&other);
        }
    }
    line.validate(view.reference()?.size)?;
    view.lines.insert(key, line);
    Ok(())
}
pub(super) struct Trace {
    pub result: Vec<V2>,
    pub confidence: Vec<Q>,
    pub review_samples: Vec<(usize, Q)>,
}
pub(super) fn trace(image: &Reference, p: &[V2], closed: bool, radius: usize) -> Result<Trace> {
    if !(1..=128).contains(&radius) {
        return Err(bad("search_px outside 1..128"));
    }
    simple(p, closed)?;
    let [w, h] = image.size;
    let sample = |v: V2| -> Option<V4> {
        let q = v - V2::splat(MID);
        if q.min_element() < ZERO || q.x >= num(w - 1) || q.y >= num(h - 1) {
            return None;
        }
        let k = q.x.int() as usize + q.y.int() as usize * w;
        let f = V2::new(q.x.fract(), q.y.fract());
        let premul = |i: usize| {
            let v = V4::from_array(image.pixels[i].map(crate::sample::unit));
            (v.truncate() * v.w).extend(v.w)
        };
        let row = |i: usize| premul(i).lerp(premul(i + 1), f.x);
        let v = row(k).lerp(row(k + w), f.y);
        Some(if v.w > ZERO {
            (v.truncate() / v.w).extend(v.w)
        } else {
            v
        })
    };
    let mut lines = vec![];
    let mut review_samples = vec![];
    let mut confidence = vec![];
    for (a, b) in segments(p, closed) {
        let normal = (b - a).normalize().perp();
        let mut offsets = vec![];
        let mut score = ZERO;
        let samples = ((a.distance(b) / num(12)).ceil().int() as usize).clamp(11, 256);
        for k in 1..=samples {
            let t = num(k) / num(samples + 1);
            let origin = a.lerp(b, t);
            let mut peaks = vec![];
            for i in -(radius as i32)..radius as i32 {
                let q = origin + normal * num(i);
                if let (Some(x), Some(y)) = (sample(q), sample(q + normal)) {
                    let d = (y.truncate() - x.truncate()) * x.w.min(y.w);
                    let luma = d.dot(V3::new(
                        num(2126) / num(10000),
                        num(7152) / num(10000),
                        num(722) / num(10000),
                    ));
                    let delta = [luma, d.x, d.y, d.z, y.w - x.w]
                        .into_iter()
                        .max_by(|a, b| a.abs().cmp(&b.abs()))
                        .unwrap();
                    let s = delta.abs();
                    if s > (num(2) / num(100)) {
                        peaks.push((s, num(i) + MID, delta))
                    }
                }
            }
            let mut certainty = ZERO;
            if let Some(&(best, at, _)) = peaks.iter().max_by(|a, b| a.0.cmp(&b.0)) {
                let mut sum = ZERO;
                let mut moment = ZERO;
                let mut other = num(0);
                let mut contrast = num(0);
                for (v, t, delta) in peaks {
                    if (t - at).abs() <= TWO {
                        contrast += delta;
                        sum += v;
                        moment += v * t
                    } else {
                        other = other.max(v)
                    }
                }
                offsets.push(moment / sum);
                // A fractional step splits its contrast between neighbouring
                // pixels. Use net contrast as well as local sharpness.
                certainty = ((best - other).max(ZERO) * contrast.abs().min(ONE)).sqrt();
                score += certainty;
            }
            if certainty < (num(2) / num(10)) {
                review_samples.push((lines.len(), t));
            }
        }
        if offsets.is_empty() {
            return Err(
                Error::new("invalid_reference", format!("no edge near {a:?}"))
                    .details(json!({"unresolved_segment":[a,b],"confidence":ZERO})),
            );
        }
        offsets.sort_by(Q::cmp);
        lines.push((normal, offsets[offsets.len() / 2]));
        confidence.push(score / num(samples));
    }
    let mut result = vec![];
    for (i, &v) in p.iter().enumerate() {
        let (u, x) = lines[(i + lines.len() - 1) % lines.len()];
        let (w, y) = lines[i % lines.len()];
        let delta = if !closed && i == 0 {
            w * y
        } else if !closed && i == p.len() - 1 {
            u * x
        } else if u.perp_dot(w).abs() < (num(1) / num(1000000u128)) {
            (u * x + w * y) * MID
        } else {
            (u.perp() * y - w.perp() * x) / u.perp_dot(w)
        };
        result.push(v + delta)
    }
    Ok(Trace {
        result,
        confidence,
        review_samples,
    })
}
pub(super) fn paint(buf: &mut [u8], size: [usize; 2], points: &[V2], closed: bool, color: [u8; 4]) {
    for (a, b) in segments(points, closed) {
        let n = (a.distance(b) * TWO).ceil().int() as usize;
        for k in 0..n {
            contour::mark(buf, size, a.lerp(b, num(k) / num(n)), color)
        }
    }
}

// Only the linear SVG subset has zero additional tessellation error. Import
// the exact path exported by redline_query without executing any markup.
pub(super) fn svg(text: &str, key: &str, closed: bool) -> Result<Vec<V2>> {
    let doc = roxmltree::Document::parse(text).map_err(bad)?;
    if !doc.root_element().has_tag_name("svg") {
        return Err(bad("expected svg"));
    }
    for node in doc.descendants().filter(|n| n.is_element()) {
        if !matches!(node.tag_name().name(), "svg" | "path" | "g")
            || node.attributes().any(|a| {
                !matches!(a.name(), "id" | "d" | "fill" | "stroke" | "stroke-width")
                    || a.value().contains("url(")
            })
        {
            return Err(bad("only local linear svg/g/path in original pixels"));
        }
        if node.has_tag_name("path")
            && node.attribute("d").is_none_or(|d| {
                d.chars()
                    .any(|c| c.is_alphabetic() && !"MmLlHhVvZzEe".contains(c))
            })
        {
            return Err(bad("expected linear SVG path"));
        }
    }
    let (mut p, _) = contour::svg_path(&doc, key)?;
    if closed != (p.len() > 2 && p.first() == p.last()) {
        return Err(bad("SVG closure differs from line declaration"));
    }
    if closed {
        p.pop();
    }
    Ok(p)
}

impl<P, N> Line<P, N> {
    fn convert<T, U>(self, point: impl Fn(P) -> T, number: impl Fn(N) -> U) -> Line<T, U> {
        let curve = self.curve.map(|curve| match curve {
            Curve::Cubic { controls } => Curve::Cubic {
                controls: controls.map(&point),
            },
            Curve::BSpline { controls } => Curve::BSpline {
                controls: controls.into_iter().map(&point).collect(),
            },
            Curve::Ellipse {
                center,
                radii,
                start_deg,
                sweep_deg,
            } => Curve::Ellipse {
                center: point(center),
                radii: point(radii),
                start_deg: number(start_deg),
                sweep_deg: number(sweep_deg),
            },
        });
        Line {
            curve,
            part: self.part,
            role: self.role,
            closed: self.closed,
            required: self.required,
            points_px: self.points_px.into_iter().map(point).collect(),
            layer: self.layer,
            locked: self.locked,
            revision: self.revision,
            anchors: self.anchors,
            approximation_px: number(self.approximation_px),
            confidence: self.confidence.into_iter().map(&number).collect(),
            review_samples: self
                .review_samples
                .into_iter()
                .map(|(i, n)| (i, number(n)))
                .collect(),
        }
    }
}
// Files retain every point and curve parameter. The interactive query
// still reports pixels in the protocol's display units.
pub(super) mod stored {
    use super::super::numeric::Numerator;
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        lines: &BTreeMap<String, Line>,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_map(lines.iter().map(|(id, l)| {
            (
                id,
                l.clone()
                    .convert(|v| v.to_array().map(Numerator), Numerator),
            )
        }))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<BTreeMap<String, Line>, D::Error> {
        let data = BTreeMap::<String, Line<[Numerator; 2], Numerator>>::deserialize(d)?;
        Ok(data
            .into_iter()
            .map(|(id, l)| (id, l.convert(|v| V2::from_array(v.map(|x| x.0)), |x| x.0)))
            .collect())
    }
}
