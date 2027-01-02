//! World-mm measurements. Coincident rows share a geometric fan, never an attribute row.
use super::*;

fn finite(x: Q, stage: &str, index: usize) -> Result<Q> {
    if !x.is_finite() {
        return Err(
            Error::new("fillet_precision_exceeded", "measurement exceeds Q127.128")
                .details(json!({"stage":stage,"index":index})),
        );
    }
    Ok(x)
}

#[derive(Clone, Copy)]
struct Corner {
    face: usize,
    from: usize,
    to: usize,
    normal: V3,
    area: Q,
}

struct Fan {
    normal: Option<V3>,
    area: Q,
    boundary: bool,
    manifold: bool,
    dihedral: Option<Q>,
    k: Option<[Q; 2]>,
    directions: Option<[V3; 2]>,
    neighbors: BTreeSet<usize>,
}

// Integrate the signed hinge angle over half of each incident edge, then
// diagonalize the resulting normal-cycle tensor in the vertex tangent plane.
// Missing hinges on an open boundary are not interpreted as flat neighbors.
fn fan(g: &Geometry, vertex: usize, corners: &[Corner]) -> Result<Fan> {
    let p = g.points[vertex];
    let mut links = BTreeMap::new();
    let mut incoming = BTreeMap::new();
    let mut neighbors = BTreeSet::new();
    let mut weighted = V3::ZERO;
    let mut area = ZERO;
    let mut manifold = !corners.is_empty();
    for c in corners {
        manifold &= links.insert(c.from, c).is_none();
        manifold &= incoming.insert(c.to, c).is_none();
        neighbors.extend([c.from, c.to]);
        let angle = (g.points[c.from] - p).angle_between(g.points[c.to] - p);
        weighted += c.normal * finite(angle, "corner_angle", c.face)?;
        area += c.area;
    }
    finite(area, "dual_area", vertex)?;
    let start = links.keys().find(|i| !incoming.contains_key(*i)).copied();
    let boundary = start.is_some();
    if manifold {
        let first = start.unwrap_or(corners[0].from);
        let mut next = first;
        let mut visited = 0;
        while let Some(c) = links.get(&next) {
            visited += 1;
            next = c.to;
            if next == first {
                break;
            }
        }
        manifold = visited == corners.len();
    }
    let mut result = Fan {
        normal: manifold.then(|| weighted.try_normalize()).flatten(),
        area,
        boundary,
        manifold,
        dihedral: None,
        k: None,
        directions: None,
        neighbors,
    };
    let Some(n) = result.normal else {
        return Ok(result);
    };
    let x = n.any_orthonormal_vector();
    let y = n.cross(x);
    let (mut xx, mut xy, mut yy) = (ZERO, ZERO, ZERO);
    for c in corners {
        let Some(other) = incoming.get(&c.from) else {
            continue;
        };
        let e = g.points[c.from] - p;
        let length = finite(e.length(), "hinge_length", c.face)?;
        let axis = e / length;
        let angle = axis
            .dot(c.normal.cross(other.normal))
            .atan2(c.normal.dot(other.normal));
        finite(angle, "dihedral", c.face)?;
        result.dihedral = result.dihedral.max(Some(angle.abs()));
        if angle == ZERO {
            continue;
        }
        let Some(d) = n.cross(axis).try_normalize() else {
            return Ok(result);
        };
        let u = x.dot(d);
        let v = y.dot(d);
        let w = angle * (length * MID / area);
        xx += w * u * u;
        xy += w * u * v;
        yy += w * v * v;
    }
    if result.dihedral.is_some() {
        let mean = (xx + yy) * MID;
        let split = ((xx - yy) * MID).hypot(xy);
        result.k = Some([
            finite(mean + split, "principal_max", vertex)?,
            finite(mean - split, "principal_min", vertex)?,
        ]);
        if split > ZERO {
            let (s, c) = ((TWO * xy).atan2(xx - yy) * MID).sin_cos();
            let d = x * c + y * s;
            result.directions = Some([d, n.cross(d)]);
        }
    }
    Ok(result)
}

