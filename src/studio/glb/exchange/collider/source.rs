use super::*;

// Resolve the validated forest once, including mesh nodes not in the default scene.
fn worlds(nodes: &[Value]) -> Result<Vec<Affine>> {
    let mut parents = vec![None; nodes.len()];
    for (id, n) in nodes.iter().enumerate() {
        for child in list(n, "children")? {
            parents[number(child, "child")?] = Some(id);
        }
    }
    let mut out = vec![Affine::IDENTITY; nodes.len()];
    let mut stack: Vec<_> = parents
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.is_none().then_some(i))
        .collect();
    while let Some(id) = stack.pop() {
        let local = Source::local_transform(&nodes[id])?;
        out[id] = parents[id].map_or(local, |p| out[p] * local);
        for child in list(&nodes[id], "children")? {
            stack.push(number(child, "child")?);
        }
    }
    Ok(out)
}

// Keep each instance's original TRS for mesh references. The analytic fits
// already include this transform, so those must only undo the attachment.
#[derive(Clone, Copy)]
pub(super) struct Trs {
    scale: V3,
    rotation: V4,
    translation: V3,
}

impl Trs {
    pub fn descriptor(self) -> Value {
        json!({"scale":self.scale,"rotation":self.rotation.normalize(),"translation":self.translation})
    }

    fn affine(self) -> Result<Affine> {
        Affine::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
    }
}

pub(super) struct Frame {
    pub node: usize,
    pub mesh: usize,
    pub instance: Option<(usize, Trs)>,
    pub anchor: usize,
    pub world: Affine,
    pub default_pose_only: bool,
}

pub(in crate::studio::glb::exchange) struct Instances<'a> {
    pub(in crate::studio::glb::exchange) count: usize,
    translation: Option<stream::Stream<'a>>,
    rotation: Option<stream::Stream<'a>>,
    scale: Option<stream::Stream<'a>>,
}

impl<'a> Instances<'a> {
    pub(in crate::studio::glb::exchange) fn read(src: &'a Source, ext: &Value) -> Result<Self> {
        let attrs = ext["attributes"]
            .as_object()
            .ok_or_else(|| error("missing instance attributes"))?;
        let first = attrs
            .values()
            .next()
            .ok_or_else(|| error("empty instance attributes"))?;
        let read = |key: &str| {
            attrs
                .get(key)
                .map(|v| src.stream(number(v, key)?))
                .transpose()
        };
        let rows = Self {
            count: src.stream(number(first, "instance attribute")?)?.count,
            translation: read("TRANSLATION")?,
            rotation: read("ROTATION")?,
            scale: read("SCALE")?,
        };
        for s in [&rows.translation, &rows.scale].into_iter().flatten() {
            s.continuous(3)?;
        }
        if let Some(r) = &rows.rotation
            && !(r.is_continuous() || r.normalized && matches!(r.kind, 5120 | 5122))
        {
            return Err(error(
                "instance rotation requires a real or signed normalized quaternion",
            ));
        }
        Ok(rows)
    }

    pub(in crate::studio::glb::exchange) fn transform(&self, i: usize) -> Result<Affine> {
        self.trs(i)?.affine()
    }

    fn trs(&self, i: usize) -> Result<Trs> {
        let vector = |s: &Option<stream::Stream<'_>>, default| -> Result<V3> {
            match s {
                Some(s) => Ok(V3::from_slice(&s.values(s.row(i))?)),
                None => Ok(default),
            }
        };
        let rotation = match &self.rotation {
            Some(s) => V4::from_slice(&s.values(s.row(i))?),
            None => V4::new(ZERO, ZERO, ZERO, ONE),
        };
        Ok(Trs {
            scale: vector(&self.scale, V3::splat(ONE))?,
            rotation,
            translation: vector(&self.translation, V3::ZERO)?,
        })
    }
}

