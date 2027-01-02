//! Registered display-space measurements. Invalid / occluded pixels
//! terminate a profile, so a missing interval cannot create a period.
use super::*;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Colors {
    background_rgb: [u8; 3],
    ink_rgb: [u8; 3],
}
fn rgb(img: &[u8], k: usize) -> [i32; 3] {
    std::array::from_fn(|c| i32::from(img[4 * k + c]))
}
pub(super) fn validate(colors: &BTreeMap<String, Colors>) -> Result<()> {
    for (name, c) in colors {
        if !matches!(
            name.as_str(),
            "base_color" | "ao" | "roughness" | "metallic" | "tangent_normal" | "shaded"
        ) || c.background_rgb == c.ink_rgb
        {
            return Err(bad(format!(
                "pattern_colors.{name} needs a supported pass and distinct RGB endpoints"
            )));
        }
    }
    Ok(())
}
fn palette(img: &[u8], ids: &[usize], colors: Option<&Colors>) -> ([i32; 3], [i32; 3]) {
    if let Some(c) = colors {
        return (c.background_rgb.map(i32::from), c.ink_rgb.map(i32::from));
    }
    // Resolve modes at full display precision. Require support in the
    // contrast tail, so an isolated highlight cannot set the threshold.
    let mut samples: Vec<_> = ids.iter().map(|&i| rgb(img, i)).collect();
    samples.sort_unstable();
    let bg = samples
        .chunk_by(|a, b| a == b)
        .max_by_key(|g| g.len())
        .unwrap()[0];
    let distance = |p: &[i32; 3]| (0..3).map(|c| (p[c] - bg[c]).pow(2)).sum::<i32>();
    let tail = samples.len().div_ceil(200).max(3).min(samples.len());
    let rank = samples.len() - tail;
    let (_, ink, _) = samples.select_nth_unstable_by_key(rank, |p| (distance(p), *p));
    (bg, *ink)
}

#[derive(Default)]
struct Moments {
    n: i64,
    x: i64,
    y: i64,
    xx: i64,
    xy: i64,
    yy: i64,
}
impl Moments {
    fn add(&mut self, k: usize, w: usize) {
        let (x, y) = ((k % w) as i64, (k / w) as i64);
        self.n += 1;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.xy += x * y;
        self.yy += y * y;
    }
    fn center(&self) -> V2 {
        V2::new(num(self.x), num(self.y)) / num(self.n) + V2::splat(MID)
    }
    // Centred second moments in double-angle form. Pool within-component
    // inertia so the displacement between stripes cannot rotate their axis.
    fn tensor(&self) -> (V2, Q) {
        let n = num(self.n);
        let (x, y) = (num(self.x), num(self.y));
        let (xx, yy) = (num(self.xx) - x * x / n, num(self.yy) - y * y / n);
        (V2::new(xx - yy, TWO * (num(self.xy) - x * y / n)), xx + yy)
    }
}
fn median(values: &mut [i64]) -> Option<Q> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    Some(num(values[values.len() / 2] + values[(values.len() - 1) / 2]) / num(2 * UNIT))
}
const UNIT: i64 = 65536;

struct Signal {
    w: usize,
    h: usize,
    values: Vec<i16>,
}
impl Signal {
    // Only fully visible Sobel stencils vote. Crop or occluder outlines
    // must not determine the orientation of a fragmented print.
    fn edge_axis(&self, ids: &[usize]) -> Option<(V2, Q)> {
        let w = self.w;
        let (mut xx, mut yy, mut xy) = (0i64, 0i64, 0i64);
        let mut n = 0;
        for &k in ids {
            if k < w || k + w >= self.values.len() || k % w == 0 || k % w + 1 == w {
                continue;
            }
            let a = [
                k - w - 1,
                k - w,
                k - w + 1,
                k - 1,
                k + 1,
                k + w - 1,
                k + w,
                k + w + 1,
            ]
            .map(|i| i64::from(self.values[i]));
            if a.iter().any(|&v| v < 0) {
                continue;
            }
            let [l, t, r, u, v, b, d, e] = a;
            let x = r + 2 * v + e - l - 2 * u - b;
            let y = b + 2 * d + e - l - 2 * t - r;
            if x * x + y * y >= 256 * 256 {
                xx += x * x;
                yy += y * y;
                xy += x * y;
                n += 1;
            }
        }
        let axis = V2::new(num(yy - xx), num(-2 * xy));
        let trace = num(xx + yy);
        (n >= 16 && axis.length() * num(5) >= trace * num(3)).then_some((axis, trace))
    }