// A mirrored node changes the sign of the winding. Trace both rays, retaining
// only first hits on opposing faces. An open patch may have no such chord.
fn wall(g: &Geometry, tree: &crate::contact::Solid, p: V3, n: V3) -> Option<(Q, usize)> {
    let mut best = None;
    for dir in [-n, n] {
        let mut first = None;
        tree.layers(p, dir, |face, weights| {
            let tri = g.faces[face].map(|i| g.points[i]);
            if tri.contains(&p) {
                return;
            }
            let hit = tri
                .into_iter()
                .zip(weights)
                .map(|(q, w)| (q - p) * w)
                .sum::<V3>();
            let t = hit.dot(dir);
            if t > ZERO && first.is_none_or(|pair| (t, face) < pair) {
                first = Some((t, face));
            }
        });
        if let Some((t, f)) = first
            && normal(&g.points, g.faces[f]).dot(n) < ZERO
            && best.is_none_or(|pair| (t, f) < pair)
        {
            best = Some((t, f));
        }
    }
    best
}

pub(super) fn curvature(g: &Geometry, ids: &BTreeSet<usize>) -> Result<Value> {
    if let Some(i) = ids
        .iter()
        .find(|&&i| i >= g.points.len() || g.removed.contains(&i))
    {
        return Err(
            Error::new("fillet_topology_invalid", "invalid curvature sample")
                .details(json!({"stage":"curvature","vertex":i})),
        );
    }
    let mut positions = BTreeMap::new();
    let mut canonical = Vec::with_capacity(g.points.len());
    let mut selected = vec![false; g.points.len()];
    let mut samples = Vec::new();
    for (i, &p) in g.points.iter().enumerate() {
        if g.removed.contains(&i) {
            canonical.push(i);
            continue;
        }
        let v = *positions.entry(p).or_insert(i);
        canonical.push(v);
        if ids.is_empty() || ids.contains(&i) {
            selected[v] = true;
            samples.push(i);
        }
    }
    drop(positions);
    if samples.is_empty() {
        return Err(Error::new(
            "fillet_insufficient_samples",
            "empty curvature selection",
        ));
    }
    // Complete one-ring fans for the selected rows and their immediate
    // neighbors. This keeps derivatives independent of the selection boundary.
    let mut halo = selected.clone();
    if !ids.is_empty() {
        for f in &g.faces {
            let tri = f.map(|i| canonical[i]);
            if tri.iter().any(|&v| selected[v]) {
                for v in tri {
                    halo[v] = true;
                }
            }
        }
    }
    let mut corners = BTreeMap::<usize, Vec<Corner>>::new();
    let mut degenerate = Vec::new();
    let mut valid = vec![false; g.faces.len()];
    for (face, &f) in g.faces.iter().enumerate() {
        let tri = f.map(|i| canonical[i]);
        let raw = normal(&g.points, f);
        let twice = finite(raw.length(), "face_area", face)?;
        if twice == ZERO {
            if tri.iter().any(|&v| selected[v]) {
                degenerate.push(face);
            }
            continue;
        }
        valid[face] = true;
        if !tri.iter().any(|&v| halo[v]) {
            continue;
        }
        let unit = raw / twice;
        for k in 0..3 {
            let v = tri[k];
            if halo[v] {
                corners.entry(v).or_default().push(Corner {
                    face,
                    from: tri[(k + 1) % 3],
                    to: tri[(k + 2) % 3],
                    normal: unit,
                    area: twice / num(6),
                });
            }
        }
    }
    let mut fans = BTreeMap::new();
    for (&v, ring) in &corners {
        fans.insert(v, fan(g, v, ring)?);
    }
    let tree = valid.iter().any(|&ok| ok).then(|| {
        crate::contact::Solid::indexed(
            &g.points,
            g.faces
                .iter()
                .copied()
                .enumerate()
                .filter(|(i, _)| valid[*i]),
            ONE,
        )
    });
    let mut rows = Vec::with_capacity(samples.len());
    let mut shortest = None;
    let mut resolved = 0;
    let mut variation = None;
    let mut max_dihedral = None;
    let mut peak = None;
    for vertex in samples {
        let v = canonical[vertex];
        let Some(a) = fans.get(&v) else {
            rows.push(json!({"vertex":vertex,"representative":v,"status":"isolated"}));
            continue;
        };
        let mut gradient = None;
        if let Some(k) = a.k {
            peak = peak.max(Some(k[0].abs().max(k[1].abs())));
            for &j in &a.neighbors {
                if let Some(l) = fans[&j].k {
                    let change = (k[0] - l[0]).abs().max((k[1] - l[1]).abs());
                    let rate = change / g.points[v].distance(g.points[j]);
                    gradient = gradient.max(Some(finite(rate, "curvature_gradient", v)?));
                }
            }
        }
        variation = variation.max(gradient);
        max_dihedral = max_dihedral.max(a.dihedral);
        let chord = a
            .normal
            .and_then(|n| wall(g, tree.as_ref()?, g.points[v], n));
        if let Some((d, f)) = chord {
            resolved += 1;
            if shortest.is_none_or(|s| (d, vertex, f) < s) {
                shortest = Some((d, vertex, f));
            }
        }
        let gaussian = a.k.map(|[u, w]| finite(u * w, "gaussian", v)).transpose()?;
        let density = finite(ONE / a.area, "sampling_density", v)?;
        let status = if !a.manifold {
            "nonmanifold_or_inconsistent_winding"
        } else if a.k.is_none() {
            "insufficient_hinges"
        } else if a.boundary {
            "one_sided"
        } else {
            "interior"
        };
        rows.push(json!({
            "vertex":vertex,"representative":v,"status":status,"normal":a.normal,
            "neighbors":a.neighbors,"incident_faces":corners[&v].iter().map(|c|c.face).collect::<Vec<_>>(),
            "dual_area_mm2":a.area,"density_per_mm2":density,
            "max_dihedral_deg":a.dihedral.map(Q::to_degrees),
            "principal_per_mm":a.k,"principal_directions":a.directions,
            "mean_per_mm":a.k.map(|[u,w]| (u + w) * MID),"gaussian_per_mm2":gaussian,
            "curvature_gradient_per_mm2":gradient,"thickness_mm":chord.map(|p|p.0),
            "opposite_face":chord.map(|p|p.1)
        }));
    }
    let mut report = json!({
        "method":"signed_dihedral_tensor_barycentric_area","normal_weight":"corner_angle",
        "winding":"world_triangle_order","max_abs_principal_per_mm":peak,
        "max_curvature_gradient_per_mm2":variation,"max_dihedral_deg":max_dihedral.map(Q::to_degrees),
        "degenerate_faces":degenerate,
        "wall":{"method":"bidirectional_vertex_normal_first_opposing_face",
                "continuous_minimum_certified":false,"minimum_mm":shortest.map(|p|p.0),
                "vertex":shortest.map(|p|p.1),"opposite_face":shortest.map(|p|p.2),
                "samples":rows.len(),"resolved":resolved}
    });
    report["vertices"] = Value::Array(rows);
    Ok(report)
}