impl Surface {
    // Ignore unreferenced POSITION rows. Material boundaries may share positions
    // without sharing index streams, so keep each primitive's map independent.
    fn append(
        &mut self,
        count: usize,
        faces: impl Iterator<Item = Triangle>,
        mirrored: bool,
        mut point: impl FnMut(usize) -> Result<V3>,
    ) -> Result<()> {
        let mut map = vec![usize::MAX; count];
        for (id, mut face) in faces.enumerate() {
            if mirrored {
                face.swap(1, 2);
            }
            for i in &mut face {
                let slot = &mut map[*i];
                if *slot == usize::MAX {
                    let p = point(*i)?;
                    if !p.is_finite() {
                        return Err(error(format!("invalid transformed POSITION {i}")));
                    }
                    *slot = self.vertices.len();
                    self.vertices.push(p);
                }
                *i = *slot;
            }
            let [a, b, c] = face.map(|i| self.vertices[i]);
            if (b - a).cross(c - a).length_squared() <= ZERO {
                return Err(error(format!("degenerate or out-of-range triangle {id}")));
            }
            self.faces.push(face);
        }
        Ok(())
    }
}

fn surface(
    src: &Source,
    node: usize,
    mesh: usize,
    world: Affine,
    pose: &Pose,
    bind: bool,
) -> Result<(Surface, Option<usize>)> {
    let mut joint = None;
    let mut rigid = bind;
    let mut out = Surface::default();
    let skin = src.doc["nodes"][node].get("skin").is_some();
    let det = world.basis.determinant();
    if !skin && (!world.is_finite() || !det.is_finite() || det == ZERO) {
        return Err(error("singular or invalid world transform"));
    }
    let mirrored = !skin && det < ZERO;
    for (primitive, p) in list(&src.doc["meshes"][mesh], "primitives")?
        .iter()
        .enumerate()
    {
        if p.get("mode").is_some_and(|v| v != 4) {
            return Err(unsupported(format!(
                "primitive {primitive}: collision requires TRIANGLES"
            )));
        }
        let result = if skin || p.get("targets").is_some() {
            let key = Key { node, primitive };
            let g = pose.evaluate(src, &Changes::new(), key)?;
            // A single palette entry for the entire surface makes the
            // default-pose fit rigid in that joint's animated frame. Inspect
            // only referenced positions, once each, across all primitives.
            if skin && rigid {
                let attrs = src.attributes(key, g.points.len())?;
                let sets = stream::skin_sets(&attrs)?;
                let mut influences = vec![];
                out.append(g.points.len(), g.faces.into_iter(), mirrored, |i| {
                    if rigid {
                        stream::influences(&sets, &[], None, i, &mut influences)?;
                        for &(j, _) in &influences {
                            if *joint.get_or_insert(j) != j {
                                rigid = false;
                                break;
                            }
                        }
                    }
                    Ok(g.points[i] / num(1000))
                })
            } else {
                out.append(g.points.len(), g.faces.into_iter(), mirrored, |i| {
                    Ok(g.points[i] / num(1000))
                })
            }
        } else {
            let positions = src.stream(field(&p["attributes"], "POSITION")?)?;
            positions.continuous(3)?;
            let indices = p
                .get("indices")
                .map(|v| src.stream(number(v, "indices")?))
                .transpose()?;
            let count = indices.as_ref().map_or(positions.count, |s| s.count);
            let index = |i: usize| {
                indices.as_ref().map_or(i, |s| {
                    let mut bytes = [0; 4];
                    bytes[..s.size].copy_from_slice(s.row(i));
                    u32::from_le_bytes(bytes) as usize
                })
            };
            let faces = (0..count)
                .step_by(3)
                .map(|i| [index(i), index(i + 1), index(i + 2)]);
            out.append(positions.count, faces, mirrored, |i| {
                let p = positions.position_mm(i)? / num(1000);
                Ok(world.transform_point3(p))
            })
        };
        result.map_err(|mut e| {
            e.message = format!("primitive {primitive}: {}", e.message);
            e
        })?;
    }
    if out.faces.is_empty() {
        return Err(error("empty collision mesh"));
    }
    let lo = out.vertices.iter().copied().reduce(V3::min).unwrap();
    let hi = out.vertices.iter().copied().reduce(V3::max).unwrap();
    finite(lo.distance_squared(hi))?;
    let anchor = match joint {
        Some(j) if rigid => {
            let id = field(&src.doc["nodes"][node], "skin")?;
            Some(number(&src.doc["skins"][id]["joints"][j], "joint")?)
        }
        _ => None,
    };
    Ok((out, anchor))
}

