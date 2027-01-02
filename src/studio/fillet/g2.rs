//! A tensor Hermite loft, not a claim about curvature of linear triangles.
//! u goes across the strip, v is centre-rail chord length. At a contact the
//! continuation is an osculating circle in the station plane. Lofting these
//! support sections and the transition by the same linear operator preserves
//! their common 2-jet for *every* v, not only at the supplied mesh rows.
use super::*;

fn conflict(reason: &str, station: usize, side: usize) -> Error {
    Error::new("fillet_curvature_conflict", reason).details(json!({"station":station,"side":side}))
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub k: [Q; 2],
    pub angle: Q,
    r: Q,
}

impl Profile {
    fn scales(self) -> [Q; 2] {
        self.k.map(|k| ONE + self.r * k)
    }

    // Derivatives of r/R with respect to polar angle, not normalized u.
    // Signed normal curvature is (r''-r)/r² where r'=0. The endpoint
    // multipliers are independent, so either support may be concave.
    pub fn radial(self, u: Q) -> [Q; 3] {
        let [a, b] = self.scales();
        let c = a.lerp(b, u);
        let d = b - a;
        let w = u * (ONE - u);
        let z = ONE - TWO * u;
        [
            ONE + MID * self.angle.powi(2) * w * w * c,
            self.angle * w * (z * c + MID * w * d),
            (ONE - num(6) * w) * c + TWO * w * z * d,
        ]
    }

    pub fn peak(self) -> Q {
        // The sole interior maximum of u²(1-u)²(a+du), a,a+d>0.
        let [a, b] = self.scales();
        let d = b - a;
        let x = num(4) * a - num(3) * d;
        let root = (x * x + num(40) * a * d).sqrt();
        let u = if x < ZERO {
            (root - x) / (num(10) * d)
        } else {
            num(4) * a / (x + root)
        };
        self.r * (self.radial(u)[0] - ONE)
    }

    pub fn acceleration(self) -> Q {
        // |P''|²=(r-r'')²+4r'². w<=1/4, |wz|<=1/(6 sqrt(3)).
        let [a, b] = self.scales();
        let c = a.max(b);
        let d = (b - a).abs();
        let h = ONE / (num(3) * num(3).sqrt());
        let radial = (ONE + self.angle.powi(2) * c / num(32) + MID * c).max(c - ONE) + h * d;
        self.r * radial.hypot(self.angle * (h * c + d / num(16)))
    }

    fn section(self, s: &Section, u: Q) -> Jet {
        let [f, d, e] = self.radial(u);
        let n = if u == ZERO {
            s.normals[0]
        } else if u == ONE {
            s.normals[1]
        } else {
            s.normals[0].rotate(s.axis, u * self.angle)
        };
        let t = s.axis.cross(n);
        Jet {
            p: s.center + n * (self.r * f),
            d: (t * f + n * d) * (self.r * self.angle),
            dd: (n * (e - f) + t * (TWO * d)) * (self.r * self.angle.powi(2)),
        }
    }

    fn support(self, s: &Section, side: usize) -> Jet {
        let n = s.normals[side];
        let speed = self.r * self.angle;
        Jet {
            p: s.center + n * self.r,
            d: s.axis.cross(n) * speed,
            dd: n * (self.k[side] * speed * speed),
        }
    }
}

// Value, first and second derivative in the same parameter.
#[derive(Clone, Copy, Default)]
struct Jet {
    p: V3,
    d: V3,
    dd: V3,
}