fn mesh_metrics(g: &Geometry, band: &Band) -> Result<Value> {
    let mut area = ZERO;
    let mut longest = ZERO;
    let mut worst = None;
    let mut degenerate = Vec::new();
    for &i in &band.faces {
        let [a, b, c] = g.faces[i].map(|v| g.points[v]);
        let twice = finite((b - a).cross(c - a).length(), "band_area", i)?;
        area += twice * MID;
        let edge = a
            .distance_squared(b)
            .max(b.distance_squared(c))
            .max(a.distance_squared(c));
        longest = longest.max(edge);
        if twice == ZERO {
            degenerate.push(i);
        } else {
            worst = worst.max(Some((finite(edge / twice, "aspect", i)?, i)));
        }
    }
    Ok(json!({
        "area_mm2":finite(area,"band_area",0)?,"faces":band.faces.len(),
        "degenerate_faces":degenerate,"max_edge_mm":longest.sqrt(),
        "max_aspect_ratio":worst.map(|p|p.0),"max_aspect_face":worst.map(|p|p.1)
    }))
}

// Shortest distance from the origin to a finite chord, not just its midpoint.
// Together with endpoint extrema this gives the actual maximum radial error
// of the entire straight segment, even with uneven or damaged samples.
fn chord_radius(a: V3, b: V3) -> Q {
    let d = b - a;
    let l2 = d.length_squared();
    if l2 == ZERO {
        return a.length();
    }
    let t = (-a.dot(d) / l2).clamp(ZERO, ONE);
    (a + d * t).length()
}