pub(super) fn visit(
    src: &Source,
    options: &Options,
    bind: bool,
    mut emit: impl FnMut(Frame, Surface) -> Result<()>,
) -> Result<()> {
    let nodes = array(&src.doc["nodes"])?;
    let mut selected = BTreeSet::new();
    if let Some(ids) = &options.nodes {
        for &id in ids {
            if nodes.get(id).and_then(|n| n.get("mesh")).is_none() || !selected.insert(id) {
                return Err(error(format!("expected unique mesh nodes, got node {id}")));
            }
        }
    } else {
        selected.extend(
            nodes
                .iter()
                .enumerate()
                .filter_map(|(id, n)| n.get("mesh").map(|_| id)),
        );
    }
    if selected.is_empty() {
        return Err(error("collision requires at least one mesh node"));
    }
    let worlds = worlds(nodes)?;
    let pose: Pose = serde_json::from_value(json!({"time_s":0})).map_err(error)?;
    let mut pending = Vec::with_capacity(selected.len());
    let mut total = 0;
    for id in selected {
        let n = &nodes[id];
        let mesh = field(n, "mesh")?;
        let instances = n["extensions"]
            .get("EXT_mesh_gpu_instancing")
            .map(|ext| Instances::read(src, ext))
            .transpose()?;
        let morph = list(&src.doc["meshes"][mesh], "primitives")?
            .iter()
            .any(|p| p.get("targets").is_some());
        let skin = n.get("skin").is_some();
        if instances.is_some() && (skin || morph) {
            return Err(unsupported(format!(
                "node {id}: GPU instancing with skin or morph collision"
            )));
        }
        total += instances.as_ref().map_or(1, |s| s.count);
        if bind
            && (skin || morph)
            && matches!(options.kind, Kind::StaticTriangleMesh | Kind::ConvexHull)
        {
            return Err(unsupported(format!(
                "node {id}: a collider mesh index cannot encode skin or morph deformation"
            )));
        }
        pending.push((id, mesh, instances, skin, morph));
    }
    if let Some(limit) = options.max_colliders
        && total > limit
    {
        return Err(
            error(format!("{total} colliders exceed max_colliders {limit}"))
                .details(json!({"required_colliders":total,"max_colliders":limit})),
        );
    }
    for (id, mesh, instances, skin, morph) in pending {
        for i in 0..instances.as_ref().map_or(1, |s| s.count) {
            let trs = instances.as_ref().map(|rows| rows.trs(i)).transpose()?;
            let world = match trs {
                Some(t) => worlds[id] * t.affine()?,
                None => worlds[id],
            };
            let instance = trs.map(|t| (i, t));
            let (surface, joint) =
                surface(src, id, mesh, world, &pose, bind).map_err(|mut e| {
                    e.message = format!("node {id}, instance {:?}: {}", trs.map(|_| i), e.message);
                    e
                })?;
            let anchor = joint.unwrap_or(id);
            emit(
                Frame {
                    node: id,
                    mesh,
                    instance,
                    anchor,
                    world: worlds[anchor],
                    default_pose_only: morph || skin && joint.is_none(),
                },
                surface,
            )?;
        }
    }
    Ok(())
}