// Quintic Hermite data with physical endpoint derivatives. Evaluate the
// polynomial and both derivatives by differentiated Horner recurrence.
fn hermite([a, b]: [Jet; 2], h: Q, t: Q) -> Jet {
    let c1 = a.d * h;
    let c2 = a.dd * (MID * h * h);
    let p = b.p - a.p - c1 - c2;
    let d = b.d * h - c1 - c2 * TWO;
    let e = b.dd * (h * h) - c2 * TWO;
    let c3 = p * num(10) - d * num(4) + e * MID;
    let c4 = d * num(7) - p * num(15) - e;
    let c5 = p * num(6) - d * num(3) + e * MID;
    let mut v = c5;
    let mut dv = V3::ZERO;
    let mut ddv = V3::ZERO;
    for c in [c4, c3, c2, c1, a.p] {
        ddv = ddv * t + dv * TWO;
        dv = dv * t + v;
        v = v * t + c;
    }
    Jet {
        p: v,
        d: dv / h,
        dd: ddv / (h * h),
    }
}

// Quadratic differences with true nonuniform spacing. End stencils use
// extrapolated derivatives, closed loops use the same wrapped stencil at
// both copies of the seam. Two stations define a linear secant.
struct Stencil {
    ids: [usize; 3],
    left: Q,
    right: Q,
    offset: Q,
}
impl Stencil {
    fn new(i: usize, sections: &[Section], ring: bool) -> Result<Self> {
        let n = sections.len();
        let j = if ring || n == 2 { i } else { i.clamp(1, n - 2) };
        let ids = if n == 2 {
            [0, 1, 1]
        } else {
            [(j + n - 1) % n, j, (j + 1) % n]
        };
        let [a, b, c] = ids.map(|k| sections[k].center);
        let left = b.distance(a);
        let right = if n == 2 { left } else { c.distance(b) };
        if left <= ZERO || right <= ZERO {
            return Err(conflict("unresolved Hermite knot spacing", i, 0));
        }
        let offset = if i == j {
            ZERO
        } else if i == 0 {
            -left
        } else {
            right
        };
        Ok(Self {
            ids,
            left,
            right,
            offset,
        })
    }
    fn diff(&self, [a, b, c]: [V3; 3]) -> [V3; 2] {
        let l = (b - a) / self.left;
        if self.ids[1] == self.ids[2] {
            return [l, V3::ZERO];
        }
        let r = (c - b) / self.right;
        let dd = (r - l) * (TWO / (self.left + self.right));
        [l + dd * (MID * self.left + self.offset), dd]
    }
}

