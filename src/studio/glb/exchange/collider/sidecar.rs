//! StrataWeave attachments. The fit's coordinates are in the unplaced prefab;
//! the runtime applies each prefab instance *after* the attachment node.
use super::*;
use source::Frame;

pub(super) struct Attachments {
    pub colliders: Vec<Value>,
    pub bindings: Vec<Value>,
    max_vertices: Option<usize>,
    max_triangles: Option<usize>,
}

impl Attachments {
    pub fn new(max_vertices: Option<usize>, max_triangles: Option<usize>) -> Self {
        Self {
            colliders: vec![],
            bindings: vec![],
            max_vertices,
            max_triangles,
        }
    }

    pub fn append(&mut self, frame: &Frame, kind: Kind, shape: &Value) -> Result<()> {
        let start = self.colliders.len();
        let mut name = format!("node:{}", frame.node);
        if let Some((i, _)) = frame.instance {
            name.push_str(&format!(":instance:{i}"));
        }
        let mut emit = |mut item: Value, name: String| {
            item["name"] = Value::String(name);
            item["node"] = json!(frame.anchor);
            self.colliders.push(item);
        };
        match kind {
            Kind::ConvexHull | Kind::StaticTriangleMesh => {
                let v = field(shape, "vertex_count")?;
                let t = field(shape, "triangle_count")?;
                if self.max_vertices.is_some_and(|max| v > max)
                    || self.max_triangles.is_some_and(|max| t > max)
                {
                    return Err(unsupported("StrataWeave collider references the source mesh, not a simplified proxy")
                        .details(json!({"node":frame.node,"mesh":frame.mesh,"vertices":v,"triangles":t,"max_vertices":self.max_vertices,"max_triangles":self.max_triangles})));
                }
                let mut item = match frame.instance {
                    Some((_, trs)) => trs.descriptor(),
                    None => json!({}),
                };
                item["type"] = if kind == Kind::ConvexHull {
                    json!("convex_hull")
                } else {
                    json!("triangle_mesh")
                };
                item["mesh"] = json!(frame.mesh);
                emit(item, name);
            }
            Kind::Box | Kind::Compound => {
                let inverse = frame.world.basis.inverse();
                let (rotation, scale) = axes(inverse.0)?;
                let descriptor = |part: &Value| -> Result<Value> {
                    let lo = V3::deserialize(&part["min_m"]).map_err(error)?;
                    let hi = V3::deserialize(&part["max_m"]).map_err(error)?;
                    let half = (hi - lo) * MID;
                    let translation = inverse * (lo + half - frame.world.origin);
                    let extents = half * scale;
                    if !translation.is_finite()
                        || !extents.is_finite()
                        || extents.min_element() <= ZERO
                    {
                        return Err(error("box outside local fixed-point range"));
                    }
                    Ok(
                        json!({"type":"box","translation":translation,"rotation":rotation,"half_extents":extents}),
                    )
                };
                if kind == Kind::Compound {
                    for (index, part) in array(&shape["parts"])?.iter().enumerate() {
                        emit(descriptor(part)?, format!("{name}:part:{index}"));
                    }
                } else {
                    emit(descriptor(shape)?, name);
                }
            }
            Kind::Sphere | Kind::Capsule => emit(rounded(frame.world, kind, shape)?, name),
        }
        self.bindings.push(json!({"source_node":frame.node,"node":frame.anchor,"first_collider":start,
            "collider_count":self.colliders.len()-start,"default_pose_only":frame.default_pose_only}));
        Ok(())
    }
}

// Columns must be a rotation times a diagonal scale. A mirror on X is
// immaterial to these symmetric analytic shapes, so keep the rotation proper.
// Test the reconstructed unit frame, not unnormalised dot products which
// could hide shear at small scales. The tolerance is dimensionless.
fn axes(columns: [V3; 3]) -> Result<(V4, V3)> {
    let scale = V3::from_array(columns.map(V3::length));
    if !scale.is_finite() || scale.min_element() <= ZERO {
        return Err(error("singular or out-of-range collider frame"));
    }
    let mut unit = std::array::from_fn(|i| columns[i] / scale[i]);
    if Matrix3(unit).determinant() < ZERO {
        unit[0] = -unit[0];
    }
    let rotation = Rotation(unit).quaternion().normalize();
    let reconstructed =
        Affine::from_scale_rotation_translation(V3::splat(ONE), rotation, V3::ZERO)?;
    let tolerance = ONE / num(1_000_000_000) / num(1_000_000_000);
    if !reconstructed.is_finite()
        || !reconstructed.abs_diff_eq(
            Affine {
                basis: Matrix3(unit),
                origin: V3::ZERO,
            },
            tolerance,
        )
    {
        return Err(unsupported(
            "shear in collider frame cannot be represented exactly by local TRS",
        ));
    }
    Ok((rotation, scale))
}

fn rounded(world: Affine, kind: Kind, shape: &Value) -> Result<Value> {
    let inverse = world.basis.inverse();
    let radius = Q::deserialize(&shape["radius_m"]).map_err(error)?;
    let (center, mut item, scale) = if kind == Kind::Capsule {
        let a = V3::deserialize(&shape["start_m"]).map_err(error)?;
        let z = V3::deserialize(&shape["end_m"]).map_err(error)?;
        let delta = z - a;
        let axis = delta.max_position();
        let height = delta[axis];
        if height <= ZERO {
            return Err(error("capsule cylinder must have positive height"));
        }
        // The fitter uses a world principal axis. StrataWeave uses +Y and
        // measures the straight section only, excluding the two hemispheres.
        // Axial symmetry leaves the radial orientation free. If a local
        // axis already points along the segment, retain the node's radial
        // axes: a roll about that axis needn't introduce inverse shear.
        let (mut columns, axial) = if let Some(i) = world
            .basis
            .0
            .iter()
            .position(|v| v.cross(V3::AXES[axis]) == V3::ZERO)
        {
            let (_, stretch) = axes(world.basis.0)?;
            (std::array::from_fn(|k| V3::AXES[k] / stretch[k]), i)
        } else {
            (inverse.0, axis)
        };
        columns.swap(1, axial);
        let (rotation, scale) = axes(columns)?;
        (
            a + delta * MID,
            json!({"type":"capsule","rotation":rotation,"height":height}),
            scale,
        )
    } else {
        // Spheres have no preferred orientation. Undo node stretch in its
        // principal frame, even when the nonuniform node itself is rotated.
        let (_, stretch) = axes(world.basis.0)?;
        let center = V3::deserialize(&shape["center_m"]).map_err(error)?;
        (
            center,
            json!({"type":"sphere"}),
            V3::from_array(stretch.to_array().map(Q::recip)),
        )
    };
    let translation = inverse * (center - world.origin);
    if !translation.is_finite() || !scale.is_finite() || scale.min_element() <= ZERO {
        return Err(error("rounded collider outside local fixed-point range"));
    }
    item["translation"] = json!(translation);
    item["radius"] = json!(radius);
    // Retaining the inverse stretch on the descriptor makes the combined
    // world transform orthonormal; no ellipsoid or approximate radius.
    item["scale"] = json!(scale);
    Ok(item)
}