fn endpoint_curvature(g: &Geometry, s: &Section, end: usize) -> Option<Q> {
    if s.ids.len() < 3 {
        return None;
    }
    let i = if end == 0 { 0 } else { s.ids.len() - 3 };
    let [a, b, c] = [i, i + 1, i + 2].map(|j| g.points[s.ids[j]]);
    let chord = |e: V3| e - s.axis * e.dot(s.axis);
    let (u, v) = (chord(b - a), chord(c - b));
    let length = (u + v).length();
    if length == ZERO {
        return None;
    }
    Some(TWO * s.axis.dot(u.try_normalize()?.cross(v.try_normalize()?)) / length)
}

// Compare the measured endpoints with the actual support tessellation as well
// as the design contacts. A split attribute row at exactly the same position
// belongs to the same geometric contact. Never infer G2 from a smooth normal.
fn joins(g: &Geometry, band: &Band, loft: Option<&g2::Loft>) -> Result<Value> {
    let kinds = detection::support_kinds(g, band);
    let mut sides = Vec::new();
    let mut g2 = None;
    for (side, faces) in band.supports.iter().enumerate() {
        let mut normals = BTreeMap::<V3, Vec<V3>>::new();
        let mut triangles = Vec::new();
        for &face in faces {
            let tri = g.faces[face];
            if let Some(n) = normal(&g.points, tri).try_normalize() {
                triangles.push((face, tri));
                for v in tri {
                    normals.entry(g.points[v]).or_default().push(n);
                }
            }
        }
        let mut tree = None;
        let mut missing = Vec::new();
        let mut gap = None;
        let mut angle = None;
        let mut jump = None;
        let mut discrete = None;
        for (station, s) in band.sections.iter().enumerate() {
            let id = s.ids[side * (s.ids.len() - 1)];
            let p = g.points[id];
            if let Some(adjacent) = normals.get(&p) {
                gap = gap.max(Some(ZERO));
                for &n in adjacent {
                    let expected = s.normals[side];
                    let error = n.cross(expected).length().atan2(n.dot(expected).abs());
                    angle = angle.max(Some(finite(error.to_degrees(), "support_normal", id)?));
                }
            } else {
                missing.push(id);
                if !triangles.is_empty() {
                    let bvh = tree.get_or_insert_with(|| {
                        crate::contact::Solid::indexed(&g.points, triangles.iter().copied(), ONE)
                    });
                    gap = gap.max(Some(finite(
                        p.distance(bvh.closest_surface(p)),
                        "support_gap",
                        id,
                    )?));
                }
            }
            if loft.is_some() || kinds[side] == "plane" {
                let kn = loft.map_or_else(|| ONE / s.radius, |l| l.jump(side));
                jump = jump.max(Some(finite(kn.abs(), "curvature_join", id)?));
                if let Some(k) = endpoint_curvature(g, s, side) {
                    let factor = s.axis.cross(s.normals[side]).length();
                    // The directed polygonal turn is positive toward the
                    // arc centre, opposite the fitted support normal.
                    let support = loft.map_or(ZERO, |l| l.profiles[station].k[side]);
                    discrete = discrete.max(Some(finite(
                        (k * factor + support).abs(),
                        "mesh_curvature_join",
                        id,
                    )?));
                }
            }
        }
        g2 = g2.max(jump);
        sides.push(json!({
            "support":kinds[side],"unshared_contacts":missing,"gap_mm":gap,
            "support_facet_normal_error_deg":angle,"design_curvature_jump_per_mm":jump,
            "three_point_curvature_jump_per_mm":discrete
        }));
    }
    let mut report = json!({
        "sides":sides,"g2_scope":if loft.is_some() {"full_second_form_against_fitted_support_lofts"} else {"transverse_normal_curvature_against_fitted_planes"},
        "g2_error_per_mm":if loft.is_some() || kinds == ["plane","plane"] { g2 } else { None }
    });
    if let Some(l) = loft {
        report["g2"] = l.report();
    }
    Ok(report)
}