// Fit in the actual cut plane. A diagonal of a support quad must not act
// as a second sample of a different station's curvature. Assign its tip
// to the incident cut with least axial error; coincide split rows by point.
fn fit(g: &Geometry, b: &Band, world: Affine, profiles: &mut [Profile], side: usize) -> Result<Q> {
    let point = |i| world.transform_point3(g.points[i]);
    let rail: BTreeMap<_, _> = b
        .sections
        .iter()
        .enumerate()
        .map(|(i, s)| (point(s.ids[side * (s.ids.len() - 1)]), i))
        .collect();
    let mut samples = BTreeMap::<V3, (Q, Q, usize)>::new();
    let parallel = b
        .sections
        .iter()
        .all(|s| s.normals[side].distance(b.sections[0].normals[side]) <= Q::ULP.sqrt());
    let tolerance = ONE / num(1000);
    for &f in &b.supports[side] {
        let tri = g.faces[f].map(point);
        for p in tri {
            if rail.contains_key(&p) {
                continue;
            }
            for q in tri {
                if let Some(&i) = rail.get(&q) {
                    let s = &b.sections[i];
                    let v = p - s.center - s.normals[side] * s.radius;
                    let score = (v.dot(s.axis).abs(), v.length_squared(), i);
                    samples
                        .entry(p)
                        .and_modify(|a| *a = (*a).min(score))
                        .or_insert(score);
                }
            }
        }
    }
    if samples.is_empty() {
        return Err(conflict("missing support section samples", 0, side));
    }
    // A fan sharing a single tip (e.g. a planar end cap on a closed rim)
    // does not have a separate off-rail row in each cut. Verify the plane
    // from the complete set of contacts and tips rather than labelling a
    // missing station flat. Do not flatten a resolved small curvature.
    if parallel {
        let normal = b.sections[0].normals[side];
        let origin = b.sections[0].center + normal * b.sections[0].radius;
        let flatness = samples
            .keys()
            .map(|p| (*p - origin).dot(normal).abs())
            .chain(
                b.sections
                    .iter()
                    .map(|s| (s.center - origin).dot(normal) + s.radius)
                    .map(Q::abs),
            )
            .max()
            .unwrap();
        if flatness <= Q::ULP.sqrt() {
            if !samples.iter().any(|(&p, &(_, _, i))| {
                let s = &b.sections[i];
                let d = (p - s.center).dot(s.axis.cross(normal));
                if side == 0 { d < ZERO } else { d > ZERO }
            }) {
                return Err(conflict("no outward support chord", 0, side));
            }
            return Ok(flatness);
        }
    }
    let mut count = vec![0usize; b.sections.len()];
    let mut worst = ZERO;
    for (&p, &(axial, _, i)) in &samples {
        let s = &b.sections[i];
        let n = s.normals[side];
        let v = p - s.center - n * s.radius;
        let x = v.dot(s.axis.cross(n)) * if side == 0 { -ONE } else { ONE };
        let y = v.dot(n);
        if x <= ZERO || (!parallel && axial > tolerance) {
            return Err(conflict("support sample is not on its outward station cut",i,side).details(json!({"station":i,"side":side,"axial_error_mm":axial,"reach_mm":x,"point_mm":p.to_array()})));
        }
        let k = TWO * y / (x * x + y * y);
        if !k.is_finite() || ONE + k * s.radius <= ZERO || (k * y) > ONE {
            return Err(conflict(
                "singular or folded support osculating arc",
                i,
                side,
            ));
        }
        let value = &mut profiles[i].k[side];
        count[i] += 1;
        *value += (k - *value) / num(count[i]);
    }
    // A plane or a translational cylinder may be represented by a single
    // cap triangle; require agreement of the whole rail before sharing k.
    let first = count.iter().position(|&n| n != 0).unwrap();
    let common = profiles[first].k[side];
    let spread = profiles
        .iter()
        .zip(&count)
        .filter(|&(_, &n)| n > 0)
        .map(|(pr, _)| (pr.k[side] - common).abs())
        .max()
        .unwrap();
    for (i, &n) in count.iter().enumerate() {
        if n != 0 {
            continue;
        }
        let s = &b.sections[i];
        let a = &b.sections[first];
        let straight = parallel
            && (s.center - a.center)
                .reject_from_normalized(a.axis)
                .length()
                <= tolerance
            && s.axis.distance(a.axis) <= Q::ULP.sqrt()
            && (s.radius - a.radius).abs() <= tolerance;
        if !straight || spread * s.radius > Q::ULP.sqrt() {
            return Err(conflict(
                "missing transverse evidence at support station",
                i,
                side,
            ));
        }
        profiles[i].k[side] = common;
    }
    for (&p, &(_, _, i)) in &samples {
        let s = &b.sections[i];
        let n = s.normals[side];
        let v = (p - s.center - n * s.radius).reject_from_normalized(s.axis);
        let k = profiles[i].k[side];
        // Rationalized distance, valid for signed circles and planes.
        let distance =
            (TWO * n.dot(v) - k * v.length_squared()).abs() / (ONE + (n - v * k).length());
        if !distance.is_finite() || distance > tolerance {
            return Err(conflict("inconsistent support section samples",i,side).details(json!({"station":i,"side":side,"point_mm":p.to_array(),"residual_mm":distance,"allowed_mm":tolerance})));
        }
        worst = worst.max(distance);
    }
    Ok(worst)
}

#[derive(Clone, Copy, Default)]
struct Flow {
    velocity: [Jet; 2],
    acceleration: [Jet; 2],
}

#[derive(Default)]
struct Evidence {
    fit: [Q; 2],
    transverse: [Q; 2],
    mixed: [Q; 2],
    along: [Q; 2],
    curvature: [[Q; 3]; 2],
    min_sine: Q,
    rail_error: Q,
}