    fn bilinear(&self, x: i64, y: i64) -> Option<i64> {
        if x < 0 || y < 0 {
            return None;
        }
        let (u, v) = ((x / UNIT) as usize, (y / UNIT) as usize);
        if u + 1 >= self.w || v + 1 >= self.h {
            return None;
        }
        let k = v * self.w + u;
        let [a, b, c, d] =
            [k, k + 1, k + self.w, k + self.w + 1].map(|k| i64::from(self.values[k]));
        if a.min(b).min(c).min(d) < 0 {
            return None;
        }
        let (s, t) = (x % UNIT, y % UNIT);
        Some(((a * (UNIT - s) + b * s) * (UNIT - t) + (c * (UNIT - s) + d * s) * t) / UNIT)
    }
    // Each chord has two interpolated half-contrast crossings. Use only
    // complete chords and consecutive centres within one visible interval.
    fn profiles(&self, axis: V2, center: V2) -> Value {
        let fixed = |v: Q| (v * num(UNIT)).round().int() as i64;
        let [dx, dy] = axis.to_array().map(fixed);
        let [cx, cy] = (center - V2::splat(MID)).to_array().map(fixed);
        let radius = (self.w + self.h) as i64;
        let mut widths = vec![];
        let mut periods = vec![];
        let mut pairs = vec![];
        let mut starts = vec![];
        for row in (-radius..=radius).step_by((radius as usize / 256).max(1)) {
            let mut start: Option<i64> = None;
            let mut prev: Option<i64> = None;
            let mut last: Option<i64> = None;
            let mut pending = vec![];
            let mut repeat = false;
            for t in -radius..=radius {
                let Some(v) = self.bilinear(cx - row * dy + t * dx, cy + row * dx + t * dy) else {
                    prev = None;
                    start = None;
                    last = None;
                    pending.clear();
                    repeat = false;
                    continue;
                };
                const LEVEL: i64 = 128 * UNIT;
                if let Some(u) = prev
                    && (u < LEVEL) != (v < LEVEL)
                {
                    let cross = (t - 1) * UNIT + (LEVEL - u) * UNIT / (v - u);
                    if v >= LEVEL {
                        start = Some(cross)
                    } else if let Some(left) = start.take() {
                        let mid = (cross + left) / 2;
                        widths.push(cross - left);
                        if let Some(a) = last {
                            pairs.push(mid - a);
                            starts.push(a);
                            pending.push(mid - a);
                            if pending.len() >= 2 {
                                repeat = true
                            }
                            if repeat {
                                periods.append(&mut pending)
                            }
                        }
                        last = Some(mid)
                    }
                }
                prev = Some(v);
            }
        }
        let width = median(&mut widths);
        // Each pair above was measured inside one uninterrupted interval.
        // Require different pairs, not repeated scans of the same two stripes.
        let mut pooled = false;
        if periods.is_empty() && pairs.len() >= 4 {
            let p = median(&mut pairs).unwrap();
            let step = fixed(p);
            starts.sort_unstable();
            let split = starts.partition_point(|x| *x < starts[0] + step * 3 / 4);
            if split >= 2 && starts.len() - split >= 2 && step >= 2 * UNIT {
                let anchor = starts[split / 2];
                let consistent = starts
                    .iter()
                    .filter(|&&x| {
                        let d = (x - anchor).rem_euclid(step);
                        d.min(step - d) * 6 <= step
                    })
                    .count();
                if consistent * 5 >= 4 * starts.len() {
                    pooled = true;
                    periods = pairs;
                }
            }
        }
        let pitch = median(&mut periods);
        let mad = pitch.and_then(|v| {
            let center = fixed(v);
            for k in &mut periods {
                *k = (*k - center).abs()
            }
            median(&mut periods)
        });
        let stable = pitch
            .zip(mad)
            .filter(|(p, m)| *p >= TWO && *m * num(5) <= *p && periods.len() >= 4)
            .map(|x| x.0);
        json!({"axis":axis,"width_px":width,"chords":widths.len(),"pitch_px":stable,"pooled_visible_pairs":pooled,"spacing_samples":periods.len(),"spacing_mad_px":mad,"period_status":if stable.is_some(){"measured"}else{"inconclusive"}})
    }
}

