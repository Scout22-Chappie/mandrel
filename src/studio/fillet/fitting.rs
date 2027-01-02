use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fit {
    method: Option<String>,
    centers_mm: Option<Vec<V3>>,
    weights: Option<Vec<Q>>,
    iterations: Option<usize>,
    convergence_mm: Option<Q>,
    outlier_mm: Option<Q>,
    joint_radius: Option<bool>,
}

fn singular() -> Error {
    Error::new(
        "fillet_insufficient_samples",
        "need independent, non-collinear radial samples",
    )
}

// Solve in the moving normal plane. Axial coordinates never enter the residual.
fn circle(p: &[V2]) -> Result<(V2, Q)> {
    let a = p[0];
    let b = p[p.len() / 2] - a;
    let c = p[p.len() - 1] - a;
    let det = TWO * b.perp_dot(c);
    if det == ZERO {
        return Err(singular());
    }
    let offset = (b.perp() * c.length_squared() - c.perp() * b.length_squared()) / det;
    if !offset.is_finite() || !offset.length().is_finite() {
        return Err(singular());
    }
    Ok((a + offset, offset.length()))
}

impl Fit {
    fn solve(
        &self,
        g: &Geometry,
        s: &Section,
        station: usize,
        radius: Option<Q>,
    ) -> Result<(V3, Q)> {
        let method = self.method.as_deref().unwrap_or("robust");
        let u = s.normals[0];
        let v = s.axis.cross(u).normalize();
        let plane = |x: V3| {
            let d = x - s.center;
            V2::new(d.dot(u), d.dot(v))
        };
        let p: Vec<_> = s.ids.iter().map(|&id| plane(g.points[id])).collect();
        if p.len() < 3 {
            return Err(singular());
        }
        let weights = self.weights.as_deref();
        if weights.is_some_and(|w| w.len() != p.len() || w.iter().any(|&x| x <= ZERO)) {
            return Err(bad(
                "fit.weights needs one positive weight per section sample",
            ));
        }
        let fixed = self.centers_mm.as_ref().map(|c| plane(c[station]));
        let mut center = fixed.unwrap_or(V2::ZERO);
        let mut r = radius.unwrap_or(s.radius);
        let limit = self.iterations.unwrap_or(32);
        let stop = self.convergence_mm.unwrap_or(ONE / num(1_000_000_000));
        let huber = self.outlier_mm.unwrap_or(s.radius / num(1000));
        if !(1..=64).contains(&limit) || stop <= ZERO || huber <= ZERO {
            return Err(bad(
                "fit requires 1..64 iterations and positive convergence_mm and outlier_mm",
            ));
        }
        let world = |c: V2| s.center + u * c.x + v * c.y;
        let a = p[0];
        let b = p[p.len() - 1];
        let mid = (a + b) * MID;
        let dir = (b - a).perp().try_normalize().ok_or_else(singular)?;
        match method {
            "three_point" => {
                let (c, rad) = circle(&p)?;
                if fixed.is_some_and(|x| x.distance(c) > stop)
                    || radius.is_some_and(|x| (x - rad).abs() > stop)
                {
                    return Err(Error::new(
                        "fillet_radius_conflict",
                        "three points conflict with fixed center or radius",
                    ));
                }
                return Ok((world(c), rad));
            }
            "tangents" => {
                // Offsetting both tangent planes by R displaces their intersection along the bisector.
                let [n, m] = s.normals;
                let d = ONE + n.dot(m);
                if d <= ZERO {
                    return Err(Error::new("fillet_offset_singularity", "opposed supports"));
                }
                let c = s.center + (n + m) * ((s.radius - r) / d);
                if fixed.is_some_and(|x| x.distance(plane(c)) > stop) {
                    return Err(Error::new(
                        "fillet_tangent_conflict",
                        "center violates support offsets",
                    ));
                }
                return Ok((c, r));
            }
            "endpoints" => {
                if let Some(c) = fixed {
                    let ra = c.distance(a);
                    if (ra - c.distance(b)).abs() > stop
                        || radius.is_some_and(|x| (x - ra).abs() > stop)
                    {
                        return Err(Error::new(
                            "fillet_radius_conflict",
                            "fixed endpoints conflict with center",
                        ));
                    }
                    return Ok((world(c), ra));
                }
                if radius.is_some() {
                    let h2 = r * r - a.distance_squared(mid);
                    if h2 < ZERO {
                        return Err(Error::new(
                            "fillet_radius_conflict",
                            "diameter shorter than endpoint chord",
                        ));
                    }
                    let h = if (-mid).dot(dir) < ZERO {
                        -h2.sqrt()
                    } else {
                        h2.sqrt()
                    };
                    return Ok((world(mid + dir * h), r));
                }
                center = mid + dir * (-mid).dot(dir);
                r = center.distance(a);
            }
            "robust" | "least_squares" => (),
            _ => return Err(bad("unknown circle fit method")),
        }
        if fixed.is_some() && radius.is_some() {
            return Ok((world(center), r));
        }
        for _ in 0..limit {
            let endpoints = method == "endpoints";
            let mut h = Matrix3::ZERO;
            let mut rhs = V3::ZERO;
            for (i, &point) in p.iter().enumerate() {
                let d = center - point;
                let length = d.length();
                if length <= ZERO {
                    return Err(singular());
                }
                let e = length - r;
                let w = weights.map_or(ONE, |w| w[i])
                    * if method == "robust" && e.abs() > huber {
                        huber / e.abs()
                    } else {
                        ONE
                    };
                let j = if endpoints {
                    V3::X * dir.dot(d / length - (center - a) / r)
                } else {
                    (if fixed.is_some() {
                        V2::ZERO
                    } else {
                        d / length
                    })
                    .extend(if radius.is_some() { ZERO } else { -ONE })
                };
                h += Matrix3(j.to_array().map(|x| j * (w * x)));
                rhs -= j * (e * w);
            }
            if fixed.is_some() {
                h.0[0] = V3::X;
                h.0[1] = V3::Y;
            }
            if endpoints {
                h.0[1] = V3::Y;
            }
            if endpoints || radius.is_some() {
                h.0[2] = V3::Z;
            }
            if h.determinant() == ZERO {
                return Err(singular());
            }
            let step = h.solve(rhs);
            if !step.is_finite() {
                return Err(singular());
            }
            if endpoints {
                center += dir * step.x;
                r = center.distance(a);
            } else {
                center += V2::new(step.x, step.y);
                r += step.z;
            }
            if r <= ZERO || !world(center).is_finite() {
                return Err(Error::new(
                    "fillet_invalid_radius",
                    "circle iteration left feasible range",
                ));
            }
            if step.abs().max_element() <= stop {
                return Ok((world(center), r));
            }
        }
        Err(Error::new(
            "fillet_non_convergence",
            "circle fit did not reach convergence_mm",
        )
        .details(json!({"station":station,"iterations":limit,"convergence_mm":stop})))
    }
}