pub(super) struct Loft {
    pub profiles: Vec<Profile>,
    flow: Vec<Flow>,
    evidence: Evidence,
    ring: bool,
}

impl Loft {
    pub fn new(g: &Geometry, b: &Band, world: Affine, ring: bool) -> Result<Self> {
        let sections = &b.sections;
        let n = sections.len();
        if n < 2 {
            return Err(conflict("G2 needs longitudinal support evidence", 0, 0));
        }
        let mut profiles = sections
            .iter()
            .map(|s| Profile {
                k: [ZERO; 2],
                angle: s.normals[0].angle_between(s.normals[1]),
                r: s.radius,
            })
            .collect::<Vec<_>>();
        let mut evidence = Evidence {
            min_sine: ONE,
            ..Default::default()
        };
        for (side, slot) in evidence.fit.iter_mut().enumerate() {
            *slot = fit(g, b, world, &mut profiles, side)?;
        }
        let mut flow = Vec::with_capacity(n);
        for (i, s) in sections.iter().enumerate() {
            let stencil = Stencil::new(i, sections, ring)?;
            let mut f = Flow::default();
            for side in 0..2 {
                let jets = stencil.ids.map(|j| profiles[j].support(&sections[j], side));
                let normal = s.normals[side];
                let dn = stencil.diff(stencil.ids.map(|j| sections[j].normals[side]))[0]
                    .reject_from_normalized(normal);
                let [v, a] = stencil.diff(jets.map(|j| j.p));
                let [duv, duvv] = stencil.diff(jets.map(|j| j.d));
                let [duuv, duuvv] = stencil.diff(jets.map(|j| j.dd));
                let contact = profiles[i].support(s, side);
                let tangent = v.reject_from_normalized(normal);
                // Differentiate N.S_u=N.S_v=0. The extra normal components
                // are essential on a twisting rail; scalar k alone cannot
                // supply these two entries of the second fundamental form.
                f.velocity[side] = Jet {
                    p: tangent,
                    d: duv.reject_from_normalized(normal) - normal * dn.dot(contact.d),
                    dd: duuv,
                };
                f.acceleration[side] = Jet {
                    p: a.reject_from_normalized(normal) - normal * dn.dot(tangent),
                    d: duvv,
                    dd: duuvv,
                };
                let blend = profiles[i].section(s, num(side));
                let u = blend.d.length();
                let v = tangent.length();
                let k = profiles[i].k[side];
                let mixed = dn.dot(contact.d) / (u * v);
                let long = dn.dot(tangent) / (v * v);
                let residuals = [
                    normal.dot(blend.dd) / (u * u) - k,
                    normal.dot(f.velocity[side].d) / (u * v) + mixed,
                    normal.dot(f.acceleration[side].p) / (v * v) + long,
                ];
                if residuals
                    .iter()
                    .any(|e| !e.is_finite() || e.abs() * s.radius > Q::ULP.sqrt())
                    || !normal.is_finite()
                    || normal.dot(tangent).abs() > v * Q::ULP.sqrt()
                    || normal.dot(blend.d).abs() > u * Q::ULP.sqrt()
                {
                    return Err(conflict(
                        "incompatible boundary tangent or curvature tensor",
                        i,
                        side,
                    ));
                }
                for (dst, x) in evidence.curvature[side].iter_mut().zip([k, mixed, long]) {
                    *dst = (*dst).max(x.abs());
                }
                evidence.transverse[side] = evidence.transverse[side].max(residuals[0].abs());
                evidence.mixed[side] = evidence.mixed[side].max(residuals[1].abs());
                evidence.along[side] = evidence.along[side].max(residuals[2].abs());
            }
            flow.push(f);
        }
        let mut result = Self {
            profiles,
            flow,
            evidence,
            ring,
        };
        result.validate(sections)?;
        Ok(result)
    }