// Circular motifs on a square lattice have isotropic second moments.
// Nearest-neighbour directions agree modulo a quarter turn. Estimate
// that direction without choosing an artificial major axis.
fn lattice(centers: &mut [[i64; 2]]) -> Option<(Q, Q)> {
    if centers.len() < 5 {
        return None;
    }
    centers.sort_unstable();
    let mut sum = V2::ZERO;
    let mut count = 0usize;
    for i in (0..centers.len()).step_by(centers.len().div_ceil(256)) {
        let [x, y] = centers[i];
        let mut nearest = i64::MAX;
        let mut direction = None;
        for (u, v) in [(&centers[..i], true), (&centers[i + 1..], false)] {
            for j in 0..u.len() {
                let [a, b] = u[if v { u.len() - j - 1 } else { j }];
                let dx = a - x;
                if dx * dx > nearest {
                    break;
                }
                let dy = b - y;
                let d = dx * dx + dy * dy;
                if d != 0 && d < nearest {
                    nearest = d;
                    direction = Some((dx, dy));
                }
            }
        }
        if let Some((dx, dy)) = direction {
            let axis = V2::new(num(dx), num(dy)).normalize();
            let twice = axis.rotate(axis);
            sum += twice.rotate(twice);
            count += 1;
        }
    }
    if count < 5 || sum.length() * num(4) < num(3 * count) {
        return None;
    }
    Some((sum.y.atan2(sum.x) / num(4), sum.length() / num(count)))
}
pub(super) fn measure(
    img: &[u8],
    ids: &[usize],
    size: [usize; 2],
    colors: Option<&Colors>,
    srgb: bool,
) -> Value {
    let [w, h] = size;
    let (bg, ink) = palette(img, ids, colors);
    // The graph mixes base color in linear space. A display-code
    // midpoint would systematically inflate light marks on dark paint.
    static LINEAR: std::sync::LazyLock<[i64; 256]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|i| {
            (crate::sample::linear(i as u16 * 257) * num(65535))
                .round()
                .int() as i64
        })
    });
    let decode = |c: i32| {
        if srgb {
            LINEAR[c as usize]
        } else {
            i64::from(c) * 257
        }
    };
    let base = bg.map(decode);
    let delta: [i64; 3] = std::array::from_fn(|c| decode(ink[c]) - base[c]);
    let length = delta.iter().map(|x| x * x).sum::<i64>();
    let empty = |reason: &str| json!({"status":"unmeasured","reason":reason,"pixels":0,"centroid_px":null,"median_width_px":null,"median_pitch_px":null});
    let contrast = (0..3).map(|c| (ink[c] - bg[c]).pow(2)).sum::<i32>();
    if length == 0 {
        return empty("insufficient RGB contrast");
    }
    let mut signal = Signal {
        w,
        h,
        values: vec![-1; w * h],
    };
    let mut all = Moments::default();
    for &k in ids {
        let p = rgb(img, k);
        let v = (0..3)
            .map(|c| (decode(p[c]) - base[c]) * delta[c])
            .sum::<i64>();
        let level = ((v * 256 + length / 2) / length).clamp(0, 256);
        signal.values[k] = level as i16;
        if level >= 128 {
            all.add(k, w)
        }
    }
    if all.n == 0 || all.n as usize == ids.len() {
        return empty("no visible contrast boundary");
    }
    let edges = signal.edge_axis(ids);
    let mut seen = vec![false; w * h];
    let mut stack = vec![];
    let (mut tensor, mut trace) = (V2::ZERO, ZERO);
    let mut centers = vec![];
    for &k in ids {
        if signal.values[k] < 128 || seen[k] {
            continue;
        }
        stack.push(k);
        seen[k] = true;
        let mut part = Moments::default();
        while let Some(i) = stack.pop() {
            part.add(i, w);
            let (x, y) = (i % w, i / w);
            for v in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for u in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = v * w + u;
                    if signal.values[j] >= 128 && !seen[j] {
                        seen[j] = true;
                        stack.push(j)
                    }
                }
            }
        }
        if part.n >= 3 {
            let (t, m) = part.tensor();
            tensor += t;
            trace += m;
            centers.push([part.x * UNIT / part.n, part.y * UNIT / part.n]);
        }
    }
    let components = centers.len();
    if contrast < 4 && (all.n < 12 || edges.is_none() && components < 5) {
        return empty("weak RGB contrast without coherent structure");
    }
    let center = all.center();
    let (global, scatter) = all.tensor();
    let scale = (scatter / num(all.n) + ONE / num(6)).sqrt();
    let mut result = json!({"status":"measured","components":components,"pixels":all.n,"centroid_px":center,"rms_radius_px":scale,"background_rgb":bg,"ink_rgb":ink,"contrast_space":if srgb{"linear_srgb"}else{"display_code"},"color_source":if colors.is_some(){"declared"}else{"rgb_mode_and_supported_contrast"},"median_width_px":null,"median_pitch_px":null,"axis_deg":null});
    result["contrast_squared_rgb8"] = json!(contrast);
    let mut kind = "component";
    if let Some((edge, energy)) = edges
        && (tensor.length() * TWO < trace
            || tensor.dot(edge) < tensor.length() * edge.length() * num(98) / num(100))
    {
        kind = "visible_edges";
        tensor = edge;
        trace = energy;
    }
    if trace == ZERO || tensor.length() * num(10) < trace {
        tensor = global;
        trace = scatter;
        kind = "layout";
    }
    let (angle, coherence, period) = if trace == ZERO || tensor.length() * num(10) < trace {
        let Some((a, c)) = lattice(&mut centers) else {
            result["direction_status"] = json!("ambiguous");
            return result;
        };
        kind = "lattice";
        (a, c, 90)
    } else {
        (tensor.y.atan2(tensor.x) * MID, tensor.length() / trace, 180)
    };
    result["axis_period_deg"] = json!(period);
    let axis = V2::from_angle(angle);
    let across = signal.profiles(axis.perp(), center);
    let along = signal.profiles(axis, center);
    result["direction_status"] = json!("measured");
    result["axis_source"] = json!(kind);
    result["axis_deg"] = json!(if period == 180 && tensor.y == ZERO {
        if tensor.x < ZERO { num(90) } else { ZERO }
    } else if angle < ZERO {
        angle.to_degrees() + num(period)
    } else {
        angle.to_degrees()
    });
    result["axis_coherence"] = json!(coherence);
    result["median_width_px"] = across["width_px"].clone();
    let which = if across["pitch_px"].is_number() {
        "across"
    } else {
        "along"
    };
    result["profiles"] = json!({"along":along,"across":across});
    if result["profiles"][which]["pitch_px"].is_number() {
        result["median_pitch_px"] = result["profiles"][which]["pitch_px"].clone();
        result["pitch_axis"] = json!(which);
    }
    if contrast < 4 && result["median_pitch_px"].is_null() && edges.is_none() {
        return empty("weak RGB contrast without stable repetition");
    }
    result
}
pub(super) fn compare(a: &Value, b: &Value) -> Value {
    let difference = |k: &str| {
        a[k].fixed_value()
            .zip(b[k].fixed_value())
            .map(|(x, y)| x - y)
    };
    let ratio = |k: &str| {
        a[k].fixed_value()
            .zip(b[k].fixed_value())
            .filter(|(_, y)| *y > ZERO)
            .map(|(x, y)| x / y)
    };
    let angle = a["axis_period_deg"]
        .fixed_value()
        .filter(|_| a["axis_source"] == b["axis_source"])
        .and_then(|period| {
            difference("axis_deg").map(|v| (v + period + period * MID) % period - period * MID)
        });
    let same = a["pitch_axis"] == b["pitch_axis"];
    json!({"rotation_deg":angle,"width_delta_px":difference("median_width_px"),"pitch_delta_px":if same{difference("median_pitch_px")}else{None},"period_ratio":if same{ratio("median_pitch_px")}else{None},"rms_scale_ratio":ratio("rms_radius_px")})
}
