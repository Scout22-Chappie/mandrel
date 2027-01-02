//! Replayable world-space sculpting. Each dab is evaluated against one
//! immutable surface. Both copies and adjacent path samples share that source.
use super::*;
use serde_json::{Value, json};

#[derive(Deserialize, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Brush {
    Grab,
    Clay,
    Draw,
    Crease,
    Carve,
    Inflate,
    Smooth,
    Deflate,
    Pinch,
    Flatten,
    Scrape,
    Elastic,
    Twist,
    Noise,
    Mask,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Profile {
    Smooth,
    Linear,
    Constant,
    Sharp,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Falloff {
    Profile(Profile),
    Curve(Vec<Q>),
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Pressure {
    Uniform(Q),
    Path(Vec<Q>),
}
#[derive(Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
    Z,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Radial {
    axis: V3,
    count: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Stroke {
    brush: Brush,
    path: Vec<V3>,
    radius: Q,
    strength: Q,
    delta: Option<V3>,
    #[serde(default)]
    refine: bool,
    levels: Option<u8>,
    edge_length: Option<Q>,
    curvature: Option<Q>,
    pressure: Option<Pressure>,
    direction: Option<V3>,
    falloff: Option<Falloff>,
    texture: Option<Vec<Vec<Q>>>,
    #[serde(default)]
    symmetry: Vec<Axis>,
    #[serde(default)]
    center: V3,
    radial: Option<Radial>,
    seed: Option<u64>,
    select: Option<Box<Select>>,
    plane_offset: Option<Q>,
}

// Upper-bound stamp count includes every reflected and radial copy.
const MAX_SAMPLES: usize = 65536;
struct CopyFrame {
    basis: Matrix3,
    parity: Q,
}
struct Stamp {
    point: V3,
    axis: Option<V3>,
    pressure: Q,
    copy: usize,
    order: usize,
    offset: Q,
}
struct Path {
    stamps: Vec<Stamp>,
    frames: Vec<CopyFrame>,
    sort_axis: usize,
}
impl Path {
    // A sorted coordinate interval avoids testing the full stroke against
    // every vertex and face. Break ties by the original spline sample order.
    fn range(&self, low: V3, high: V3, r: Q) -> &[Stamp] {
        let i = self.sort_axis;
        let a = low[i] - r;
        let b = high[i] + r;
        let first = self.stamps.partition_point(|s| s.point[i] < a);
        let last = self.stamps.partition_point(|s| s.point[i] <= b);
        &self.stamps[first..last]
    }
    fn nearby(&self, low: V3, high: V3, r: Q) -> bool {
        self.range(low, high, r)
            .iter()
            .any(|s| s.point.distance_squared(s.point.min(high).max(low)) < r * r)
    }
    fn nearest<'a>(&'a self, p: V3, r: Q, nearest: &mut Vec<&'a Stamp>) {
        nearest.clear();
        let mut best = r * r;
        for s in self.range(p, p, r) {
            let d = s.point.distance_squared(p);
            if d < best {
                best = d;
                nearest.clear();
                nearest.push(s);
            } else if d == best && !nearest.is_empty() {
                if let Some(prev) = nearest.iter_mut().find(|prev| prev.copy == s.copy) {
                    if s.order < prev.order {
                        *prev = s;
                    }
                } else {
                    nearest.push(s);
                }
            }
        }
    }
}

fn unit(v: Q) -> bool {
    (ZERO..=ONE).contains(&v)
}
fn interpolate(row: &[Q], x: Q) -> Q {
    let x = x.clamp(ZERO, ONE) * num(row.len() - 1);
    let i = (x.int() as usize).min(row.len() - 2);
    row[i].lerp(row[i + 1], x - num(i))
}

impl Stroke {
    fn validate(&self) -> Result<()> {
        let r = self.radius;
        if self.path.is_empty()
            || self.path.len() > MAX_SAMPLES
            || r <= ZERO
            || r * r <= ZERO
            || self.strength == ZERO
            || !self.strength.is_finite()
            || self.path.iter().any(|p| !p.is_finite())
        {
            return Err(bad(
                "expected nonempty path, representable positive radius and nonzero strength",
            ));
        }
        if matches!(self.brush, Brush::Grab | Brush::Elastic) != self.delta.is_some()
            || self.delta.is_some_and(|d| !d.is_finite() || d == V3::ZERO)
        {
            return Err(bad("only grab and elastic require a nonzero delta"));
        }
        if self.direction.is_some_and(|d| d.try_normalize().is_none())
            || !self.center.is_finite()
            || self.center != V3::ZERO && self.symmetry.is_empty() && self.radial.is_none()
        {
            return Err(bad("invalid direction or symmetry center"));
        }
        if self.seed.is_some() && self.brush != Brush::Noise {
            return Err(bad("seed requires noise"));
        }
        if self.plane_offset.is_some() && !matches!(self.brush, Brush::Flatten | Brush::Scrape) {
            return Err(bad("plane_offset requires flatten or scrape"));
        }
        if matches!(self.brush, Brush::Flatten | Brush::Scrape | Brush::Mask)
            && self.strength.abs() > ONE
        {
            return Err(bad("flatten, scrape and mask require |strength| <= 1"));
        }
        if self.refine && self.levels.is_some()
            || self.levels.is_none() && !self.refine && self.edge_length.is_some()
            || self.curvature.is_some() && self.edge_length.is_none()
        {
            return Err(bad(
                "use refine:true or levels, not both; edge_length requires refinement, curvature requires edge_length",
            ));
        }
        if let Some(p) = &self.pressure {
            let valid = match p {
                Pressure::Uniform(v) => unit(*v),
                Pressure::Path(samples) => {
                    samples.len() == self.path.len() && samples.iter().copied().all(unit)
                }
            };
            if !valid {
                return Err(bad(
                    "pressure must be in [0,1], scalar or one value per path point",
                ));
            }
        }
        if let Some(Falloff::Curve(curve)) = &self.falloff
            && (!(2..=256).contains(&curve.len()) || !curve.iter().copied().all(unit))
        {
            return Err(bad("falloff needs 2..256 weights in [0,1]"));
        }
        if let Some(t) = &self.texture
            && (!(2..=256).contains(&t.len())
                || !(2..=256).contains(&t[0].len())
                || t.iter()
                    .any(|row| row.len() != t[0].len() || !row.iter().copied().all(unit)))
        {
            return Err(bad(
                "texture must be a rectangular 2..256 weight grid in [0,1]",
            ));
        }
        Ok(())
    }

    fn frames(&self) -> Result<Vec<CopyFrame>> {
        let mut axes = 0usize;
        for &axis in &self.symmetry {
            let bit = 1usize << axis as usize;
            if axes & bit != 0 {
                return Err(bad("duplicate symmetry axis"));
            }
            axes |= bit;
        }
        let (axis, count) = if let Some(r) = &self.radial {
            if !(2..=64).contains(&r.count) {
                return Err(bad("radial count must be 2..64"));
            }
            (
                r.axis
                    .try_normalize()
                    .ok_or_else(|| bad("invalid radial axis"))?,
                r.count,
            )
        } else {
            (V3::Z, 1)
        };
        let mut frames = Vec::new();
        for i in 0..count {
            let basis = if i == 0 {
                Matrix3::IDENTITY
            } else {
                Affine::from_axis_angle(axis, TAU * num(i) / num(count)).basis
            };
            for bits in 0usize..8 {
                if bits & !axes != 0 {
                    continue;
                }
                let mirror = V3::from_array(std::array::from_fn(|i| {
                    if bits & (1 << i) == 0 { ONE } else { -ONE }
                }));
                frames.push(CopyFrame {
                    basis: Matrix3(basis.0.map(|column| column * mirror)),
                    parity: mirror.element_product(),
                });
            }
        }
        Ok(frames)
    }

    fn project(&self, tree: &Solid) -> Result<Path> {
        let frames = self.frames()?;
        let budget = MAX_SAMPLES / frames.len();
        let pressure = |i: usize| match &self.pressure {
            None => ONE,
            Some(Pressure::Uniform(x)) => *x,
            Some(Pressure::Path(v)) => v[i],
        };
        let mut path = vec![(self.path[0], pressure(0))];
        for i in 1..self.path.len() {
            let a = self.path[i.saturating_sub(2)];
            let b = self.path[i - 1];
            let c = self.path[i];
            let d = self.path[(i + 1).min(self.path.len() - 1)];
            let count = (b.distance(c) * num(5) / self.radius).ceil();
            if count <= ZERO {
                return Err(bad("zero-length or out-of-range path segment"));
            }
            if count > num(budget - path.len()) {
                return Err(Error::new(
                    "budget_exceeded",
                    "more than 65536 projected stroke samples",
                ));
            }
            for j in 1..=count.int() {
                let t = num(j) / count;
                let p = b + MID
                    * t
                    * ((c - a)
                        + t * (TWO * a - num(5) * b + num(4) * c - d
                            + t * (num(3) * (b - c) + d - a)));
                path.push((p, pressure(i - 1).lerp(pressure(i), t)));
            }
        }
        let mut stamps = Vec::with_capacity(path.len() * frames.len());
        let mut low = V3::splat(Q::MAX);
        let mut high = -low;
        for (copy, f) in frames.iter().enumerate() {
            let direction = self.direction.map(|d| (f.basis * d).normalize());
            for (order, &(p, pressure)) in path.iter().enumerate() {
                let target = self.center + f.basis * (p - self.center);
                if !target.is_finite() || !target.length_squared().is_finite() {
                    return Err(bad("stroke target outside projection range"));
                }
                let point = tree.closest_surface(target);
                let axis = if direction.is_none()
                    && matches!(self.brush, Brush::Twist | Brush::Flatten | Brush::Scrape)
                {
                    Some(
                        tree.signed_distance(point)
                            .1
                            .try_normalize()
                            .ok_or_else(|| bad("undefined stroke plane"))?,
                    )
                } else {
                    direction
                };
                low = low.min(point);
                high = high.max(point);
                stamps.push(Stamp {
                    point,
                    pressure,
                    axis,
                    copy,
                    order,
                    offset: self.plane_offset.unwrap_or(ZERO),
                });
            }
        }
        let sort_axis = (high - low).max_position();
        stamps.sort_unstable_by_key(|s| (s.point[sort_axis], s.order, s.copy));
        Ok(Path {
            stamps,
            frames,
            sort_axis,
        })
    }

    fn weight(&self, x: Q, local: V3, axis: V3) -> Q {
        let mut f = match &self.falloff {
            None if matches!(self.brush, Brush::Inflate | Brush::Deflate) => (ONE - x * x).powi(2),
            None | Some(Falloff::Profile(Profile::Smooth)) => (ONE - x).powi(2) * (ONE + TWO * x),
            Some(Falloff::Profile(Profile::Linear)) => ONE - x,
            Some(Falloff::Profile(Profile::Sharp)) => (ONE - x).powi(2),
            Some(Falloff::Profile(Profile::Constant)) => ONE,
            Some(Falloff::Curve(samples)) => interpolate(samples, x),
        };
        if self.brush == Brush::Clay {
            f *= TWO - f;
        }
        if let Some(grid) = &self.texture {
            let u = axis.any_orthonormal_vector();
            let v = axis.cross(u);
            let s = MID + MID * local.dot(u);
            let t = (MID + MID * local.dot(v)).clamp(ZERO, ONE) * num(grid.len() - 1);
            let i = (t.int() as usize).min(grid.len() - 2);
            f *= interpolate(&grid[i], s).lerp(interpolate(&grid[i + 1], s), t - num(i));
        }
        f
    }

    // The tangent plane of a convex crest lies above all its neighbours.
    // Unless an explicit cutting plane was supplied, scrape down to the
    // local mean instead. Accumulate once from the undeformed mesh.
    fn scrape_planes(
        &self,
        path: &mut Path,
        m: &Mesh,
        w: Affine,
        selected: &[bool],
        mask: &[Q],
    ) -> Result<()> {
        let mut depths = vec![(ZERO, 0usize); path.stamps.len()];
        let stride = path.stamps.len() / path.frames.len();
        for (i, &v) in m.positions.iter().enumerate() {
            if !selected.is_empty() && !selected[i] || mask.get(i) == Some(&ONE) {
                continue;
            }
            let p = w.transform_point3(v);
            for s in path.range(p, p, self.radius) {
                let q = p - s.point;
                let d = q.dot(s.axis.unwrap());
                if q.length_squared() + num(3) * d * d < self.radius * self.radius {
                    let cell = &mut depths[s.copy * stride + s.order];
                    cell.0 += d;
                    cell.1 += 1;
                }
            }
        }
        for s in &mut path.stamps {
            let (sum, n) = depths[s.copy * stride + s.order];
            if !sum.is_finite() {
                return Err(bad("scrape depth overflow"));
            }
            if n != 0 {
                s.offset = sum / num(n);
            }
        }
        Ok(())
    }

    fn dab(
        &self,
        s: &Stamp,
        frame: &CopyFrame,
        p: V3,
        n: V3,
        smooth: Option<(V3, Q)>,
    ) -> Result<(V3, Q)> {
        let axis = s.axis.unwrap_or(n);
        let q = p - s.point;
        let height = q.dot(axis);
        let tangent = q - axis * height;
        let x = (tangent.length_squared() + num(4) * height.powi(2)).sqrt() / self.radius;
        if !x.is_finite() {
            return Err(bad("stroke influence overflow"));
        }
        if x >= ONE || s.pressure == ZERO {
            return Ok((V3::ZERO, ZERO));
        }
        let f = if self.texture.is_some() {
            let inverse = frame.basis.transpose();
            self.weight(x, inverse * q / self.radius, inverse * axis)
        } else {
            self.weight(x, V3::ZERO, axis)
        };
        let power = self.strength * (s.pressure * f);
        if !power.is_finite() {
            return Err(bad("brush strength overflow"));
        }
        let delta = match self.brush {
            Brush::Mask => return Ok((V3::ZERO, power)),
            Brush::Draw | Brush::Clay | Brush::Inflate => axis * power,
            Brush::Deflate => -axis * power,
            Brush::Grab => frame.basis * self.delta.unwrap() * power,
            Brush::Smooth => {
                let (offset, total) = smooth.unwrap();
                if total <= ZERO {
                    return Err(bad("invalid cotangent neighborhood"));
                }
                offset * (power / total)
            }
            Brush::Carve => -axis * power * (ONE - x).powi(2),
            Brush::Crease => -(axis + tangent / self.radius) * power * (ONE - x),
            Brush::Pinch => -tangent * power,
            Brush::Flatten | Brush::Scrape => {
                let depth = height - s.offset;
                if !depth.is_finite() {
                    return Err(bad("brush plane overflow"));
                }
                let depth = if self.brush == Brush::Scrape {
                    depth.max(ZERO)
                } else {
                    depth
                };
                -axis * (depth * power)
            }
            Brush::Elastic => {
                // Regularized radial and longitudinal drag components. Unit
                // displacement at the stamp center, compact support at radius.
                let u = q / self.radius;
                let drag = frame.basis * self.delta.unwrap();
                let h = ONE + u.length_squared();
                (drag + u * (drag.dot(u) / h)) * (power / h.sqrt())
            }
            Brush::Twist => q.rotate(axis, frame.parity * power.to_radians()) - q,
            Brush::Noise => {
                // Hash the inverse-copy coordinate, not the vertex ID. A
                // reindexing or mirrored copy therefore keeps the same field.
                let local = frame.basis.transpose() * (p - self.center) / self.radius;
                let mut hash = crate::material::fingerprint(&self.seed.unwrap_or(0).to_le_bytes());
                for component in local.to_array() {
                    let cell = component * num(4096);
                    if !cell.is_finite() {
                        return Err(bad("noise coordinate overflow"));
                    }
                    hash = crate::material::extend_fingerprint(
                        hash,
                        &cell.round().int().to_le_bytes(),
                    );
                }
                axis * (power * (TWO * num(hash) / num(u64::MAX) - ONE))
            }
        };
        if !delta.is_finite() {
            return Err(bad("brush displacement overflow"));
        }
        Ok((delta, ZERO))
    }

    pub fn run(&self, m: &mut Mesh, w: Affine, mask: &mut Vec<Q>, tree: &Solid) -> Result<Value> {
        self.validate()?;
        let mut path = self.project(tree)?;
        let mut area = refinement::Region::new(m, w, self.select.as_deref())?;
        if self.refine && self.edge_length.is_none() {
            let reach = self.radius * (ONE + MID);
            if !(reach * reach).is_finite() {
                return Err(bad("refine radius overflow"));
            }
            area.midpoint_band(m, w, mask, |p| path.nearby(p, p, reach))?;
        } else if self.refine || self.levels.is_some() {
            area.refine(
                m,
                w,
                mask,
                refinement::Density {
                    levels: self.levels.unwrap_or(1),
                    edge_length: self.edge_length,
                    curvature: self.curvature,
                    quads: false,
                },
                |lo, hi| path.nearby(lo, hi, self.radius),
            )?;
        }
        let selected = area.vertices(m);
        if self.brush == Brush::Scrape && self.plane_offset.is_none() {
            self.scrape_planes(&mut path, m, w, &selected, mask)?;
        }
        let paint = self.brush == Brush::Mask;
        if paint && mask.is_empty() {
            mask.resize(m.positions.len(), ZERO);
        }
        let ns = crate::subdiv::normals(m)?;
        let inv = w.inverse();
        let mat = inv.basis.transpose();
        let lap = (self.brush == Brush::Smooth).then(|| cotangent(m, w));
        let mut affected = 0;
        let mut max_offset = ZERO;
        let mut nearest = Vec::new();
        for (i, v) in m.positions.iter_mut().enumerate() {
            let old = mask.get(i).copied().unwrap_or(ZERO);
            if !selected.is_empty() && !selected[i] || !paint && old == ONE {
                continue;
            }
            let p = w.transform_point3(*v);
            path.nearest(p, self.radius, &mut nearest);
            if nearest.is_empty() {
                continue;
            }
            let n = (mat * ns[i]).normalize();
            let mut displacement = V3::ZERO;
            let mut paint_delta = ZERO;
            for s in &nearest {
                let (d, a) = self.dab(s, &path.frames[s.copy], p, n, lap.as_ref().map(|v| v[i]))?;
                displacement += d;
                paint_delta += a;
            }
            // Average equidistant copies on a symmetry plane, so tangential
            // motion cancels there instead of depending on copy order.
            let count = num(nearest.len());
            if paint {
                mask[i] = (old + paint_delta / count).clamp(ZERO, ONE);
                affected += usize::from(mask[i] != old);
            } else {
                let d = displacement * ((ONE - old) / count);
                let offset = d.length();
                if !offset.is_finite() {
                    return Err(bad("stroke offset overflow"));
                }
                if offset > ZERO {
                    *v += inv.transform_vector3(d);
                    affected += 1;
                    max_offset = max_offset.max(offset);
                }
            }
        }
        if affected == 0 {
            return Err(bad("stroke affected no vertices"));
        }
        if paint {
            if mask.iter().all(|&x| x == ZERO) {
                mask.clear();
            }
        } else {
            rebuild(m, true)?;
        }
        Ok(
            json!({"affected_vertices":affected,"max_stroke_displacement_m":max_offset,"masked_vertices":mask.iter().filter(|&&x|x>ZERO).count(),"samples":path.stamps.len(),"copies":path.frames.len()}),
        )
    }
}

fn cotangent(m: &Mesh, w: Affine) -> Vec<(V3, Q)> {
    let points: Vec<_> = m.positions.iter().map(|&v| w.transform_point3(v)).collect();
    let mut lap = vec![(V3::ZERO, ZERO); points.len()];
    for t in &m.triangles {
        let mut f = t.indices.map(|v| v as usize);
        for _ in 0..3 {
            let [i, j, k] = f;
            let (u, v) = (points[i] - points[k], points[j] - points[k]);
            let weight = u.dot(v) / u.cross(v).length();
            lap[i].0 += (v - u) * weight;
            lap[j].0 += (u - v) * weight;
            lap[i].1 += weight;
            lap[j].1 += weight;
            f.rotate_left(1);
        }
    }
    lap
}