#[derive(Default)]
struct Extrema {
    sum: Q,
    squares: Q,
    worst: Q,
    profile: Q,
    tangent: Q,
    contact: Q,
    chord: Q,
    mesh_chord: Q,
    mesh_tangent: Option<Q>,
    endpoint_curvature: Option<Q>,
    max_step: Q,
    max_blend_deviation: Q,
}

pub(super) fn measure(g: &Geometry, band: &Band) -> Result<Value> {
    let variable = matches!(band.kind.as_str(), "variable_fillet" | "variable_radius");
    let blend = band.kind == "curvature_blend";
    let loft = blend
        .then(|| g2::Loft::new(g, band, Affine::IDENTITY, surface::closed(g, band)))
        .transpose()?;
    let mut ids = BTreeSet::new();
    let mut vertices = Vec::new();
    let mut sections = Vec::with_capacity(band.sections.len());
    let mut m = Extrema::default();
    for (station, s) in band.sections.iter().enumerate() {
        if s.ids.len() < 2 {
            return Err(
                Error::new("fillet_insufficient_samples", "need two section contacts")
                    .details(json!({"stage":"measure","section":station,"vertices":s.ids})),
            );
        }
        let planar = |v: V3| v - s.axis * s.axis.dot(v);
        let start = planar(s.normals[0]);
        let theta = finite(
            start.angle_between(planar(s.normals[1])),
            "section_span",
            station,
        )?;
        let slice_radius = if variable {
            s.radius * start.length()
        } else {
            s.radius
        };
        let profile = loft.as_ref().map(|l| l.profiles[station]);
        let blend_peak = profile.map_or(ZERO, g2::Profile::peak);
        let acceleration = profile.map(g2::Profile::acceleration);
        m.max_blend_deviation = m.max_blend_deviation.max(blend_peak);
        let mut previous: Option<(V3, V3)> = None;
        let mut contact = [ZERO; 2];
        let mut tangent = [ZERO; 2];
        let mut mesh_tangent = [None; 2];
        let mut reversed = Vec::new();
        let mut coincident = Vec::new();
        let mut worst = ZERO;
        let mut sag = ZERO;
        for (sample, &vertex) in s.ids.iter().enumerate() {
            ids.insert(vertex);
            let offset = g.points[vertex] - s.center;
            let transverse = planar(offset);
            let v = if variable { offset } else { transverse };
            let radius = finite(v.length(), "radius", vertex)?;
            let residual = radius - s.radius;
            m.sum += radius;
            m.squares += residual * residual;
            worst = worst.max(residual.abs());
            let angle = finite(start.angle_between(transverse), "section_angle", vertex)?;
            let target = s.radius * profile.map_or(ONE, |p| p.radial(angle / theta)[0]);
            let profile_error = finite(radius - target, "profile", vertex)?;
            let profile_distance = if blend {
                profile_error.hypot(offset.dot(s.axis))
            } else {
                profile_error.abs()
            };
            m.profile = m.profile.max(profile_distance);
            if sample == 0 || sample + 1 == s.ids.len() {
                let end = usize::from(sample != 0);
                let n = s.normals[end];
                let actual = if blend { offset } else { v };
                contact[end] = finite(actual.distance(n * s.radius), "contact", vertex)?;
                tangent[end] = finite(v.angle_between(n).to_degrees(), "tangency", vertex)?;
                m.contact = m.contact.max(contact[end]);
                m.tangent = m.tangent.max(tangent[end]);
            }
            if let Some((prior, projected)) = previous {
                let step = finite(projected.angle_between(transverse), "arc_step", vertex)?;
                if s.axis.dot(projected.cross(transverse)) < ZERO {
                    reversed.push(sample - 1);
                }
                m.max_step = m.max_step.max(step);
                let bound = if let Some(acceleration) = acceleration {
                    // Linear interpolation is bounded by h² max|P''|/8.
                    step * step * acceleration / num(8)
                } else {
                    let sine = (step / num(4)).sin_cos().0;
                    TWO * slice_radius * sine * sine
                };
                sag = sag.max(finite(bound, "sagitta", vertex)?);
                let inward = s.radius - chord_radius(prior, v);
                m.mesh_chord = m.mesh_chord.max(finite(inward, "chord_radius", vertex)?);
                let chord = v - prior;
                if chord == V3::ZERO {
                    coincident.push(sample - 1);
                } else {
                    for (end, at_contact) in [sample == 1, sample + 1 == s.ids.len()]
                        .into_iter()
                        .enumerate()
                    {
                        if at_contact {
                            let direction = s.axis.cross(s.normals[end]);
                            let error = finite(
                                chord.angle_between(direction).to_degrees(),
                                "chord_tangent",
                                vertex,
                            )?;
                            mesh_tangent[end] = Some(error);
                            m.mesh_tangent = m.mesh_tangent.max(Some(error));
                        }
                    }
                }
            }
            previous = Some((v, transverse));
            vertices.push(json!({
                "vertex":vertex,"section":station,"angle_deg":angle.to_degrees(),
                "radius_mm":radius,"radius_error_mm":residual,"profile_error_mm":profile_error,
                "axial_mm":offset.dot(s.axis)
            }));
        }
        let curvature = [0, 1].map(|e| endpoint_curvature(g, s, e));
        for k in curvature.into_iter().flatten() {
            m.endpoint_curvature = m
                .endpoint_curvature
                .max(Some(finite(k, "endpoint_curvature", station)?.abs()));
        }
        m.worst = m.worst.max(worst);
        m.chord = m.chord.max(sag);
        sections.push(json!({
            "section":station,"target_radius_mm":s.radius,"slice_radius_mm":slice_radius,
            "segments":s.ids.len()-1,"span_deg":theta.to_degrees(),"radius_max_error_mm":worst,
            "g0_error_mm":contact,"tangent_error_deg":tangent,"chord_error_mm":sag,
            "discrete_tangent_error_deg":mesh_tangent,"discrete_endpoint_curvature_per_mm":curvature,
            "reversed_segments":reversed,"coincident_segments":coincident
        }));
    }
    if vertices.is_empty() {
        return Err(Error::new(
            "fillet_insufficient_samples",
            "no fillet sections to measure",
        ));
    }
    let count = num(vertices.len());
    let mut report = json!({
        "radius_mean_mm":finite(m.sum/count,"mean_radius",0)?,
        "radius_max_error_mm":m.worst,"radius_rms_mm":finite((m.squares/count).sqrt(),"radius_rms",0)?,
        "profile_max_error_mm":m.profile,"tangent_error_deg":m.tangent,"g0_error_mm":m.contact,
        "chord_error_mm":m.chord,"discrete_tangent_error_deg":m.mesh_tangent,
        "discrete_chord_error_mm":m.mesh_chord.max(m.worst),
        "analytic":{
            "reference":if variable {"station_sphere"} else {"section_axis"},
            "contact":"fitted_support_contact","g1":"endpoint_radial_to_fitted_support_normal",
            "chord":if blend {"polar_profile_interpolation_bound"} else {"circular_sagitta"},
            "max_deviation_from_circle_mm":m.max_blend_deviation
        },
        "discrete":{
            "max_step_deg":m.max_step.to_degrees(),
            "max_abs_endpoint_curvature_per_mm":m.endpoint_curvature,
            "chord":"whole_segment_radial_error_against_reference",
            "tangency":"first_and_last_chord_to_fitted_tangent"
        }
    });
    report["vertices"] = Value::Array(vertices);
    report["sections"] = Value::Array(sections);
    report["continuity"] = joins(g, band, loft.as_ref())?;
    report["mesh"] = mesh_metrics(g, band)?;
    report["curvature"] = curvature(g, &ids)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(points: Vec<V3>, faces: Vec<[usize; 3]>) -> Geometry {
        Geometry {
            points,
            faces,
            indexed: true,
            removed: BTreeSet::new(),
        }
    }

    fn strip(radius: Q) -> (Geometry, Band) {
        // 3-4-5 triangle: asymmetric, known radial distances, two different
        // chord heights. Shift the central sample axially off the nominal cut.
        let mut points = Vec::new();
        let mut sections = Vec::new();
        for i in 0..2 {
            let center = V3::Z * num(i);
            let ids = (points.len()..points.len() + 3).collect();
            let unit = V3::new(num(3), num(4), ZERO) / num(5);
            points.extend([
                center + V3::X * radius,
                center + unit * radius + V3::Z * MID,
                center + V3::Y * radius,
            ]);
            sections.push(Section {
                ids,
                center,
                radius,
                axis: V3::Z,
                normals: [V3::X, V3::Y],
            });
        }
        let g = mesh(points, vec![[0, 1, 3], [1, 4, 3], [1, 2, 4], [2, 5, 4]]);
        let band = Band {
            sections,
            faces: (0..4).collect(),
            supports: Default::default(),
            kind: "convex".into(),
            confidence: ONE,
            ambiguity: Vec::new(),
        };
        (g, band)
    }

    fn near(value: &Value, expected: Q) {
        let actual = Q::deserialize(value).unwrap();
        assert!(
            (actual - expected).abs() < ONE / num(1_000_000_000_000u64),
            "actual {actual}, expected {expected}"
        );
    }

    #[test]
    fn fillet_radius_is_axial_invariant_and_chord_is_not_g1() {
        for radius in [ONE / num(10), ONE, num(5), num(20)] {
            let (g, band) = strip(radius);
            let m = measure(&g, &band).unwrap();
            near(&m["radius_max_error_mm"], ZERO);
            near(&m["radius_mean_mm"], radius);
            near(&m["tangent_error_deg"], ZERO);
            // The first chord midpoint is (4/5,2/5) R.
            near(
                &m["chord_error_mm"],
                radius * (ONE - num(20).sqrt() / num(5)),
            );
            near(
                &m["discrete_chord_error_mm"],
                radius * (ONE - num(20).sqrt() / num(5)),
            );
            near(
                &m["discrete_tangent_error_deg"],
                ONE.atan2(TWO).to_degrees(),
            );
            near(
                &m["discrete"]["max_abs_endpoint_curvature_per_mm"],
                ONE / radius,
            );
        }
    }

    #[test]
    fn fillet_local_dent_and_contact_error_are_located() {
        let (mut g, band) = strip(num(5));
        g.points[1] -= V3::new(num(3), num(4), ZERO) / num(10);
        let m = measure(&g, &band).unwrap();
        near(&m["radius_max_error_mm"], MID);
        near(&m["radius_rms_mm"], MID / num(6).sqrt());
        near(&m["vertices"][1]["radius_error_mm"], -MID);
        near(&m["g0_error_mm"], ZERO);
        g.points[0] += V3::Y;
        let m = measure(&g, &band).unwrap();
        near(&m["g0_error_mm"], ONE);
        near(&m["tangent_error_deg"], ONE.atan2(num(5)).to_degrees());
    }

    #[test]
    fn fillet_variable_station_uses_sphere_and_characteristic_circle() {
        let (mut g, mut band) = strip(num(4));
        band.kind = "variable_fillet".into();
        for s in &mut band.sections {
            g.points[s.ids[1]] -= V3::Z * MID;
            s.center -= V3::Z * num(3);
            s.radius = num(5);
            s.normals = s.normals.map(|n| (n * num(4) + V3::Z * num(3)) / num(5));
        }
        let m = measure(&g, &band).unwrap();
        near(&m["radius_max_error_mm"], ZERO);
        near(&m["g0_error_mm"], ZERO);
        near(&m["tangent_error_deg"], ZERO);
        near(
            &m["chord_error_mm"],
            num(4) * (ONE - num(20).sqrt() / num(5)),
        );
    }

    #[test]
    fn fillet_planar_contacts_distinguish_g1_from_g2() {
        let (mut g, mut band) = strip(ONE);
        g.points.extend([V3::X - V3::Y, V3::Y - V3::X]);
        g.faces.extend([[0, 3, 6], [2, 7, 5]]);
        band.supports = [BTreeSet::from([4]), BTreeSet::from([5])];
        let arc = measure(&g, &band).unwrap();
        near(&arc["continuity"]["g2_error_per_mm"], ONE);
        near(&arc["continuity"]["sides"][0]["gap_mm"], ZERO);
        near(
            &arc["continuity"]["sides"][1]["support_facet_normal_error_deg"],
            ZERO,
        );
        band.kind = "curvature_blend".into();
        let deviation = PI * PI / num(128);
        for s in &band.sections {
            g.points[s.ids[1]] = s.center + (V3::X + V3::Y) * ((ONE + deviation) / TWO.sqrt());
        }
        let blend = measure(&g, &band).unwrap();
        near(&blend["continuity"]["g2_error_per_mm"], ZERO);
        near(&blend["radius_max_error_mm"], deviation);
        near(&blend["profile_max_error_mm"], ZERO);
        // In the piecewise linear mesh the three-point stencil still has
        // nonzero curvature. It is not evidence of an analytic G2 join.
        let k = &blend["continuity"]["sides"][0]["three_point_curvature_jump_per_mm"];
        assert!(Q::deserialize(k).unwrap() > ZERO);
    }

    #[test]
    fn fillet_curvature_splits_hinge_from_generator() {
        let mut points = Vec::new();
        let mut faces = Vec::new();
        for i in 0..3 {
            points.extend([-V3::Y, V3::X, V3::Y].map(|v| v + V3::Z * num(i)));
        }
        for i in [0, 1, 3, 4] {
            faces.extend([[i, i + 1, i + 3], [i + 1, i + 4, i + 3]]);
        }
        let g = mesh(points, faces);
        let report = curvature(&g, &BTreeSet::from([4])).unwrap();
        let v = &report["vertices"][0];
        assert_eq!(v["status"], "interior");
        near(&v["max_dihedral_deg"], num(90));
        near(&v["principal_per_mm"][0], RIGHT / TWO.sqrt());
        near(&v["principal_per_mm"][1], ZERO);
        near(&v["gaussian_per_mm2"], ZERO);
        let directions = <[V3; 2]>::deserialize(&v["principal_directions"]).unwrap();
        assert!(directions[1].dot(V3::Z).abs() > ONE - ONE / num(1_000_000));
    }

    #[test]
    fn fillet_seam_shares_geometric_fan_and_thin_wall_samples() {
        let mut g = mesh(
            vec![
                V3::ZERO,
                V3::X,
                V3::X + V3::Y,
                V3::ZERO,
                V3::X + V3::Y,
                V3::Y,
            ],
            vec![[0, 1, 2], [3, 4, 5]],
        );
        let ids = BTreeSet::from([3]);
        let open = curvature(&g, &ids).unwrap();
        let v = &open["vertices"][0];
        assert_eq!(v["vertex"], 3);
        assert_eq!(v["representative"], 0);
        assert_eq!(v["status"], "one_sided");
        near(&v["density_per_mm2"], num(3));
        near(&v["mean_per_mm"], ZERO);
        assert!(v["thickness_mm"].is_null());
        let wall = ONE / num(20);
        g.points
            .extend([-V3::X - V3::Y, V3::Y * num(3), V3::X * num(3)].map(|p| p - V3::Z * wall));
        g.faces.push([6, 7, 8]);
        let report = curvature(&g, &ids).unwrap();
        near(&report["wall"]["minimum_mm"], wall);
        assert_eq!(report["wall"]["opposite_face"], 2);
        // Repeated winding must invalidate the estimate, not silently average.
        g.faces.push([0, 1, 2]);
        g.faces.push([3, 4, 4]);
        let report = curvature(&g, &ids).unwrap();
        assert!(report["vertices"][0]["principal_per_mm"].is_null());
        assert_eq!(report["degenerate_faces"], json!([4]));
    }
}