    // At each end of the span, transpose the u jets into v jets. Evaluate
    // u polynomials only once per column. Support jets are assembled from
    // the fitted circle and physical Hermite constraints, not the blend.
    fn column(
        &self,
        sections: &[Section],
        i: usize,
        u: Q,
        support: Option<usize>,
    ) -> [[Jet; 3]; 2] {
        [i, (i + 1) % sections.len()].map(|l| {
            let f = &self.flow[l];
            let (p, d, a) = if let Some(side) = support {
                (
                    self.profiles[l].support(&sections[l], side),
                    f.velocity[side],
                    f.acceleration[side],
                )
            } else {
                (
                    self.profiles[l].section(&sections[l], u),
                    hermite(f.velocity, ONE, u),
                    hermite(f.acceleration, ONE, u),
                )
            };
            [
                Jet {
                    p: p.p,
                    d: d.p,
                    dd: a.p,
                },
                Jet {
                    p: p.d,
                    d: d.d,
                    dd: a.d,
                },
                Jet {
                    p: p.dd,
                    d: d.dd,
                    dd: a.dd,
                },
            ]
        })
    }

    // S, S_u, S_v, S_uu, S_uv, S_vv. A knot has the same physical velocity
    // and acceleration fields on both sides, including the periodic seam.
    fn evaluate(ends: &[[Jet; 3]; 2], h: Q, v: Q) -> [V3; 6] {
        let [s, t, r] = [0, 1, 2].map(|k| hermite([ends[0][k], ends[1][k]], h, v));
        [s.p, t.p, s.d, r.p, t.d, s.dd]
    }

    fn validate(&mut self, sections: &[Section]) -> Result<()> {
        // Regularity is sampled, not an interval proof of injectivity.
        let max_sine = MID.to_radians().sin();
        for i in 0..sections.len() - usize::from(!self.ring) {
            let j = (i + 1) % sections.len();
            let travel = sections[j].center - sections[i].center;
            let h = travel.length();
            for side in 0..2 {
                // An independently observed contact chord must agree with
                // the mean endpoint tangent plane. Do not project away
                // incompatible rail data and report an exact G2 result.
                let [a, b] = [i, j].map(|l| self.profiles[l].support(&sections[l], side).p);
                let chord = b - a;
                let n = sections[i].normals[side] + sections[j].normals[side];
                let sine = chord.dot(n).abs() / (chord.length() * n.length());
                if !sine.is_finite() || sine > max_sine {
                    return Err(conflict("contact chord inconsistent with support normals",i,side)
                        .details(json!({"station":i,"next_station":j,"side":side,"normal_sine":sine.is_finite().then_some(sine),"allowed_sine":max_sine})));
                }
                self.evidence.rail_error = self.evidence.rail_error.max(sine);
            }
            for k in 0..=4 {
                let u = num(k) / num(4);
                let column = self.column(sections, i, u, None);
                let boundary =
                    (k == 0 || k == 4).then(|| (k / 4, self.column(sections, i, u, Some(k / 4))));
                for l in 0..=4 {
                    let v = num(l) / num(4);
                    let [p, du, dv, duu, duv, dvv] = Self::evaluate(&column, h, v);
                    let jac = du.cross(dv);
                    let sine = jac.length() / (du.length() * dv.length());
                    if !sine.is_finite()
                        || sine <= Q::ULP.sqrt()
                        || dv.dot(travel) <= ZERO
                        || ![p, duu, duv, dvv].iter().all(|x| x.is_finite())
                    {
                        return Err(Error::new(
                            "fillet_curvature_conflict",
                            "singular or reversed G2 loft",
                        )
                        .details(json!({"station":i,"next_station":j,"u":u,"v":v})));
                    }
                    self.evidence.min_sine = self.evidence.min_sine.min(sine);
                    if let Some((side, support)) = &boundary {
                        let [q, x, y, xx, xy, yy] = Self::evaluate(support, h, v);
                        let n = jac.normalize();
                        let m = x.cross(y).normalize();
                        let form = |n: V3, x: V3, y: V3, xx: V3, xy: V3, yy: V3| {
                            [
                                n.dot(xx) / x.length_squared(),
                                n.dot(xy) / (x.length() * y.length()),
                                n.dot(yy) / y.length_squared(),
                            ]
                        };
                        let a = form(n, du, dv, duu, duv, dvv);
                        let b = form(m, x, y, xx, xy, yy);
                        let errors = [0, 1, 2].map(|l| (a[l] - b[l]).abs());
                        if p.distance(q) > Q::ULP.sqrt()
                            || n.distance(m) > Q::ULP.sqrt()
                            || errors
                                .iter()
                                .any(|e| !e.is_finite() || *e * sections[i].radius > Q::ULP.sqrt())
                        {
                            return Err(conflict("support loft second-form mismatch", i, *side));
                        }
                        let e = &mut self.evidence;
                        e.transverse[*side] = e.transverse[*side].max(errors[0]);
                        e.mixed[*side] = e.mixed[*side].max(errors[1]);
                        e.along[*side] = e.along[*side].max(errors[2]);
                    }
                }
            }
        }
        Ok(())
    }