pub(super) fn apply(g: &Geometry, b: &mut Band, command: &Value) -> Result<()> {
    let Some(spec) = command.get("fit") else {
        return Ok(());
    };
    let fit: Fit = serde_json::from_value(spec.clone()).map_err(bad)?;
    if fit
        .centers_mm
        .as_ref()
        .is_some_and(|c| c.len() != b.sections.len())
    {
        return Err(bad("fit.centers_mm requires one center per station"));
    }
    let mut r: Option<Q> = serde_json::from_value(command["radius_mm"].clone()).map_err(bad)?;
    if r.is_some_and(|x| x <= ZERO) {
        return Err(Error::new(
            "fillet_invalid_radius",
            "positive radius_mm required",
        ));
    }
    let solve = |radius| {
        b.sections
            .iter()
            .enumerate()
            .map(|(i, s)| fit.solve(g, s, i, radius))
            .collect::<Result<Vec<_>>>()
    };
    let mut values = solve(r)?;
    if fit.joint_radius == Some(true) && r.is_none() {
        let mut radii: Vec<_> = values.iter().map(|x| x.1).collect();
        radii.sort();
        r = Some(radii[radii.len() / 2]);
        values = solve(r)?;
    }
    for (s, (c, r)) in b.sections.iter_mut().zip(values) {
        s.center = c;
        s.radius = r;
    }
    Ok(())
}
