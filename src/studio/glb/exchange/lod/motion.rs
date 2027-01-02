//! One evaluation per pose and binding. Rigid instances need only a matrix;
//! skinned and morphed rows use Studio's actual glTF deformation pipeline.
use super::*;

pub(super) enum Frame {
    Rigid(Box<Affine>),
    Deformed { points: Vec<V3>, limits: Vec<I512> },
}

impl Frame {
    pub fn point(&self, index: usize, base: V3) -> V3 {
        match self {
            Self::Rigid(world) => world.transform_point3(base),
            Self::Deformed { points, .. } => points[index],
        }
    }

    pub fn displacement(&self, a: usize, b: usize, local: V3) -> V3 {
        match self {
            Self::Rigid(world) => world.transform_vector3(local),
            Self::Deformed { points, .. } => points[a] - points[b],
        }
    }
}

impl Surface<'_> {
    pub(super) fn set_frames(&mut self, mut frames: Vec<Frame>) -> Result<()> {
        for frame in &mut frames {
            let Frame::Deformed { points, limits } = frame else {
                continue;
            };
            if self.original_faces.is_empty() {
                self.original_faces.clone_from(&self.faces);
            }
            // Pose-space islands can have very different scales. A large
            // bone excursion must not overwhelm a flat bind-pose score.
            let mut bounds = vec![(V3::splat(Q::MAX), V3::splat(-Q::MAX)); self.components.len()];
            for (i, ring) in self.incident.iter().enumerate() {
                if !ring.is_empty() {
                    let (lo, hi) = &mut bounds[self.features[i].component];
                    *lo = (*lo).min(points[i]);
                    *hi = (*hi).max(points[i]);
                }
            }
            for (component, (lo, hi)) in self.components.iter().zip(bounds) {
                limits.push(features::span_limit(
                    distance_squared(lo, hi)?,
                    component.remaining,
                ));
            }
        }
        self.frames = frames;
        Ok(())
    }
}

pub(super) fn sample(src: &Source, poses: &[Pose]) -> Result<Vec<Vec<Frame>>> {
    let mut result = vec![];
    let mut start = vec![];
    for mesh in list(&src.doc, "meshes")? {
        start.push(result.len());
        result.resize_with(result.len() + list(mesh, "primitives")?.len(), Vec::new);
    }
    if list(&src.doc, "nodes")?.is_empty() {
        return Ok(result);
    }
    let changes = Changes::new();
    for pose in poses {
        let nodes = pose.nodes(src)?;
        let parents = Source::parent_index(&nodes)?;
        for (node, n) in nodes.iter().enumerate() {
            let Some(mesh) = n.get("mesh") else { continue };
            let mesh = number(mesh, "mesh")?;
            let instances = n["extensions"]
                .get("EXT_mesh_gpu_instancing")
                .map(|ext| collider::Instances::read(src, ext))
                .transpose()?;
            let mut world = Source::compose_world(&nodes, &parents, node)?;
            world.origin /= num(1000);
            for (primitive, p) in list(&src.doc["meshes"][mesh], "primitives")?
                .iter()
                .enumerate()
            {
                let frames = &mut result[start[mesh] + primitive];
                if n.get("skin").is_some() || !list(p, "targets")?.is_empty() {
                    if instances.is_some() {
                        return Err(unsupported(format!(
                            "node {node}: GPU instances with skin or morph LOD sampling"
                        )));
                    }
                    let mut geometry =
                        pose.evaluate_in(src, &changes, Key { node, primitive }, &nodes)?;
                    for point in &mut geometry.points {
                        *point /= num(1000);
                    }
                    frames.push(Frame::Deformed {
                        points: geometry.points,
                        limits: vec![],
                    });
                } else if let Some(instances) = &instances {
                    for i in 0..instances.count {
                        frames.push(Frame::Rigid(Box::new(world * instances.transform(i)?)));
                    }
                } else {
                    frames.push(Frame::Rigid(Box::new(world)));
                }
            }
        }
    }
    Ok(result)
}