    pub fn normal(&self, i: usize, s: &Section, p: V3) -> V3 {
        let u = s.normals[0].angle_between((p - s.center).reject_from_normalized(s.axis))
            / self.profiles[i].angle;
        let du = self.profiles[i].section(s, u).d;
        let dv = hermite(self.flow[i].velocity, ONE, u).p;
        du.cross(dv).normalize()
    }

    pub fn jump(&self, side: usize) -> Q {
        let e = &self.evidence;
        e.transverse[side].max(e.mixed[side]).max(e.along[side])
    }
    pub fn report(&self) -> Value {
        let e = &self.evidence;
        json!({"support_fit_max_error_mm":e.fit[0].max(e.fit[1]),"support_fit_by_side_mm":e.fit,
        "transverse_jump_per_mm":e.transverse,"mixed_jump_per_mm":e.mixed,"longitudinal_jump_per_mm":e.along,
        "max_abs_normal_form_per_mm":e.curvature,"normal_form_order":["uu","uv","vv"],
        "longitudinal":"quintic_hermite_c2","periodic":self.ring,"regularity_grid_per_span":[5,5],"minimum_sampled_parameter_sine":e.min_sine,
        "max_rail_secant_normal_sine":e.rail_error,
        "reference":"fitted_osculating_support_lofts_not_triangle_or_source_cad_curvature"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip(twist: Q, ring: bool) -> (Geometry, Band) {
        let mut g = Geometry {
            indexed: true,
            points: vec![],
            faces: vec![],
            removed: BTreeSet::new(),
        };
        let mut b = Band {
            kind: "freeform".into(),
            sections: vec![],
            faces: BTreeSet::new(),
            supports: Default::default(),
            confidence: ONE,
            ambiguity: vec![],
        };
        let count = if ring { 8 } else { 5 };
        for i in 0..count {
            let z = num([0, 1, 2, 3, 5, 6, 7, 8][i]) / num(10);
            let n = if ring {
                V3::X.rotate(-V3::Z, TAU * num(i) / num(count))
            } else {
                V3::X.rotate(V3::Z, twist * z)
            };
            let center = if ring { n * num(6) } else { V3::Z * z };
            let end = if ring { V3::Z } else { V3::Z.cross(n) };
            let axis = n.cross(end);
            let base = g.points.len();
            // Two independently prescribed circles in each cut: R=5,
            // centre P0+5n, and R=2.5, centre P1-2.5end. Their support
            // chords have (run,rise) (3,1) and (2,-1) respectively.
            g.points.push(if ring {
                center + n - end
            } else {
                center + n * TWO - end * num(3)
            });
            for j in 0..=4 {
                g.points
                    .push(center + n.rotate(axis, RIGHT * num(j) / num(4)));
            }
            g.points.push(if ring {
                center + end - n
            } else {
                center - n * TWO
            });
            b.sections.push(Section {
                ids: (base + 1..=base + 5).collect(),
                center,
                axis,
                radius: ONE,
                normals: [n, end],
            });
        }
        for i in 0..count - usize::from(!ring) {
            for j in 0..6 {
                let a = i * 7 + j;
                let c = ((i + 1) % count) * 7 + j;
                let set = match j {
                    0 => &mut b.supports[0],
                    5 => &mut b.supports[1],
                    _ => &mut b.faces,
                };
                set.extend([g.faces.len(), g.faces.len() + 1]);
                g.faces.extend([[a, a + 1, c], [c, a + 1, c + 1]]);
            }
        }
        (g, b)
    }

    #[test]
    fn fillet_g2_matches_both_signed_cylinders_without_using_reported_curvature() {
        let (g, b) = strip(ZERO, false);
        let (_, rows) =
            surface::generate(&g, &b, &json!({"continuity":"g2","segments":256}), true).unwrap();
        for (j, n, k) in [(0, V3::X, ONE / num(5)), (256, V3::Y, -TWO / num(5))] {
            let row = &rows[0];
            let secant = |step: usize| {
                let i = if j == 0 { step } else { j - step };
                let d = row[i] - row[j];
                TWO * n.dot(d) / d.length_squared()
            };
            // Eliminate the first-order one-sided curvature bias.
            let measured = TWO * secant(1) - secant(2);
            assert!((measured - k).abs() < ONE / num(1000), "{measured} vs {k}");
        }
        let peak = rows[0].iter().map(|p| p.length() - ONE).max().unwrap();
        let midpoint = rows[0][128].length() - ONE;
        assert!(peak > midpoint);
        let options = json!({"continuity":"g2","radius_tolerance_mm":(peak+midpoint)*MID});
        assert_eq!(
            surface::generate(&g, &b, &options, true)
                .err()
                .unwrap()
                .code,
            "fillet_curvature_conflict"
        );
    }

    #[test]
    fn fillet_g2_twisted_support_jet_and_nonuniform_loft() {
        let omega = ONE / num(10);
        let (mut g, b) = strip(omega, false);
        let (target, rows) = surface::generate(
            &g,
            &b,
            &json!({"continuity":"g2","distribution":"uniform_angle","chord_tolerance_mm":1}),
            false,
        )
        .unwrap();
        for (s, row) in target.sections.iter().zip(rows) {
            for (&v, p) in s.ids.iter().zip(row) {
                g.points[v] = p;
            }
        }
        let report = diagnostics::measure(&g, &target).unwrap();
        assert!(scalar(&report["continuity"]["g2_error_per_mm"]).unwrap() < Q::ULP.sqrt());
        assert!(scalar(&report["profile_max_error_mm"]).unwrap() < Q::ULP.sqrt());
        let loft = Loft::new(&g, &target, Affine::IDENTITY, false).unwrap();
        let sections = &target.sections;
        let eval = |i: usize, u: Q, v: Q| {
            let column = loft.column(sections, i, u, None);
            Loft::evaluate(
                &column,
                sections[i + 1].center.distance(sections[i].center),
                v,
            )
        };
        // P(z)=zZ+rot(omega*z)X. N.P_uz=-omega*theta, N.P_zz=-omega².
        let [p, du, dv, duu, duv, dvv] = eval(2, ZERO, ZERO);
        let n = V3::X.rotate(V3::Z, omega / num(5));
        let tolerance = ONE / num(100000);
        assert!((n.dot(duu) / du.length_squared() - ONE / num(5)).abs() < tolerance);
        assert!((n.dot(duv) / RIGHT + omega).abs() < tolerance);
        assert!((n.dot(dvv) + omega * omega).abs() < tolerance);
        assert!(n.distance(du.cross(dv).normalize()) < tolerance);
        assert!(loft.normal(2, &sections[2], p).distance(n) < tolerance);
        for u in [ZERO, ONE / num(3), ONE] {
            // Unequal 0.1 and 0.2 mm spans must use physical derivatives.
            for (l, r) in eval(2, u, ONE).into_iter().zip(eval(3, u, ZERO)) {
                assert!(l.distance(r) < Q::ULP.sqrt());
            }
        }
        let [position, u, v, ..] = eval(2, MID, ZERO);
        let normal = loft.normal(2, &sections[2], position);
        assert!(normal.distance(u.cross(v).normalize()) < tolerance);
        assert!(normal.z.abs() > ONE / num(10000));
        let regular = normals::joint_targets(&g, &target, false).unwrap();
        let reflected = normals::joint_targets(&g, &target, true).unwrap();
        let id = sections[2].ids[2];
        assert!(regular[&id].distance(normal) < tolerance);
        assert!(reflected[&id].distance(-normal) < tolerance);
    }

    #[test]
    fn fillet_g2_curved_support_studio() {
        let (g, _) = strip(ZERO, false);
        let mut builder = blockout::Builder::new(None, crate::storage::Encoding::Mgb).unwrap();
        let key = builder.add("curved_supports", &g.points, &g.faces).unwrap();
        let mut session = Session::default();
        let rev = Arc::make_mut(&mut session.current);
        rev.source = Some(Arc::new(builder.finish().unwrap()));
        rev.region = Some(
            g.select(key, (0..g.points.len()).collect(), vec![], false)
                .unwrap(),
        );
        let result=session.run(json!([
            {"op":"detect_fillet","scope":"selection"},
            {"op":"repair_fillet","fillet_id":{"$step":0,"pointer":"/fillets/0/fillet_id"},"continuity":"g2","max_displacement_mm":1}
        ])).unwrap();
        assert_eq!(result["results"][1]["committed"], true);
        let out = geometry(&session.current, key).unwrap();
        for k in 0..5 {
            let i = 7 * k;
            for v in [i, i + 1, i + 5, i + 6] {
                assert!(out.points[v].distance(g.points[v]) < ONE / num(100000));
            }
            let d = out.points[i + 3].truncate().length() - ONE;
            // r(pi/4)-1 = (pi/2)^2 * (1.2 + 0.6)/64.
            assert!((d - RIGHT * RIGHT * num(9) / num(320)).abs() < ONE / num(100000));
        }
    }

    #[test]
    fn fillet_g2_periodic_seam_keeps_all_derivatives() {
        let (g, b) = strip(ZERO, true);
        assert!(surface::closed(&g, &b));
        let loft = Loft::new(&g, &b, Affine::IDENTITY, true).unwrap();
        let evaluate = |i: usize, t: Q| {
            let h = b.sections[i]
                .center
                .distance(b.sections[(i + 1) % 8].center);
            Loft::evaluate(&loft.column(&b.sections, i, MID, None), h, t)
        };
        for (l, r) in evaluate(7, ONE).into_iter().zip(evaluate(0, ZERO)) {
            assert!(l.distance(r) < Q::ULP.sqrt());
        }
        let c = loft.column(&b.sections, 0, ZERO, None);
        let [_, _, v, _, _, vv] = Loft::evaluate(
            &c,
            b.sections[0].center.distance(b.sections[1].center),
            ZERO,
        );
        assert!((V3::X.dot(vv) / v.length_squared() + ONE / num(7)).abs() < Q::ULP.sqrt());
    }

    #[test]
    fn fillet_g2_rejects_missing_inconsistent_and_singular_supports() {
        let (mut g, mut b) = strip(ZERO, false);
        let reject = |g: &Geometry, b: &Band| {
            let err = surface::generate(g, b, &json!({"continuity":"g2"}), true)
                .err()
                .unwrap();
            assert_eq!(err.code, "fillet_curvature_conflict");
        };
        let saved = g.points[0];
        g.points[0] = -V3::Y;
        reject(&g, &b); // unit circle about the fillet centre
        g.points[0] = saved;
        b.supports[0].insert(g.faces.len());
        g.faces.push([1, 8, g.points.len()]);
        g.points.push(V3::X - V3::Y);
        reject(&g, &b); // same contact, second chord contradicts R=5
        b.supports[0].clear();
        reject(&g, &b);
    }
}
