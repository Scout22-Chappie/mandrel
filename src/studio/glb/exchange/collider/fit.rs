use super::*;

#[derive(Clone, Copy)]
struct Bounds {
    lo: V3,
    hi: V3,
}

impl Bounds {
    fn fit(mut points: impl Iterator<Item = V3>) -> Self {
        let start = points.next().unwrap();
        points.fold(
            Self {
                lo: start,
                hi: start,
            },
            |b, p| Self {
                lo: b.lo.min(p),
                hi: b.hi.max(p),
            },
        )
    }
    fn center(self) -> V3 {
        self.lo + (self.hi - self.lo) * MID
    }
    fn solid(mut self, thickness: Q) -> Result<Self> {
        for i in 0..3 {
            let extra = thickness - (self.hi[i] - self.lo[i]);
            if extra > ZERO {
                let left = extra * MID;
                self.lo[i] = finite(self.lo[i] - left)?;
                self.hi[i] = finite(self.hi[i] + (extra - left))?;
            }
        }
        finite(self.hi.distance_squared(self.lo))?;
        Ok(self)
    }
    fn json(self) -> Value {
        json!({"kind":"box","min_m":self.lo,"max_m":self.hi})
    }
    fn depth(self, p: V3) -> Q {
        (p - self.lo).min(self.hi - p).min_element().abs()
    }
    fn samples(self) -> impl Iterator<Item = V3> {
        let corners = (0..8).map(move |mask| {
            V3::from_array(std::array::from_fn(|i| {
                if mask & (1 << i) == 0 {
                    self.lo[i]
                } else {
                    self.hi[i]
                }
            }))
        });
        let center = self.center();
        corners.chain((0..6).map(move |k| {
            let mut p = center;
            p[k / 2] = if k % 2 == 0 {
                self.lo[k / 2]
            } else {
                self.hi[k / 2]
            };
            p
        }))
    }
}

// Retain each whole triangle in one child. Split spatially separated islands
// at their largest centroid gap and connected regions only when doing so
// reduces total proxy volume. Never cut through a face or omit a component.
struct Group {
    faces: std::ops::Range<usize>,
    bounds: Bounds,
}

fn compound(s: &Surface, root: Bounds, max_parts: usize, thickness: Q) -> Result<(Value, Q)> {
    let mut order: Vec<_> = s
        .faces
        .iter()
        .enumerate()
        .map(|(id, &f)| {
            let [a, b, c] = f.map(|i| s.vertices[i]);
            (id, a + ((b - a) + (c - a)) / num(3))
        })
        .collect();
    let mut groups = vec![Group {
        faces: 0..order.len(),
        bounds: root,
    }];
    let mut next = 0;
    while groups.len() < max_parts && next < groups.len() {
        let group = &groups[next];
        let start = group.faces.start;
        let end = group.faces.end;
        let rows = &mut order[group.faces.clone()];
        let centers = Bounds::fit(rows.iter().map(|r| r.1));
        let axis = (centers.hi - centers.lo).max_position();
        if centers.hi[axis] == centers.lo[axis] {
            next += 1;
            continue;
        }
        rows.sort_unstable_by_key(|&(id, p)| (p[axis], id));
        let cut = (1..rows.len())
            .max_by_key(|&i| (rows[i].1[axis] - rows[i - 1].1[axis], i.min(rows.len() - i)))
            .unwrap();
        let bounds = |rows: &[(usize, V3)]| {
            Bounds::fit(
                rows.iter()
                    .flat_map(|&(id, _)| s.faces[id].map(|i| s.vertices[i])),
            )
            .solid(thickness)
        };
        let left = bounds(&rows[..cut])?;
        let right = bounds(&rows[cut..])?;
        let volume = |b: Bounds| finite((b.hi - b.lo).element_product());
        if finite(volume(left)? + volume(right)?)? < volume(group.bounds)? {
            groups[next] = Group {
                faces: start..start + cut,
                bounds: left,
            };
            groups.push(Group {
                faces: start + cut..end,
                bounds: right,
            });
        } else {
            next += 1;
        }
    }
    let mut forward = ZERO;
    let mut parts = Vec::with_capacity(groups.len());
    for group in &groups {
        for &(id, center) in &order[group.faces.clone()] {
            for p in s.faces[id]
                .map(|i| s.vertices[i])
                .into_iter()
                .chain([center])
            {
                forward = forward.max(group.bounds.depth(p));
            }
        }
        parts.push(group.bounds.json());
    }
    let reverse = deviation(groups.iter().flat_map(|g| g.bounds.samples()), &s.tree())?;
    let mut shape = json!({"part_count":parts.len()});
    shape["parts"] = Value::Array(parts);
    Ok((shape, forward.max(reverse)))
}

