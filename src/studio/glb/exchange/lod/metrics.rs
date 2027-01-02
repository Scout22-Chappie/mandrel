//! All limits apply to the whole original cluster, never just to the last
//! edge. Reports describe the actual retained rows, not collapse costs.
use super::*;
use motion::Frame;
use topology::{Binding, xyz};

// Slot order and padding bytes are not joint identities. Compare normalized
// active influences in joint order, without re-encoding the retained rows.
#[derive(Default)]
pub(super) struct Skin {
    start: Vec<usize>,
    values: Vec<(usize, Q)>,
}

impl Skin {
    pub(super) fn read(src: &Source, bindings: &[Binding<'_>], count: usize) -> Result<Self> {
        let mut streams = BTreeMap::new();
        for b in bindings {
            if b.target.is_none()
                && (b.name.starts_with("JOINTS_") || b.name.starts_with("WEIGHTS_"))
            {
                streams.insert(format!("/attributes/{}", b.name), src.stream(b.stream.id)?);
            }
        }
        let mut skin = Self::default();
        if !streams.is_empty() {
            let sets = stream::skin_sets(&streams)?;
            let mut row = vec![];
            skin.start.reserve(count + 1);
            skin.values.reserve(count);
            for i in 0..count {
                stream::influences(&sets, &[], None, i, &mut row)?;
                row.sort_unstable();
                skin.start.push(skin.values.len());
                skin.values.extend_from_slice(&row);
            }
            skin.start.push(skin.values.len());
        }
        Ok(skin)
    }

    fn row(&self, v: usize) -> &[(usize, Q)] {
        if self.start.is_empty() {
            &[]
        } else {
            &self.values[self.start[v]..self.start[v + 1]]
        }
    }
}

#[derive(Default)]
struct Delta {
    weight: Q,
    morph2: Q,
}

#[derive(Default)]
struct Measurements {
    count: usize,
    total: I512,
    max: I512,
    pose: I512,
    silhouette: I512,
    projected_displacement: I512,
    changed: usize,
    uv: Q,
    weight: Q,
    morph: Q,
}

impl Surface<'_> {
    fn members(&self, first: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(Some(first), move |&v| {
            (self.next[v] != first).then_some(self.next[v])
        })
    }

    fn deformation_delta(
        &self,
        a: usize,
        b: usize,
    ) -> Result<std::result::Result<Delta, &'static str>> {
        let mut delta = Delta::default();
        let (a_skin, b_skin) = (self.skin.row(a), self.skin.row(b));
        if a_skin.len() != b_skin.len() {
            return Ok(Err("joint_support"));
        }
        for (&(i, u), &(j, v)) in a_skin.iter().zip(b_skin) {
            if i != j {
                return Ok(Err("joint_support"));
            }
            delta.weight = delta.weight.max((u - v).abs());
        }
        if delta.weight > MID * MID {
            return Ok(Err("weight_change"));
        }
        for &index in &self.deformation {
            let binding = &self.attributes[index];
            if binding.target.is_none() {
                continue;
            }
            let s = &binding.stream;
            let (x, y) = (s.row(a), s.row(b));
            if x == y {
                continue;
            }
            if x.iter().all(|&v| v == 0) != y.iter().all(|&v| v == 0) {
                return Ok(Err("morph_support"));
            }
            if binding.name == "POSITION" {
                let (u, v) = (xyz(s, a)?, xyz(s, b)?);
                let d = u.distance_squared(v);
                if !d.is_finite() {
                    return Err(error("LOD morph distance outside Q range"));
                }
                if u.dot(v) <= ZERO || d > u.length_squared().min(v.length_squared()) {
                    return Ok(Err("morph_change"));
                }
                delta.morph2 = delta.morph2.max(d);
            } else if s.components == 3 && xyz(s, a)?.dot(xyz(s, b)?) <= ZERO {
                return Ok(Err("morph_change"));
            }
        }
        Ok(Ok(delta))
    }

    pub(super) fn rank(
        &self,
        a: usize,
        b: usize,
        limit: Option<I512>,
    ) -> Result<std::result::Result<Q, &'static str>> {
        let mut score = ZERO;
        let target = self.delivered()[b];
        for v in self.members(a) {
            let feature = &self.features[v];
            let squared = distance_squared(self.points[v], target)?;
            if limit.is_some_and(|max| squared > max) {
                return Ok(Err("max_error_m"));
            }
            if squared > feature.radius2 {
                return Ok(Err("local_spacing"));
            }
            let delta = match self.deformation_delta(v, b)? {
                Ok(d) => d,
                Err(reason) => return Ok(Err(reason)),
            };
            let d = self.points[v] - target;
            let mut largest = squared;
            for frame in &self.frames {
                let world = frame.displacement(v, b, d);
                let posed = distance_squared(world, V3::ZERO)?;
                if limit.is_some_and(|max| posed > max) {
                    return Ok(Err("pose_max_error_m"));
                }
                if let Frame::Deformed { limits, .. } = frame
                    && posed > limits[feature.component]
                {
                    return Ok(Err("pose_spacing"));
                }
                largest = largest.max(posed);
            }
            // Penalise removal across tangent planes more than movement
            // along them. Retain a distance term on planar patches where the
            // plane quadric is identically zero, even for very long edges.
            let raw = largest >> 128u32;
            if raw > Q::MAX.0.as_::<I512>() {
                return Err(error("LOD edge cost outside Q range"));
            }
            let distance2 = Q(raw.as_());
            let plane = d.dot(feature.planes * d);
            score += distance2 * (ONE + num(4) * delta.weight) + num(4) * (plane + delta.morph2);
        }
        Ok(Ok(score))
    }
}

