//! Original-pixel structural line detection and axis hypotheses.
//! An intersection of lines is not by itself a metric calibration.
use super::*;
use crate::fixed::*;
type Segment = [V2; 2];

#[derive(Default)]
struct Track {
    samples: Vec<V2>,
    contrast: Q,
}
impl Track {
    fn finish(self, segments: &mut Vec<(Q, Segment, Q)>, minimum: usize) {
        let n = self.samples.len();
        if n < minimum {
            return;
        }
        let mean = self.samples.iter().copied().sum::<V2>() / q(n);
        let mut tensor = V2::ZERO;
        for &p in &self.samples {
            let a = p - mean;
            tensor += V2::new(a.x * a.x - a.y * a.y, TWO * a.x * a.y);
        }
        let axis = V2::from_angle(MID * tensor.y.atan2(tensor.x));
        let normal = axis.perp();
        let mut rss = ZERO;
        let mut lo = Q::MAX;
        let mut hi = -Q::MAX;
        for p in self.samples {
            let d = p - mean;
            rss += d.dot(normal).powi(2);
            lo = lo.min(d.dot(axis));
            hi = hi.max(d.dot(axis));
        }
        let rms = (rss / q(n)).sqrt();
        if rms <= (q(75) / q(100)) {
            segments.push((
                self.contrast / (ONE + rms),
                [mean + lo * axis, mean + hi * axis],
                rms,
            ));
        }
    }
}
fn contrast(a: [u16; 4], b: [u16; 4]) -> Q {
    let opacity = u32::from(a[3].min(b[3]));
    let color = (0..3)
        .map(|i| u32::from(a[i].abs_diff(b[i])) * opacity)
        .max()
        .unwrap();
    q(color.max(u32::from(a[3].abs_diff(b[3])) * 65535)) / q(65535u32.pow(2))
}
fn line_tracks(image: &alignment::Reference, transpose: bool, lines: &mut Vec<(Q, Segment, Q)>) {
    let [w, h] = image.size;
    let (nx, ny) = if transpose { (h, w) } else { (w, h) };
    let pos = |x: usize, y: usize| if transpose { x * w + y } else { y * w + x };
    let minimum = 8usize.max(ny.div_ceil(64));
    let mut active = BTreeMap::<usize, Track>::new();
    let mut gradients = vec![ZERO; nx + 1];
    for y in 0..ny {
        for (x, g) in gradients.iter_mut().enumerate().take(nx).skip(1) {
            let pixel = |i| image.pixels[pos(i, y)];
            let near = contrast(pixel(x - 1), pixel(x));
            let mut coarse = ZERO;
            for r in [2, 4] {
                if x >= r && x + r <= nx {
                    coarse = coarse.max(contrast(pixel(x - r), pixel(x + r - 1)) / q(r));
                }
            }
            *g = near + coarse;
        }
        let mut next = BTreeMap::new();
        for x in 1..nx {
            let peak = gradients[x];
            if peak < (q(35) / q(1000)) || peak <= gradients[x - 1] || peak < gradients[x + 1] {
                continue;
            }
            let total = gradients[x - 1] + peak + gradients[x + 1];
            let sub = q(x) + (gradients[x + 1] - gradients[x - 1]) / total;
            let p = if transpose {
                V2::new(q(y) + MID, sub)
            } else {
                V2::new(sub, q(y) + MID)
            };
            let index = active
                .range(x.saturating_sub(2)..=x + 2)
                .filter_map(|(&id, t)| {
                    let last = *t.samples.last().unwrap();
                    let predicted = if t.samples.len() > 1 {
                        last + (last - t.samples[0]) / q(t.samples.len() - 1)
                    } else {
                        last
                    };
                    let d = p.distance(predicted);
                    (d <= (q(175) / q(100))).then_some((d, id))
                })
                .min_by(|a, b| a.0.cmp(&b.0));
            let mut track = match index {
                Some((_, i)) => active.remove(&i).unwrap(),
                None => Track::default(),
            };
            track.samples.push(p);
            track.contrast += peak;
            next.insert(x, track);
        }
        for t in active.into_values() {
            t.finish(lines, minimum);
        }
        active = next;
    }
    for t in active.into_values() {
        t.finish(lines, minimum);
    }
}
fn line([a, b]: Segment) -> Result<(V2, Q)> {
    let n = (b - a)
        .perp()
        .try_normalize()
        .ok_or_else(|| bad("zero-length image axis"))?;
    Ok((n, a.dot(n)))
}
fn intersection(group: &[Segment]) -> Result<Option<(V2, Q)>> {
    if group.len() < 2 {
        return Err(bad("each direction needs at least two lines"));
    }
    let (mut u, mut v) = (V2::ZERO, V2::ZERO);
    let mut b = V2::ZERO;
    for &s in group {
        let (n, d) = line(s)?;
        u += n * n.x;
        v += n * n.y;
        b += d * n;
    }
    if u.perp_dot(v) <= (ONE / q(1 << 26)) * (q(group.len())).powi(2) {
        return Ok(None);
    }
    let point = V2::new(b.perp_dot(v), u.perp_dot(b)) / u.perp_dot(v);
    let mut sum = ZERO;
    for &s in group {
        let (n, d) = line(s)?;
        sum += (n.dot(point) - d).powi(2);
    }
    if !(point.is_finite() && sum.is_finite()) {
        return Err(bad("unbounded vanishing point"));
    }
    Ok(Some((point, (sum / q(group.len())).sqrt())))
}
pub(super) fn camera(principal: V2, groups: &[Vec<Segment>]) -> Result<Value> {
    if !(2..=3).contains(&groups.len()) {
        return Err(bad("two or three orthogonal axis families required"));
    }
    let mut points = vec![];
    let mut residuals = vec![];
    for (i, g) in groups.iter().enumerate() {
        let Some((v, r)) = intersection(g)? else {
            return Err(Error::new(
                "unobservable_camera",
                format!("parallel or coincident lines in family {i}"),
            ));
        };
        points.push(v);
        residuals.push(r);
    }
    let mut square = ZERO;
    let mut count = 0;
    for (i, p) in points.iter().enumerate() {
        for q in &points[..i] {
            let f2 = -(*p - principal).dot(*q - principal);
            if f2 <= ZERO || !f2.is_finite() {
                return Err(Error::new(
                    "incompatible_camera",
                    "orthogonal directions require positive focal length",
                ));
            }
            square += f2;
            count += 1;
        }
    }
    let focal = (square / q(count)).sqrt();
    let rays = points
        .iter()
        .map(|p| (*p - principal).extend(focal).normalize())
        .collect::<Vec<_>>();
    let mut error = ZERO;
    for (i, a) in rays.iter().enumerate() {
        for b in &rays[..i] {
            error = error.max(a.dot(*b).abs());
        }
    }
    Ok(
        json!({"kind":"perspective","calibrated":false,"source":"estimated_orthogonal_lines","principal_px":principal,"focal_px":focal,
        "vanishing_points":points,"line_rms_px":residuals,"axis_rays":rays,"orthogonality_error":error,
        "unknown":["absolute_scale","camera_distance","axis_signs"],"verified":false}),
    )
}
pub(super) fn analyze(img: &alignment::Reference, report: &mut Value) -> Result<()> {
    let mut lines = vec![];
    line_tracks(img, false, &mut lines);
    line_tracks(img, true, &mut lines);
    lines.sort_by_key(|a| std::cmp::Reverse(a.0));
    let mut selected = vec![];
    for &(_, s, _) in lines.iter().take(96) {
        let (n, d) = line(s)?;
        if !selected
            .iter()
            .any(|&[a, b]: &Segment| (n.dot(a) - d).abs().max((n.dot(b) - d).abs()) < ONE)
        {
            selected.push(s);
        }
    }
    // Deterministic pair consensus, refitted using every supporting line.
    let mut hypotheses = BTreeSet::new();
    for (i, &s) in selected.iter().enumerate() {
        for &t in &selected[..i] {
            let Some((p, _)) = intersection(&[s, t])? else {
                continue;
            };
            let mut group = vec![];
            for (j, &[a, b]) in selected.iter().enumerate() {
                let axis = b - a;
                let ray = p - (a + b) * MID;
                if ray.length() > axis.length()
                    && ray.perp_dot(axis).abs() <= ray.length() * (q(15) / q(10))
                {
                    group.push(j);
                }
            }
            if group.len() >= 3 {
                hypotheses.insert(group);
            }
        }
    }
    let mut groups = hypotheses.into_iter().collect::<Vec<_>>();
    groups.sort_by_key(|g| std::cmp::Reverse(g.len()));
    let mut used = BTreeSet::new();
    let mut families = vec![];
    let mut vps = vec![];
    for ids in groups {
        if ids.iter().any(|i| used.contains(i)) {
            continue;
        }
        let g = ids.iter().map(|&i| selected[i]).collect::<Vec<_>>();
        if let Some((p, rms)) = intersection(&g)? {
            used.extend(ids.iter().copied());
            vps.push(json!({"point_px":p,"rms_px":rms,"line_indices":ids}));
            families.push(g);
        }
        if families.len() == 3 {
            break;
        }
    }
    let principal = V2::new(q(img.size[0]), q(img.size[1])) * MID;
    let mut cameras = vec![];
    for (i, f) in families.iter().enumerate() {
        for (j, g) in families[..i].iter().enumerate() {
            match camera(principal, &[g.clone(), f.clone()]) {
                Ok(mut c) => {
                    c["assumed_principal"] = json!("image_center");
                    c["families"] = json!([j, i]);
                    cameras.push(c);
                }
                Err(e) if e.code == "incompatible_camera" => {
                    cameras.push(json!({"families":[j,i],"rejected":e}));
                }
                Err(e) => return Err(e),
            }
        }
    }
    report["structure_lines_px"] = json!(selected);
    report["detected_segments"] = json!(lines.len());
    report["vanishing_points"] = Value::Array(vps);
    report["camera_candidates"] = Value::Array(cameras);
    report["camera_status"] = json!(if report["camera_candidates"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c.get("focal_px").is_some())
    {
        "estimated"
    } else {
        "unobservable"
    });
    Ok(())
}