fn rounded(s: &Surface, b: Bounds, capsule: bool) -> Result<(Value, Q)> {
    let center = b.center();
    let mut a = center;
    let mut z = center;
    let axis = (b.hi - b.lo).max_position();
    if capsule {
        // Keep a central segment and extend each cap to enclose every point
        // at the smallest radius about the chosen world axis.
        let radial = |p: V3| {
            let mut v = p - center;
            v[axis] = ZERO;
            v.length_squared()
        };
        let r2 = s.vertices.iter().copied().map(radial).max().unwrap();
        a[axis] = b.lo[axis] + (center[axis] - b.lo[axis]) * MID;
        z[axis] = center[axis] + (b.hi[axis] - center[axis]) * MID;
        for &p in &s.vertices {
            let h = (r2 - radial(p)).sqrt();
            a[axis] = a[axis].min(finite(p[axis] + h)?);
            z[axis] = z[axis].max(finite(p[axis] - h)?);
        }
    }
    let distance2 = |p: V3| {
        let mut nearest = center;
        nearest[axis] = p[axis].clamp(a[axis], z[axis]);
        p.distance_squared(nearest)
    };
    let r2 = s.vertices.iter().copied().map(distance2).max().unwrap();
    let mut radius = r2.sqrt();
    if radius * radius < r2 {
        radius = radius.next_up();
    }
    if radius <= ZERO {
        return Err(error("collision radius below fixed resolution"));
    }
    let inner = s.samples().map(distance2).min().unwrap().sqrt();
    let mut samples = Vec::with_capacity(14);
    for (i, direction) in V3::AXES.into_iter().enumerate() {
        let v = direction * radius;
        if i == axis {
            samples.extend([a - v, z + v]);
        } else if capsule {
            for c in [a, center, z] {
                samples.extend([c - v, c + v]);
            }
        } else {
            samples.extend([center - v, center + v]);
        }
    }
    if !capsule {
        let offset = radius / num(3).sqrt();
        samples.extend((0..8).map(|mask| {
            center
                + V3::from_array(std::array::from_fn(|i| {
                    if mask & (1 << i) == 0 {
                        offset
                    } else {
                        -offset
                    }
                }))
        }));
    }
    if samples.iter().any(|v| !v.is_finite()) {
        return Err(error("collision extent outside fixed-point range"));
    }
    let reverse = deviation(samples.into_iter(), &s.tree())?;
    let shape = if capsule {
        json!({"start_m":a,"end_m":z,"radius_m":radius})
    } else {
        json!({"center_m":center,"radius_m":radius})
    };
    Ok((shape, reverse.max(finite(radius - inner)?)))
}

pub(super) fn generate(s: &Surface, o: &Options) -> Result<(Value, Q)> {
    let bounds = Bounds::fit(s.vertices.iter().copied());
    if matches!(o.kind, Kind::Capsule | Kind::Sphere) {
        return rounded(s, bounds, o.kind == Kind::Capsule);
    }
    let thickness = o.min_thickness_m.unwrap_or_else(|| ONE / num(1_000_000));
    let b = bounds.solid(thickness)?;
    if o.kind == Kind::Compound {
        return compound(s, b, o.max_parts.unwrap_or(8), thickness);
    }
    let forward = s.samples().map(|p| b.depth(p)).max().unwrap();
    let reverse = deviation(b.samples(), &s.tree())?;
    Ok((b.json(), forward.max(reverse)))
}
