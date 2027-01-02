//! Section-space construction. Supports point from a ball centre to its contacts;
//! concavity therefore does not require guessing a sign from the mesh winding.
use super::*;

const SAMPLE_LIMIT: usize = 1_000_000;

#[derive(Deserialize)]
struct Knot {
    t: Q,
    radius_mm: Q,
    derivative: Option<Q>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Limits {
    max_displacement_mm: Option<Q>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Options {
    op: String,
    radius_mode: String,
    radius_mm: Option<Q>,
    radius_profile: Option<Vec<Knot>>,
    interpolation: Option<String>,
    lock_endpoints: bool,
    continuity: String,
    distribution: Option<String>,
    fixed_vertices: BTreeSet<usize>,
    feature_vertices: BTreeSet<usize>,
    weights: Option<BTreeMap<String, Q>>,
    min_segments: Option<usize>,
    max_segments: Option<usize>,
    segments: Option<usize>,
    chord_tolerance_mm: Option<Q>,
    normal_tolerance_deg: Option<Q>,
    max_edge_mm: Option<Q>,
    max_aspect_ratio: Option<Q>,
    max_displacement_mm: Option<Q>,
    radius_tolerance_mm: Option<Q>,
    tangent_tolerance_deg: Option<Q>,
    budget: Limits,
}

fn singular(reason: &str) -> Error {
    Error::new("fillet_offset_singularity", reason)
}
fn conflict(reason: &str) -> Error {
    Error::new("fillet_radius_conflict", reason)
}
fn precision(reason: &str) -> Error {
    Error::new("fillet_precision_exceeded", reason)
}

impl Options {
    fn parse(v: &Value, rebuild: bool) -> Result<Self> {
        let mut o = Self::deserialize(v).map_err(bad)?;
        if o.radius_mm.is_some_and(|r| r <= ZERO) {
            return Err(Error::new(
                "fillet_invalid_radius",
                "radius_mm must be positive",
            ));
        }
        let profile = o.radius_profile.is_some();
        if (profile && o.radius_mm.is_some())
            || (!profile
                && (o.interpolation.is_some()
                    || o.lock_endpoints
                    || o.op == "variable_fillet"
                    || o.radius_mode == "profile"))
            || (o.radius_mm.is_none() && (o.op == "replace_fillet" || o.radius_mode == "fixed"))
            || (profile && matches!(o.radius_mode.as_str(), "constant" | "fixed"))
            || (o.op == "remove_fillet"
                && (profile || o.radius_mm.is_some() || o.continuity == "g2"))
        {
            return Err(conflict("incompatible radius mode, operation or profile"));
        }
        if o.continuity == "g2"
            && (profile || matches!(o.radius_mode.as_str(), "fixed" | "constant"))
        {
            return Err(Error::new(
                "fillet_curvature_conflict",
                "G2 needs a curvature ramp, not a prescribed ball envelope",
            ));
        }
        if o.min_segments == Some(0)
            || o.max_segments == Some(0)
            || o.segments == Some(0)
            || o.chord_tolerance_mm.is_some_and(|x| x <= ZERO)
            || o.max_edge_mm.is_some_and(|x| x <= ZERO)
            || o.max_aspect_ratio.is_some_and(|x| x < ONE)
            || o.normal_tolerance_deg
                .is_some_and(|x| x <= ZERO || x > num(180))
            || o.tangent_tolerance_deg
                .is_some_and(|x| x < ZERO || x > num(180))
            || o.radius_tolerance_mm.is_some_and(|x| x < ZERO)
            || o.max_displacement_mm.is_some_and(|x| x < ZERO)
            || o.budget.max_displacement_mm.is_some_and(|x| x < ZERO)
        {
            return Err(bad("invalid fillet resolution, angle or distance limit"));
        }
        if let Some(w) = &o.weights
            && (w.is_empty() || w.values().any(|&v| v < ZERO) || !w.values().any(|&v| v > ZERO))
        {
            return Err(bad("fillet weights must be nonnegative and not all zero"));
        }
        if rebuild && o.segments.is_none() && o.op != "remove_fillet" {
            o.chord_tolerance_mm.get_or_insert(ONE / num(100));
        }
        Ok(o)
    }
}

// dR/dt is with respect to normalized centreline distance, not a knot index.
struct Span {
    t: Q,
    h: Q,
    r: Q,
    a: Q,
    b: Q,
    c: Q,
}
impl Span {
    fn at(&self, u: Q) -> (Q, Q) {
        (
            self.r + u * (self.c + u * (self.b + u * self.a)),
            (self.c + u * (TWO * self.b + num(3) * u * self.a)) / self.h,
        )
    }
    fn check(&self) -> Result<()> {
        // Every interior minimum is a root of the quadratic derivative.
        let d = self.b * self.b - num(3) * self.a * self.c;
        if !d.is_finite() || !self.at(ONE).1.is_finite() {
            return Err(precision("radius profile exceeds fixed-point range"));
        }
        if d >= ZERO {
            let roots = if self.a != ZERO {
                [
                    (-self.b - d.sqrt()) / (num(3) * self.a),
                    (-self.b + d.sqrt()) / (num(3) * self.a),
                ]
            } else if self.b != ZERO {
                [-self.c / (TWO * self.b), ZERO]
            } else {
                [ZERO; 2]
            };
            for u in roots {
                if u > ZERO && u < ONE && self.at(u).0 <= ZERO {
                    return Err(Error::new(
                        "fillet_invalid_radius",
                        "Hermite radius becomes nonpositive between controls",
                    )
                    .details(json!({"t":self.t+self.h*u,"radius_mm":self.at(u).0})));
                }
            }
        }
        Ok(())
    }
}

fn profile(o: &Options, knots: &[Knot], ring: bool) -> Result<Vec<Span>> {
    if knots.len() < 2
        || knots[0].t != ZERO
        || knots.last().unwrap().t != ONE
        || knots.windows(2).any(|k| k[0].t >= k[1].t)
        || knots.iter().any(|k| k.radius_mm <= ZERO)
    {
        return Err(Error::new(
            "fillet_invalid_radius",
            "profile needs positive radii at strictly increasing t spanning [0,1]",
        ));
    }
    let mode = o.interpolation.as_deref().unwrap_or("monotone_cubic");
    if mode != "hermite" && knots.iter().any(|k| k.derivative.is_some()) {
        return Err(conflict("custom derivatives require interpolation=hermite"));
    }
    let secant = |i: usize| {
        let h = knots[i + 1].t - knots[i].t;
        (h, (knots[i + 1].radius_mm - knots[i].radius_mm) / h)
    };
    let slope = |i: usize| {
        if let Some(d) = knots[i].derivative {
            return d;
        }
        if !ring && i == 0 {
            return secant(0).1;
        }
        if !ring && i + 1 == knots.len() {
            return secant(i - 1).1;
        }
        let (h, x) = secant(if i == 0 { knots.len() - 2 } else { i - 1 });
        let (k, y) = secant(if i + 1 == knots.len() { 0 } else { i });
        if mode == "hermite" {
            return (h * x + k * y) / (h + k);
        }
        if x == ZERO || y == ZERO || x.signum() != y.signum() {
            return ZERO;
        }
        // Nonuniform weighted harmonic mean (shape-preserving PCHIP).
        let (a, b) = (h + TWO * k, TWO * h + k);
        (a + b) / (a / x + b / y)
    };
    (0..knots.len() - 1)
        .map(|i| {
            let (h, d) = secant(i);
            let delta = knots[i + 1].radius_mm - knots[i].radius_mm;
            let (a, b, c) = if mode == "linear" {
                if i > 0 && o.continuity != "g0" && secant(i - 1).1 != d {
                    return Err(Error::new(
                        "fillet_tangent_conflict",
                        "a linear slope break needs a sphere join; use monotone_cubic or g0",
                    )
                    .details(json!({"knot":i,"t":knots[i].t})));
                }
                (ZERO, ZERO, delta)
            } else {
                let (c, e) = (h * slope(i), h * slope(i + 1));
                (c + e - TWO * delta, num(3) * delta - TWO * c - e, c)
            };
            let span = Span {
                t: knots[i].t,
                h,
                r: knots[i].radius_mm,
                a,
                b,
                c,
            };
            span.check()?;
            Ok(span)
        })
        .collect()
}

// Solve n_i . delta = d_i in the transverse plane. Unlike a bisector-only
// construction this also handles unequal residuals on curved offset supports.
fn intersection([a, b]: [V3; 2], [x, y]: [Q; 2]) -> Result<V3> {
    let cross = a.cross(b);
    let v = (b.cross(cross) * x + cross.cross(a) * y) / cross.length_squared();
    if !v.is_finite() {
        return Err(singular("parallel contact normals or unresolved offset"));
    }
    Ok(v)
}

#[derive(Clone, Copy, Default)]
struct Support {
    curvature: Q,
    reach: Q,
    alignment: Q,
}

// Fit a signed osculating circle through the nearest transverse support edge
// and its known contact tangent. Ignore longitudinal edges of a curved rail.
fn supports(g: &Geometry, b: &Band) -> Vec<[Support; 2]> {
    let mut models = vec![[Support::default(); 2]; b.sections.len()];
    let kinds = detection::support_kinds(g, b);
    for side in 0..2 {
        let contacts: BTreeMap<_, _> = b
            .sections
            .iter()
            .enumerate()
            .map(|(i, s)| (g.points[s.ids[side * (s.ids.len() - 1)]], i))
            .collect();
        for &f in &b.supports[side] {
            let tri = g.faces[f];
            for id in tri {
                let Some(&i) = contacts.get(&g.points[id]) else {
                    continue;
                };
                let s = &b.sections[i];
                let n = s.normals[side];
                let tangent = s.axis.cross(n) * if side == 0 { -ONE } else { ONE };
                let model = &mut models[i][side];
                for j in tri {
                    if contacts.contains_key(&g.points[j]) {
                        continue;
                    }
                    let d = g.points[j] - g.points[id];
                    let reach = d.dot(tangent);
                    if reach <= ZERO {
                        continue;
                    }
                    let alignment = reach / d.length();
                    if alignment > model.alignment
                        || (alignment == model.alignment && reach < model.reach)
                    {
                        let height = n.dot(d);
                        *model = Support {
                            alignment,
                            reach,
                            curvature: if kinds[side] == "plane" {
                                ZERO
                            } else {
                                TWO * height / (reach * reach + height * height)
                            },
                        };
                    }
                }
            }
        }
    }
    models
}

fn offset(s: &Section, radius: Q, support: [Support; 2]) -> Result<(V3, [V3; 2])> {
    let change = radius - s.radius;
    let mut shift = intersection(s.normals, [-change; 2])?;
    let mut normals = s.normals;
    if support.iter().any(|m| m.curvature != ZERO) {
        // Rationalized signed distance to an offset circle, continuous at
        // k=0. Its gradient is the current ball-to-contact unit direction.
        let tolerance = s.radius.max(radius) * Q::ULP.sqrt();
        let mut converged = false;
        for _ in 0..24 {
            let mut residual = [ZERO; 2];
            for j in 0..2 {
                let k = support[j].curvature;
                let before = ONE + k * s.radius;
                let after = ONE + k * radius;
                if before == ZERO || after == ZERO || before.signum() != after.signum() {
                    return Err(
                        singular("support offset crosses its curvature centre").details(
                            json!({"side":j,"radius_mm":radius,"singular_radius_mm":-ONE/k}),
                        ),
                    );
                }
                let n = s.normals[j];
                let v = n * before - shift * k;
                let len = v.length();
                normals[j] = v * (after.signum() / len);
                residual[j] = (change * (after + before) + TWO * before * n.dot(shift)
                    - k * shift.length_squared())
                    / (after + after.signum() * len);
            }
            if !normals.iter().all(|n| n.is_finite()) || !residual.iter().all(|r| r.is_finite()) {
                return Err(singular("undefined support offset direction"));
            }
            if residual.iter().all(|r| r.abs() <= tolerance) {
                converged = true;
                break;
            }
            shift -= intersection(normals, residual)?;
        }
        if !converged {
            return Err(Error::new(
                "fillet_non_convergence",
                "curved offset intersection did not converge in 24 steps",
            ));
        }
    }
    for j in 0..2 {
        let n = s.normals[j];
        let tangent = s.axis.cross(n) * if j == 0 { -ONE } else { ONE };
        let travel = (shift + normals[j] * radius - n * s.radius).dot(tangent);
        if support[j].reach > ZERO && travel >= support[j].reach {
            return Err(Error::new("fillet_radius_too_large", "contact reaches the next support edge")
                .details(json!({"side":j,"travel_mm":travel,"available_mm":support[j].reach,"radius_mm":radius})));
        }
    }
    if normals[0].cross(normals[1]).dot(s.axis) <= ZERO {
        return Err(singular("support intersection reverses the section"));
    }
    Ok((s.center + shift, normals))
}

struct Arc {
    center: V3,
    start: V3,
    tangent: V3,
    radius: Q,
    angle: Q,
    blend: Option<g2::Profile>,
}
impl Arc {
    fn new(s: &mut Section, speed: Q, rate: Q) -> Result<Self> {
        // Differentiate the two support equations: n_i.C' = -R'. The
        // characteristic circle of the sphere family is NOT in the old
        // section plane: (P-C).C' + R R' = 0 and |P-C| = R.
        let v = s.axis * speed + intersection(s.normals, [-rate; 2])?;
        let length = v.length();
        if length <= rate.abs() || speed == ZERO {
            return Err(singular("radius derivative consumes the centreline speed")
                .details(json!({"center_speed":length,"radius_rate":rate})));
        }
        let axis = v / length;
        let beta = -rate / length;
        let scale = (ONE - beta * beta).sqrt();
        let [start, end] = s.normals.map(|n| (n - axis * beta).normalize());
        s.axis = axis * speed.signum();
        let angle = start.angle_between(end);
        if scale <= ZERO || angle <= ZERO || angle >= PI || start.cross(end).dot(s.axis) <= ZERO {
            return Err(singular(
                "collapsed characteristic circle or reversed contacts",
            ));
        }
        Ok(Self {
            center: s.center + axis * (s.radius * beta),
            radius: s.radius * scale,
            start,
            tangent: s.axis.cross(start),
            angle,
            blend: None,
        })
    }
    fn point(&self, t: Q) -> V3 {
        let (sin, cos) = (self.angle * t).sin_cos();
        let factor = self.blend.map_or(ONE, |p| p.radial(t)[0]);
        self.center + (self.start * cos + self.tangent * sin) * (self.radius * factor)
    }
    fn step(&self, o: &Options) -> Result<Q> {
        let mut step = self.angle;
        if let Some(e) = o.chord_tolerance_mm {
            // For a circular minor arc e>=R permits even a semicircle.
            if e < self.radius || self.blend.is_some() {
                let a = if let Some(profile) = self.blend {
                    (num(8) * e / profile.acceleration()).sqrt()
                } else {
                    TWO * (ONE - e / self.radius).acos()
                };
                step = step.min(a);
            }
        }
        if let Some(deg) = o.normal_tolerance_deg {
            // |dT/da| <= |P''| / |P'| and |P'| >= R for these blends.
            let turn = self.blend.map_or(ONE, |p| p.acceleration() / self.radius);
            step = step.min(deg.to_radians() / turn);
        }
        if let Some(edge) = o.max_edge_mm
            && (edge < TWO * self.radius || self.blend.is_some())
        {
            step = step.min(if let Some(profile) = self.blend {
                // Integrate from the nearer end, where speed is R.
                edge / (self.radius + self.angle * MID * profile.acceleration())
            } else {
                TWO * (edge / (TWO * self.radius)).asin()
            });
        }
        if step <= ZERO {
            return Err(precision("angular step below Q127.128 resolution"));
        }
        Ok(step)
    }
    fn required(&self, o: &Options) -> Result<Q> {
        let count = (self.angle / self.step(o)?).ceil();
        if !count.is_finite() {
            return Err(precision("segment count exceeds Q127.128 range"));
        }
        Ok(count)
    }
}

// A row stores the diagonal and the first two superdiagonals of a symmetric
// system. The unknowns are normalized angles, not world-space coordinates:
// every iterate stays on the surface and retains both support contacts.
fn fit_angles(
    t: &mut [Q],
    source: &[Q],
    locked: &[bool],
    w: &BTreeMap<String, Q>,
    angle: Q,
) -> Result<()> {
    let n = t.len() - 1;
    let weight = |k: &str| w.get(k).copied().unwrap_or(ONE);
    let mut a = vec![[ZERO; 3]; n + 1];
    let mut rhs = vec![ZERO; n + 1];
    let mut term = |i: usize, coeff: &[Q], target: Q, weight: Q| {
        let mut b = target;
        for (j, &v) in coeff.iter().enumerate() {
            if locked[i + j] {
                b -= v * t[i + j];
            }
        }
        for (j, &v) in coeff.iter().enumerate() {
            if locked[i + j] {
                continue;
            }
            rhs[i + j] += weight * v * b;
            for (k, &u) in coeff.iter().enumerate().skip(j) {
                if !locked[i + k] {
                    a[i + j][k - j] += weight * v * u;
                }
            }
        }
    };
    // Dimensionless squared displacement, spacing and curvature-rate
    // residuals. Squared chord sagitta / R² is bounded by (delta_angle/2)²;
    // the endpoint chord tangent error is exactly half its angular step.
    for (i, &src) in source.iter().enumerate().take(n).skip(1) {
        term(i, &[ONE], src, weight("displacement") * angle * angle);
        term(i - 1, &[ONE, -TWO, ONE], ZERO, weight("curvature"));
    }
    for i in 0..n {
        term(i, &[-ONE, ONE], t[i + 1] - t[i], weight("spacing"));
        let contact = if i == 0 || i + 1 == n {
            weight("tangent")
        } else {
            ZERO
        };
        term(
            i,
            &[-ONE, ONE],
            ZERO,
            (weight("radius") + contact) * angle * angle / num(4),
        );
    }
    // Banded elimination preserves O(n) time/space and needs no iteration
    // tolerance. Reject rank deficiency rather than perturb a hard constraint.
    for i in 0..=n {
        if locked[i] {
            a[i][0] = ONE;
            rhs[i] = t[i];
        }
        if a[i][0] <= ZERO {
            return Err(conflict("singular weighted angular fit"));
        }
        for j in i + 1..=(i + 2).min(n) {
            let factor = a[i][j - i] / a[i][0];
            let b = rhs[i];
            rhs[j] -= factor * b;
            for k in j..=(i + 2).min(n) {
                let v = a[i][k - i];
                a[j][k - j] -= factor * v;
            }
        }
    }
    for i in (0..=n).rev() {
        let mut b = rhs[i];
        for j in i + 1..=(i + 2).min(n) {
            b -= a[i][j - i] * t[j];
        }
        t[i] = b / a[i][0];
    }
    Ok(())
}

fn source_angle(s: &Section, p: V3) -> Q {
    let d = p - s.center;
    let [a, b] = s.normals;
    s.axis.cross(a).dot(d).atan2(a.dot(d)) / a.angle_between(b)
}

// Invert cumulative mass, retaining each feature's polar angle as an exact
// boundary. A uniform arc integrates speed; adaptive mode also accounts for
// local radial damage and normal variation.
fn distribute(
    g: &Geometry,
    s: &Section,
    arc: &Arc,
    n: usize,
    mode: &str,
    o: &Options,
) -> Result<Vec<Q>> {
    let m = s.ids.len() - 1;
    let mut t = (0..=n).map(|i| num(i) / num(n)).collect::<Vec<_>>();
    let mut locked = vec![false; n + 1];
    locked[0] = true;
    locked[n] = true;
    let preserve = mode == "preserve_angle";
    let features = mode == "preserve_features";
    let mut original = Vec::new();
    if preserve
        || o.weights.is_some()
        || features
        || !o.fixed_vertices.is_empty()
        || !o.feature_vertices.is_empty()
    {
        original.reserve(m + 1);
        original.push(ZERO);
        for &id in &s.ids[1..m] {
            original.push(source_angle(s, g.points[id]));
        }
        original.push(ONE);
    }
    let interpolate = |samples: &[Q], i: usize| {
        let index = i * m;
        let left = index / n;
        samples[left].lerp(samples[(left + 1).min(m)], num(index % n) / num(n))
    };
    if preserve {
        for (i, v) in t.iter_mut().enumerate() {
            *v = interpolate(&original, i);
        }
    }
    if features || !o.fixed_vertices.is_empty() || !o.feature_vertices.is_empty() {
        for i in 1..m {
            let id = s.ids[i];
            if o.fixed_vertices.contains(&id)
                || o.feature_vertices.contains(&id)
                || (features && o.feature_vertices.is_empty())
            {
                let j = (i * n + m / 2) / m;
                if locked[j] || (o.fixed_vertices.contains(&id) && n != m) {
                    return Err(
                        conflict("resampling would replace or merge a protected vertex")
                            .details(json!({"vertex":id,"segments":n})),
                    );
                }
                locked[j] = true;
                t[j] = original[i];
            }
        }
    }
    let adaptive = mode == "adaptive";
    let integrate = adaptive || (mode == "uniform_arc" && arc.blend.is_some());
    let mut mass = Vec::new();
    if integrate {
        let bins = n.max(m) * 4;
        mass.reserve(bins + 1);
        mass.push(ZERO);
        let mut total = ZERO;
        for i in 0..bins {
            let u = (num(i) + MID) / num(bins);
            let [r, dr, ddr] = arc.blend.map_or([ONE, ZERO, ZERO], |p| p.radial(u));
            let mut density = r.hypot(dr);
            if adaptive {
                let id = s.ids[((i * m + bins / 2) / bins).min(m)];
                let v = (g.points[id] - s.center).reject_from_normalized(s.axis);
                let error = (v.length() / s.radius - ONE).abs();
                let turn = (r * r + TWO * dr * dr - r * ddr).abs() / (r * r + dr * dr);
                density *= (ONE + turn + error).sqrt();
            }
            total += density;
            mass.push(total);
        }
        if total <= ZERO {
            return Err(precision("invalid section sampling density"));
        }
    }
    if !preserve {
        let mut start = 0;
        for end in 1..=n {
            if !locked[end] {
                continue;
            }
            let a = t[start];
            let b = t[end];
            if a < ZERO || b > ONE || a >= b {
                return Err(conflict("protected angles are not ordered"));
            }
            let bins = mass.len().saturating_sub(1);
            let cumulative = |u: Q| {
                let x = u * num(bins);
                let i = x.int() as usize;
                mass[i].lerp(mass[(i + 1).min(bins)], x.fract())
            };
            for (i, slot) in t.iter_mut().enumerate().take(end).skip(start + 1) {
                let fraction = num(i - start) / num(end - start);
                *slot = if integrate {
                    let y = cumulative(a).lerp(cumulative(b), fraction);
                    let j = mass.partition_point(|&x| x < y).max(1);
                    (num(j - 1) + (y - mass[j - 1]) / (mass[j] - mass[j - 1])) / num(bins)
                } else {
                    a.lerp(b, fraction)
                };
            }
            start = end;
        }
    }
    if let Some(w) = &o.weights {
        let source = (0..=n)
            .map(|i| interpolate(&original, i))
            .collect::<Vec<_>>();
        fit_angles(&mut t, &source, &locked, w, arc.angle)?;
    }
    if adaptive {
        // Limit density-driven redistribution by the true maximum gap.
        // Maintain feasibility of the remaining intervals to the next anchor.
        let max_gap = arc.step(o)? / arc.angle;
        let mut start = 0;
        for end in 1..=n {
            if !locked[end] {
                continue;
            }
            let min_count = ((t[end] - t[start]) / max_gap).ceil();
            if min_count > num(end - start) {
                return Err(precision("insufficient samples between protected angles")
                    .details(json!({"from":start,"to":end,"required_segments":min_count})));
            }
            for i in start + 1..end {
                let lower = t[end] - num(end - i) * max_gap;
                let upper = t[i - 1] + max_gap;
                t[i] = t[i].max(lower).min(upper);
            }
            start = end;
        }
    }
    if t.windows(2).any(|p| p[0] >= p[1] || !p[0].is_finite()) {
        return Err(Error::new(
            "fillet_topology_invalid",
            "section angles fold; use uniform_angle or rebuild",
        )
        .details(json!({"vertices":s.ids})));
    }
    Ok(t)
}

pub(super) fn closed(g: &Geometry, b: &Band) -> bool {
    if b.sections.len() < 3 {
        return false;
    }
    let first: BTreeSet<_> = b.sections[0].ids.iter().map(|&i| g.points[i]).collect();
    let last: BTreeSet<_> = b
        .sections
        .last()
        .unwrap()
        .ids
        .iter()
        .map(|&i| g.points[i])
        .collect();
    b.faces.iter().any(|&i| {
        let f = g.faces[i].map(|id| g.points[id]);
        f.iter().any(|id| first.contains(id)) && f.iter().any(|id| last.contains(id))
    })
}

fn arcs(g: &Geometry, b: &Band, out: &mut Band, o: &Options, ring: bool) -> Result<Vec<Arc>> {
    let sections = &b.sections;
    let last = sections.len() - 1;
    let g2 = o.continuity == "g2";
    let mut station = Vec::with_capacity(last + 1);
    station.push(ZERO);
    for (i, p) in sections.windows(2).enumerate() {
        let length = p[1].center.distance(p[0].center);
        if length <= ZERO {
            return Err(singular("coincident or unresolved centreline stations"));
        }
        station.push(station[i] + length);
    }
    let total = station[last]
        + if ring {
            sections[last].center.distance(sections[0].center)
        } else {
            ZERO
        };
    let mut inferred = Vec::new();
    if b.kind == "variable_radius"
        && o.radius_profile.is_none()
        && o.radius_mm.is_none()
        && o.radius_mode != "constant"
    {
        if g2 {
            return Err(conflict(
                "variable-radius G2 requires a different transition family",
            ));
        }
        if total <= ZERO {
            return Err(singular("cannot parameterize variable centreline"));
        }
        inferred.extend(sections.iter().enumerate().map(|(i, s)| Knot {
            t: station[i] / total,
            radius_mm: s.radius,
            derivative: None,
        }));
        if ring {
            inferred.push(Knot {
                t: ONE,
                radius_mm: sections[0].radius,
                derivative: None,
            });
        }
    }
    let knots = o
        .radius_profile
        .as_deref()
        .or_else(|| (!inferred.is_empty()).then_some(inferred.as_slice()));
    let spans = if let Some(knots) = knots {
        if total <= ZERO {
            return Err(singular("variable profile requires a nonzero centreline"));
        }
        let spans = profile(o, knots, ring)?;
        let end = knots.last().unwrap();
        if o.lock_endpoints
            && (knots[0].radius_mm != sections[0].radius
                || end.radius_mm != sections[if ring { 0 } else { last }].radius)
        {
            return Err(conflict("profile contradicts locked endpoint radii"));
        }
        if ring
            && (knots[0].radius_mm != end.radius_mm
                || (o.continuity != "g0"
                    && (spans[0].at(ZERO).1 - spans.last().unwrap().at(ONE).1).abs()
                        > end.radius_mm * Q::ULP.sqrt()))
        {
            return Err(conflict(
                "closed profile must match radius and derivative across seam",
            ));
        }
        for triple in knots.windows(3) {
            let [a, k, c] = [&triple[0], &triple[1], &triple[2]];
            if (k.radius_mm > a.radius_mm && k.radius_mm > c.radius_mm)
                || (k.radius_mm < a.radius_mm && k.radius_mm < c.radius_mm)
            {
                let j = station.partition_point(|&x| x <= a.t * total);
                if j == station.len() || station[j] >= c.t * total {
                    return Err(Error::new(
                        "fillet_insufficient_samples",
                        "no station resolves radius extremum",
                    )
                    .details(json!({"t":k.t,"radius_mm":k.radius_mm})));
                }
            }
        }
        out.kind = "variable_fillet".into();
        Some(spans)
    } else {
        None
    };
    if g2 {
        out.kind = "curvature_blend".into();
    }
    if out.kind == "variable_radius" && spans.is_none() {
        out.kind = "constant_radius".into();
    }
    let constant = if o.radius_mode == "constant" && o.radius_mm.is_none() {
        let mut r = sections.iter().map(|s| s.radius).collect::<Vec<_>>();
        Some(*r.select_nth_unstable(last / 2).1)
    } else {
        o.radius_mm
    };
    let models = if constant.is_some() || spans.is_some() {
        Some(supports(g, b))
    } else {
        None
    };
    let mut rates = vec![ZERO; sections.len()];
    for (i, s) in sections.iter().enumerate() {
        let radius = if let Some(spans) = &spans {
            let t = station[i] / total;
            let index = spans.partition_point(|p| p.t <= t) - 1;
            let span = &spans[index];
            let (r, d) = span.at((t - span.t) / span.h);
            rates[i] = d / total;
            r
        } else {
            constant.unwrap_or(s.radius)
        };
        if radius <= ZERO {
            return Err(Error::new(
                "fillet_invalid_radius",
                "invalid station radius",
            ));
        }
        let model = models.as_ref().map_or([Support::default(); 2], |m| m[i]);
        let dst = &mut out.sections[i];
        if radius != s.radius {
            (dst.center, dst.normals) = offset(s, radius, model).map_err(|mut e| {
                let context = e.details.get_or_insert_with(|| Box::new(json!({})));
                context["station"] = json!(i);
                context["vertices"] = json!(s.ids);
                e
            })?;
            dst.radius = radius;
        }
    }
    let mut result = Vec::with_capacity(sections.len());
    for i in 0..=last {
        let lo = if ring && i == 0 {
            last
        } else {
            i.saturating_sub(1)
        };
        let hi = if ring && i == last {
            0
        } else {
            (i + 1).min(last)
        };
        let axis = sections[i].axis;
        let speed = if rates[i] == ZERO {
            ONE
        } else {
            let span = station[hi] - station[lo] + if hi < lo { total } else { ZERO };
            (out.sections[hi].center - out.sections[lo].center).dot(axis) / span
        };
        result.push(Arc::new(&mut out.sections[i], speed, rates[i])?);
    }
    if g2 {
        let loft = g2::Loft::new(g, out, Affine::IDENTITY, ring)?;
        for (i, (arc, profile)) in result.iter_mut().zip(loft.profiles).enumerate() {
            if let Some(tol) = o.radius_tolerance_mm {
                let peak = profile.peak();
                if peak > tol {
                    return Err(Error::new(
                        "fillet_curvature_conflict",
                        "G2 transition exceeds reference radius tolerance",
                    )
                    .details(
                        json!({"station":i,"max_radial_error_mm":peak,"radius_tolerance_mm":tol}),
                    ));
                }
            }
            arc.blend = Some(profile);
        }
    }
    Ok(result)
}

fn segment_limit(required: Q, limit: usize, section: usize) -> Error {
    Error::new(
        "fillet_precision_exceeded",
        "increase the segment budget or rebuild the section",
    )
    .details(
        json!({"station":section,"required_segments":required,"min_required_segments":required,
            "max_segments":limit,"stage":"sampling"}),
    )
}

fn segments(arcs: &[Arc], band: &Band, o: &Options, rebuild: bool) -> Result<usize> {
    let mut required = num(o.min_segments.unwrap_or(2)).max(TWO);
    let mut worst = 0;
    let limit = o
        .max_segments
        .unwrap_or(if rebuild { 4096 } else { SAMPLE_LIMIT });
    let mut total = 0;
    for (i, arc) in arcs.iter().enumerate() {
        let mut n = arc.required(o)?;
        if rebuild
            && i > 0
            && band.kind == "plane_plane"
            && o.radius_profile.is_none()
            && arc.blend.is_none()
            && (o.max_edge_mm.is_some() || o.max_aspect_ratio.is_some())
        {
            // A regular cylinder strip has two right triangles per cell.
            // Its longest edge is the diagonal, not the transverse chord.
            let d = arc.center.distance(arcs[i - 1].center);
            let mut chord = TWO * arc.radius;
            if let Some(edge) = o.max_edge_mm {
                if edge <= d {
                    return Err(precision(
                        "longitudinal station spacing leaves no room for the diagonal",
                    )
                    .details(json!({"station":i,"spacing_mm":d,"max_edge_mm":edge})));
                }
                chord = chord.min(((edge - d) * (edge + d)).sqrt());
            }
            if let Some(aspect) = o.max_aspect_ratio {
                if aspect < TWO {
                    return Err(precision("right-triangle strip requires aspect ratio >= 2"));
                }
                chord = chord.min(d * (aspect + (aspect * aspect - num(4)).sqrt()) * MID);
            }
            if chord < TWO * arc.radius {
                let step = TWO * (chord / (TWO * arc.radius)).asin();
                if step <= ZERO {
                    return Err(precision("unresolvable cylinder strip chord"));
                }
                n = n.max((arc.angle / step).ceil());
            }
        }
        if n > required {
            required = n;
            worst = i;
        }
        if !rebuild {
            let count = band.sections[i].ids.len() - 1;
            if num(count) < n.max(num(o.min_segments.unwrap_or(2))) {
                return Err(segment_limit(
                    n.max(num(o.min_segments.unwrap_or(2))),
                    count,
                    i,
                ));
            }
            if count > limit || o.segments.is_some_and(|v| v != count) {
                return Err(conflict("segment count change requires topology rebuild")
                    .details(json!({"station":i,"existing_segments":count,"segments":o.segments,"max_segments":limit})));
            }
            total += count + 1;
        }
    }
    if rebuild {
        let available = o.segments.unwrap_or(limit).min(limit);
        if required > num(available) {
            return Err(segment_limit(required, available, worst));
        }
        let n = o.segments.unwrap_or(required.int() as usize);
        if n > limit {
            return Err(segment_limit(num(n), limit, worst));
        }
        if n < SAMPLE_LIMIT && n < SAMPLE_LIMIT / arcs.len() {
            return Ok(n);
        }
    } else if total <= SAMPLE_LIMIT {
        return Ok(0);
    }
    Err(Error::new(
        "fillet_budget_exceeded",
        "fillet surface sample limit exceeded",
    )
    .details(
        json!({"max_samples":SAMPLE_LIMIT,"stations":arcs.len(),"required_segments":required}),
    ))
}

fn check_grid(rows: &[Vec<V3>], ring: bool, o: &Options) -> Result<()> {
    if o.max_edge_mm.is_none() && o.max_aspect_ratio.is_none() {
        return Ok(());
    }
    for i in 0..rows.len() - usize::from(!ring) {
        let (a, b) = (&rows[i], &rows[(i + 1) % rows.len()]);
        if a.len() != b.len() {
            // Non-aligned original rows are checked on their actual stored triangles.
            continue;
        }
        for j in 1..a.len() {
            let [p, q, r, s] = [a[j - 1], a[j], b[j], b[j - 1]];
            let faces = if p.distance_squared(r) <= q.distance_squared(s) {
                [[p, q, r], [p, r, s]]
            } else {
                [[p, q, s], [q, r, s]]
            };
            for tri in faces {
                let [x, y, z] = tri;
                let edge = x.distance(y).max(y.distance(z)).max(z.distance(x));
                let aspect = aspect_ratio(tri);
                if !edge.is_finite()
                    || !aspect.is_finite()
                    || o.max_edge_mm.is_some_and(|v| edge > v)
                    || o.max_aspect_ratio.is_some_and(|v| aspect > v)
                {
                    return Err(precision("section grid exceeds edge/aspect constraints; refine longitudinal stations")
                        .details(json!({"station":i,"column":j,"edge_mm":edge,"aspect_ratio":aspect,
                            "max_edge_mm":o.max_edge_mm,"max_aspect_ratio":o.max_aspect_ratio})));
                }
            }
        }
    }
    Ok(())
}

fn constrain(g: &Geometry, s: &Section, row: &mut [V3], o: &Options) -> Result<()> {
    let bound = o
        .max_displacement_mm
        .into_iter()
        .chain(o.budget.max_displacement_mm)
        .min();
    for (i, &id) in s.ids.iter().enumerate() {
        let locked = o.fixed_vertices.contains(&id);
        let j = if i == 0 {
            0
        } else if i + 1 == s.ids.len() {
            row.len() - 1
        } else if row.len() == s.ids.len() {
            i
        } else if locked {
            return Err(
                conflict("cannot remove a fixed interior vertex").details(json!({"vertex":id}))
            );
        } else {
            continue;
        };
        let d = row[j].distance(g.points[id]);
        if !d.is_finite() {
            return Err(precision("position exceeds fixed-point range"));
        }
        if locked {
            let tolerance = o.radius_tolerance_mm.unwrap_or(s.radius * Q::ULP.sqrt());
            if d > tolerance {
                return Err(conflict("fixed vertex conflicts with the target surface")
                    .details(json!({"vertex":id,"distance_mm":d,"tolerance_mm":tolerance})));
            }
            row[j] = g.points[id];
        } else if bound.is_some_and(|v| d > v) {
            return Err(Error::new(
                "fillet_displacement_exceeded",
                "section motion exceeds displacement bound",
            )
            .details(json!({"vertex":id,"displacement_mm":d,"max_displacement_mm":bound})));
        }
    }
    Ok(())
}

pub(super) fn generate(
    g: &Geometry,
    band: &Band,
    options: &Value,
    rebuild: bool,
) -> Result<(Band, Vec<Vec<V3>>)> {
    let o = Options::parse(options, rebuild)?;
    if band.sections.is_empty()
        || band
            .sections
            .iter()
            .any(|s| s.ids.len() < 2 || s.radius <= ZERO)
    {
        return Err(Error::new(
            "fillet_insufficient_samples",
            "missing ordered fillet contacts or healthy radius",
        ));
    }
    if band.sections.len() > SAMPLE_LIMIT / 3
        || band.sections.iter().map(|s| s.ids.len()).sum::<usize>() > SAMPLE_LIMIT
    {
        return Err(Error::new(
            "fillet_budget_exceeded",
            "too many sections for surface budget",
        ));
    }
    for &id in o.fixed_vertices.union(&o.feature_vertices) {
        if id >= g.points.len() || g.removed.contains(&id) {
            return Err(bad(format!("unknown protected vertex {id}")));
        }
    }
    let ring = closed(g, band);
    let mut out = band.clone();
    let mut rows = Vec::with_capacity(band.sections.len());
    if o.op == "remove_fillet" {
        let models = supports(g, band);
        out.kind = "sharp".into();
        for (s, model) in band.sections.iter().zip(models) {
            let (sharp, _) = offset(s, ZERO, model)?;
            let mut row = vec![g.points[s.ids[0]], sharp, g.points[*s.ids.last().unwrap()]];
            constrain(g, s, &mut row, &o)?;
            rows.push(row);
        }
    } else {
        let curves = arcs(g, band, &mut out, &o, ring)?;
        let width = segments(&curves, band, &o, rebuild)?;
        let mode = o.distribution.as_deref().unwrap_or(if rebuild {
            "uniform_angle"
        } else {
            "preserve_angle"
        });
        for (i, arc) in curves.iter().enumerate() {
            let s = &band.sections[i];
            let target = &out.sections[i];
            let n = if rebuild { width } else { s.ids.len() - 1 };
            let t = distribute(g, s, arc, n, mode, &o)?;
            let max_step = arc.step(&o)?;
            let mut row = Vec::with_capacity(n + 1);
            for (j, &u) in t.iter().enumerate() {
                let mut p = if j == 0 || j == n {
                    target.center + target.normals[usize::from(j == n)] * target.radius
                } else {
                    arc.point(u)
                };
                if band.kind == "plane_plane"
                    && o.radius_profile.is_none()
                    && arc.blend.is_none()
                    && !rebuild
                {
                    // Orthogonal projection onto a cylinder, not a sphere.
                    p += s.axis * (g.points[s.ids[j]] - s.center).dot(s.axis);
                }
                if !p.is_finite() {
                    return Err(precision("surface position outside fixed-point range"));
                }
                row.push(p);
                if j > 0 {
                    let delta = (u - t[j - 1]) * arc.angle;
                    // Subtracting two independently rounded parameters and
                    // multiplying by an angle < pi contributes <5 Q units.
                    if delta > max_step + num(5) * Q::ULP {
                        return Err(precision("nonuniform section exceeds sampling constraints; redistribute or subdivide")
                            .details(json!({"station":i,"column":j,"step_deg":delta.to_degrees(),
                                "max_step_deg":max_step.to_degrees(),"required_segments":(arc.angle/max_step).ceil()})));
                    }
                }
            }
            constrain(g, s, &mut row, &o)?;
            rows.push(row);
        }
    }
    if rebuild {
        check_grid(&rows, ring, &o)?;
    }
    if (o.radius_mm.is_some() || out.kind == "variable_fillet") && rows.len() > 1 {
        // A focal point of the swept ball lies between stations if the
        // oriented ruling reverses relative to the original centre rail.
        for i in 0..rows.len() - usize::from(!ring) {
            let j = (i + 1) % rows.len();
            let [a, b] = [&band.sections[i], &band.sections[j]];
            let travel = b.center - a.center;
            let [p, q] = [&rows[i], &rows[j]];
            let n = (p.len() - 1).max(q.len() - 1);
            let sample = |row: &[V3], k: usize| {
                let index = k * (row.len() - 1);
                let left = index / n;
                row[left].lerp(row[(left + 1).min(row.len() - 1)], num(index % n) / num(n))
            };
            for k in 0..=n {
                if (sample(q, k) - sample(p, k)).dot(travel) <= ZERO {
                    return Err(Error::new(
                        "fillet_radius_too_large",
                        "offset rulings collapse or reverse direction",
                    )
                    .details(json!({"station":i,"next_station":j,"column":k})));
                }
            }
        }
    }
    Ok((out, rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Quarter-cylinder with a 20 mm long rail, four 5 mm axial intervals,
    // and actual support strips on x=1 and y=1 extending 10 mm from contact.
    fn strip() -> (Geometry, Band) {
        let mut g = Geometry {
            indexed: true,
            removed: BTreeSet::new(),
            points: Vec::new(),
            faces: Vec::new(),
        };
        let mut b = Band {
            sections: Vec::new(),
            faces: BTreeSet::new(),
            supports: Default::default(),
            kind: "plane_plane".into(),
            confidence: ONE,
            ambiguity: Vec::new(),
        };
        for i in 0..=4 {
            let base = g.points.len();
            let center = V3::Z * num(i * 5);
            g.points.push(center + V3::X - V3::Y * num(10));
            for j in 0..=4 {
                g.points
                    .push(center + V3::X.rotate(V3::Z, num(j) * RIGHT / num(4)));
            }
            g.points.push(center + V3::Y - V3::X * num(10));
            b.sections.push(Section {
                center,
                normals: [V3::X, V3::Y],
                axis: V3::Z,
                radius: ONE,
                ids: (base + 1..=base + 5).collect(),
            });
            if i == 0 {
                continue;
            }
            for j in 0..6 {
                let v = base + j;
                let faces = match j {
                    0 => &mut b.supports[0],
                    5 => &mut b.supports[1],
                    _ => &mut b.faces,
                };
                faces.extend([g.faces.len(), g.faces.len() + 1]);
                g.faces.extend([[v - 7, v - 6, v], [v, v - 6, v + 1]]);
            }
        }
        (g, b)
    }

    #[test]
    fn fillet_projection_keeps_axial_position_and_fixed_vertices() {
        let (mut g, b) = strip();
        let id = b.sections[1].ids[2];
        g.points[id] += V3::new(ONE / num(8), ONE / num(8), MID);
        let (_, rows) = generate(&g, &b, &json!({"op":"repair_fillet"}), false).unwrap();
        let p = rows[1][2];
        assert_eq!(p.z, g.points[id].z);
        assert!((p.x * p.x + p.y * p.y - ONE).abs() < Q::ULP.sqrt());
        assert_eq!(
            generate(&g, &b, &json!({"fixed_vertices":[id]}), false)
                .err()
                .unwrap()
                .code,
            "fillet_radius_conflict"
        );
        assert_eq!(
            generate(&g, &b, &json!({"max_displacement_mm":0.01}), false)
                .err()
                .unwrap()
                .code,
            "fillet_displacement_exceeded"
        );
    }

    #[test]
    fn fillet_offset_sagitta_and_sharp_support_intersection() {
        let (g, b) = strip();
        let options = json!({"op":"replace_fillet","radius_mm":5,"chord_tolerance_mm":0.01});
        let (_, rows) = generate(&g, &b, &options, true).unwrap();
        let center = V3::new(num(-4), num(-4), ZERO);
        let row = &rows[0];
        assert_eq!(row.len(), 14);
        assert_eq!(row[0], V3::new(ONE, num(-4), ZERO));
        assert_eq!(row[13], V3::new(num(-4), ONE, ZERO));
        for pair in row.windows(2) {
            let chord_midpoint = (pair[0] + pair[1]) * MID;
            assert!(chord_midpoint.distance(center) >= num(5) - ONE / num(100));
        }
        let mut small = options;
        small["max_segments"] = json!(12);
        let e = generate(&g, &b, &small, true).err().unwrap();
        assert_eq!(e.code, "fillet_precision_exceeded");
        assert_eq!(
            scalar(&e.details.unwrap()["required_segments"]).unwrap(),
            num(13)
        );
        assert_eq!(
            generate(&g, &b, &json!({"radius_mm":11}), true)
                .err()
                .unwrap()
                .code,
            "fillet_radius_too_large"
        );
        let (_, rows) = generate(&g, &b, &json!({"op":"remove_fillet"}), true).unwrap();
        assert_eq!(rows[0], [V3::X, V3::X + V3::Y, V3::Y]);
    }

    #[test]
    fn fillet_segment_count_meets_minimal_chord_bound_across_scales() {
        let (_, b) = strip();
        for degrees in [30, 45, 60, 90, 120, 150] {
            let angle = num(degrees).to_radians();
            for radius in [ONE / num(10), ONE, num(5), num(20)] {
                let mut s = b.sections[0].clone();
                s.radius = radius;
                s.normals[1] = V3::X.rotate(V3::Z, angle);
                let arc = Arc::new(&mut s, ONE, ZERO).unwrap();
                let e = ONE / num(100);
                let n = arc
                    .required(&Options {
                        chord_tolerance_mm: Some(e),
                        ..Default::default()
                    })
                    .unwrap();
                // Independently measure distance from the circle centre to
                // the chord line by the area of its endpoint triangle.
                let sag = |count: Q| {
                    let a = V3::X * radius;
                    let b = a.rotate(V3::Z, angle / count);
                    radius - a.cross(b).length() / a.distance(b)
                };
                assert!(sag(n) <= e);
                assert!(n == ONE || sag(n - ONE) > e);
            }
        }
    }

    #[test]
    fn fillet_longitudinal_diagonal_and_curved_offset() {
        let (g, b) = strip();
        let (_, rows) = generate(&g, &b, &json!({"max_edge_mm":5.001}), true).unwrap();
        for j in 1..rows[0].len() {
            assert!(rows[1][j].distance(rows[0][j - 1]) <= num(5001) / num(1000));
        }
        // One support is a circle of radius 10 centred at (-9,0).
        // The rolling ball must touch that circle internally and y=1.
        let support = [
            Support {
                curvature: -ONE / num(10),
                ..Default::default()
            },
            Support::default(),
        ];
        let (center, n) = offset(&b.sections[0], TWO, support).unwrap();
        let origin = -V3::X * num(9);
        assert!((center.distance(origin) - num(8)).abs() < Q::ULP.sqrt());
        assert!(((center + n[0] * TWO).distance(origin) - num(10)).abs() < Q::ULP.sqrt());
        assert!((center.y + ONE).abs() < Q::ULP.sqrt());
        assert_eq!(
            offset(&b.sections[0], num(11), support).err().unwrap().code,
            "fillet_offset_singularity"
        );
    }
    #[test]
    fn fillet_variable_envelope_satisfies_ball_and_derivative() {
        let (g, b) = strip();
        let options = json!({"op":"variable_fillet","interpolation":"linear",
            "radius_profile":[{"t":0,"radius_mm":1},{"t":1,"radius_mm":3}]});
        let (_, rows) = generate(&g, &b, &options, false).unwrap();
        let velocity = V3::new(-ONE / num(10), -ONE / num(10), ONE);
        for (i, row) in rows.iter().enumerate() {
            let r = ONE + num(i) * MID;
            let center = V3::new(ONE - r, ONE - r, num(5 * i));
            assert_eq!(row[0].x, ONE);
            assert_eq!(row[4].y, ONE);
            assert_ne!(row[2].z, center.z);
            for &p in row {
                assert!(((p - center).length() - r).abs() < Q::ULP.sqrt());
                assert!(((p - center).dot(velocity) + r / num(10)).abs() < Q::ULP.sqrt());
            }
        }
    }

    #[test]
    fn fillet_profile_extrema_and_between_station_conflicts() {
        let (g, b) = strip();
        let profile = json!({"radius_profile":[{"t":0,"radius_mm":1},{"t":0.5,"radius_mm":3},
            {"t":1,"radius_mm":1}],"lock_endpoints":true});
        let (out, rows) = generate(&g, &b, &profile, false).unwrap();
        assert_eq!(out.sections[2].radius, num(3));
        assert_eq!(rows[2][2].z, num(10));
        assert!(out.sections[1].radius > ONE && out.sections[1].radius < num(3));
        let invalid = json!({"interpolation":"hermite","radius_profile":[
            {"t":0,"radius_mm":1,"derivative":-20},{"t":1,"radius_mm":1,"derivative":20}]});
        assert_eq!(
            generate(&g, &b, &invalid, false).err().unwrap().code,
            "fillet_invalid_radius"
        );
    }

    #[test]
    fn fillet_g2_is_not_a_constant_radius_arc() {
        let (g, b) = strip();
        let (_, rows) = generate(&g, &b, &json!({"continuity":"g2","segments":128}), true).unwrap();
        let row = &rows[0];
        // The support is x=1; displacement is third order, unlike the
        // second-order displacement of the circle with the same tangent.
        let x1 = ONE - row[1].x;
        let x2 = ONE - row[2].x;
        assert!(x1 > ZERO && x2 > num(7) * x1 && x2 < num(9) * x1);
        assert!((row[64].length() - ONE - PI * PI / num(128)).abs() < Q::ULP.sqrt());
        let request = json!({"continuity":"g2","radius_mode":"constant"});
        assert_eq!(
            generate(&g, &b, &request, true).err().unwrap().code,
            "fillet_curvature_conflict"
        );
    }

    #[test]
    fn fillet_weighted_spacing_retains_feature_angles() {
        let (mut g, b) = strip();
        let s = &b.sections[0];
        g.points[s.ids[1]] = V3::X.rotate(V3::Z, RIGHT / num(20));
        let options = json!({"distribution":"preserve_features","feature_vertices":[s.ids[2]],
            "weights":{"radius":1,"tangent":1,"curvature":1,"spacing":10,"displacement":1}});
        let (_, rows) = generate(&g, &b, &options, false).unwrap();
        assert!(rows[0][1].y > g.points[s.ids[1]].y);
        assert!(rows[0][2].distance(g.points[s.ids[2]]) < Q::ULP.sqrt());
    }
}