// Work on the joined model raster. Integer differences screen flat pixels
// before the subpixel fit. Tracks may never cross an ID discontinuity.
pub(super) fn shading(frame: &clay::Exposure, scale: usize) -> Vec<(usize, Segment, Q)> {
    let [w, h] = frame.size;
    let mut out = vec![];
    for transpose in [false, true] {
        let (nx, ny) = if transpose { (h, w) } else { (w, h) };
        let pos = |x: usize, y: usize| if transpose { x * w + y } else { y * w + x };
        let mut active = BTreeMap::<(usize, usize), Track>::new();
        let mut grad = vec![0u32; nx + 1];
        for y in 0..=ny {
            // An empty final scan terminates tracks at the viewport edge.
            let mut next = BTreeMap::new();
            if y < ny {
                for (x, g) in grad.iter_mut().enumerate().take(nx).skip(1) {
                    *g = 0;
                    let id = frame.ids[pos(x, y)];
                    if id == 0 {
                        continue;
                    }
                    for r in [1, 2, 4] {
                        if x < r
                            || x + r > nx
                            || frame.ids[pos(x - r, y)] != id
                            || frame.ids[pos(x + r - 1, y)] != id
                        {
                            break;
                        }
                        *g += u32::from(
                            frame.rgba[4 * pos(x - r, y)]
                                .abs_diff(frame.rgba[4 * pos(x + r - 1, y)]),
                        ) * 4
                            / r as u32;
                    }
                }
                for x in 1..nx {
                    if grad[x] < 140 || grad[x] <= grad[x - 1] || grad[x] < grad[x + 1] {
                        continue;
                    }
                    let id = frame.ids[pos(x, y)] as usize;
                    let u = q(x)
                        + (q(grad[x + 1]) - q(grad[x - 1]))
                            / q(grad[x - 1] + grad[x] + grad[x + 1]);
                    let p = if transpose {
                        V2::new(q(y) + MID, u)
                    } else {
                        V2::new(u, q(y) + MID)
                    };
                    let mut track = [x, x - 1, x + 1]
                        .into_iter()
                        .find_map(|i| active.remove(&(id, i)))
                        .unwrap_or_else(Track::default);
                    track.samples.push(p);
                    next.insert((id, x), track);
                }
            }
            for ((id, _), t) in active {
                let mut lines = vec![];
                t.finish(&mut lines, 8 * scale);
                for (_, seg, rms) in lines {
                    out.push((id - 1, seg.map(|p| p / q(scale)), rms / q(scale)));
                }
            }
            active = next;
        }
    }
    out
}