impl Measurements {
    fn record(
        &mut self,
        s: &Surface<'_>,
        rows: &[usize],
        encoded: Option<&[Frame]>,
    ) -> Result<I512> {
        let mut worst = I512::default();
        for (index, &b) in rows.iter().enumerate() {
            let target = s.delivered()[b];
            for v in s.members(b) {
                let d = s.points[v] - target;
                let squared = distance_squared(s.points[v], target)?;
                worst = worst.max(squared);
                self.count += 1;
                self.total += upper_distance(squared).0.as_::<I512>();
                for axis in 0..3 {
                    if s.features[v].contour & (1 << axis) != 0 {
                        let projected = squared - square(d[axis]);
                        self.projected_displacement = self.projected_displacement.max(projected);
                        if projected > self.silhouette {
                            self.silhouette = self.silhouette.max(s.projected_error(v, b, axis)?);
                        }
                    }
                }
                for (k, frame) in s.frames.iter().enumerate() {
                    let world = if let Some(out) = encoded {
                        frame.point(v, s.points[v]) - out[k].point(index, target)
                    } else {
                        frame.displacement(v, b, d)
                    };
                    self.pose = self.pose.max(distance_squared(world, V3::ZERO)?);
                }
                if v == b {
                    continue;
                }
                if s.attributes.iter().any(|a| {
                    (a.target.is_some() || a.name != "POSITION")
                        && a.stream.row(v) != a.stream.row(b)
                }) {
                    self.changed += 1;
                }
                for set in &s.uv {
                    self.uv = self.uv.max(set[v].distance(set[b]));
                }
                let delta = s.deformation_delta(v, b)?.map_err(error)?;
                self.weight = self.weight.max(delta.weight);
                self.morph = self.morph.max(delta.morph2.sqrt());
            }
        }
        self.max = self.max.max(worst);
        Ok(worst)
    }
}

pub(super) fn measure(
    surfaces: &[Surface<'_>],
    selections: &[Vec<usize>],
    path: &Path,
    pkg: &mut Package,
) -> Result<Q> {
    // Bind matrices, morph deltas, animation channels and positions can all
    // round independently. In that case sample the emitted GLB, not a model
    // of what the encoder might do. GLB input normally needs no second pass.
    let delivered = if pkg.report["precision"]["rounded"] != 0 {
        let out = scene::embedded_glb(path, &pkg.files[0].1)?;
        let samples = Pose::samples(&out)?;
        pkg.report["delivered_pose_samples"] = json!(samples);
        Some(motion::sample(&out, &samples)?)
    } else {
        None
    };
    let mut m = Measurements::default();
    for (i, (surface, rows)) in surfaces.iter().zip(selections).enumerate() {
        let frames = delivered.as_ref().map(|s| s[i].as_slice());
        if frames.is_some_and(|f| f.len() != surface.frames.len()) {
            return Err(error(
                "binary32 encoding changed the number of sampled poses",
            ));
        }
        let local = m.record(surface, rows, frames)?;
        pkg.report["attributes"]["primitives"][i]["geometric_error_m"] =
            json!(upper_distance(local));
    }
    let report = &mut pkg.report;
    report["geometric_error_m"] = json!(upper_distance(m.max));
    report["mean_geometric_error_m"] = json!(Q((m.total / m.count.as_::<I512>()).as_()));
    report["measured_vertices"] = json!(m.count);
    report["silhouette_deviation_m"] = json!(upper_distance(m.silhouette));
    report["silhouette_displacement_m"] = json!(upper_distance(m.projected_displacement));
    report["silhouette_metric"] = json!(
        "max projected source contour vertex to surviving incident contour segments on principal axes, including open and split edges; local metres"
    );
    report["pose_error_m"] = json!(upper_distance(m.pose));
    report["attribute_changes"] = json!({"changed_rows":m.changed,"max_uv_delta":m.uv,"max_weight_delta":m.weight,"max_morph_delta_m":m.morph});
    Ok(upper_distance(m.max.max(m.pose)))
}
