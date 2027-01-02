use crate::fixed::*;
use crate::{
    error::{Error, Result},
    material::{Decal, HighSpec},
    mesh::{Mesh, Shape},
    scene::check_id,
};

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

// Templates carry unbound numbers until the referenced parts are built.
#[derive(Clone, Deserialize)]
pub struct Entry {
    pub part_id: String,
    pub parent: Option<String>,
    pub material: String,
    #[serde(flatten)]
    pub fields: serde_json::Value,
    #[serde(skip, default = "identity")]
    pub placement: Affine,
    #[serde(skip)]
    pub shared: Option<(String, String)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartSpec {
    translate: Option<V3>,
    rotate_deg: Option<V3>,
    #[serde(default = "unit_scale")]
    scale: V3,
    pub atlas: Option<String>,
    pub shape: Shape,
    #[serde(default)]
    pub cuts: Vec<crate::cut::Feature>,
    #[serde(default)]
    pub subtract: Vec<crate::solid::Difference>,
    pub decal: Option<Decal>,
    pub graduations: Option<crate::material::Graduations>,
    pub high: Option<HighSpec>,
    #[serde(default)]
    anchors: BTreeMap<String, AnchorSpec>,
    pub attach: Option<Attach>,
    orient: Option<Orient>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Orient {
    from: String,
    to: String,
}

pub fn port(s: &str, lookup: &impl Fn(&str) -> Result<Anchor>) -> Result<Anchor> {
    let name = s
        .strip_prefix('@')
        .ok_or_else(|| Error::new("invalid_port", format!("expected @part:anchor, got '{s}'")))?;
    lookup(name)
}
fn unit_scale() -> V3 {
    V3::splat(ONE)
}
fn identity() -> Affine {
    Affine::IDENTITY
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(untagged)]
enum AnchorSpec {
    Frame {
        origin: V3,
        normal: V3,
        tangent: Option<V3>,
    },
    Surface {
        triangle_index: usize,
        barycentric: [Q; 3],
        tangent: Option<V3>,
    },
}
#[derive(Clone, Copy, Serialize, Debug)]
pub struct Anchor {
    pub origin: V3,
    pub normal: V3,
    pub tangent: V3,
}
pub type Anchors = BTreeMap<String, Anchor>;

impl Anchor {
    pub fn opposing_error(self, other: Self) -> Q {
        (self.normal.normalize() + other.normal.normalize()).length()
    }
    pub fn frame(self, scale: V3) -> Affine {
        let x = (self.tangent * scale).normalize();
        let y = (self.normal / scale).normalize();
        Affine {
            basis: Matrix3([x, y, x.cross(y)]),
            origin: self.origin * scale,
        }
    }
    pub fn world(self, world: Affine, normal_matrix: Matrix3) -> Self {
        Self {
            origin: world.transform_point3(self.origin),
            normal: (normal_matrix * self.normal).normalize(),
            tangent: world.transform_vector3(self.tangent).normalize(),
        }
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attach {
    parent_anchor: String,
    self_anchor: String,
    #[serde(default)]
    offset: V3,
    #[serde(default)]
    twist_deg: Q,
    pub gap: Option<Q>,
}

fn tangent(n: V3) -> V3 {
    let axis = if n.x.abs() > (q(9) / q(10)) {
        -V3::Y
    } else {
        V3::X
    };
    (axis - n * n.dot(axis)).normalize()
}

impl PartSpec {
    pub fn organic(cage: crate::subdiv::Cage, atlas: Option<String>) -> Self {
        Self {
            translate: None,
            rotate_deg: None,
            scale: V3::splat(ONE),
            atlas,
            shape: Shape::Subdiv { cage },
            cuts: vec![],
            subtract: vec![],
            decal: None,
            graduations: None,
            high: None,
            anchors: BTreeMap::new(),
            attach: None,
            orient: None,
        }
    }
    pub fn stock(
        &self,
        machining: bool,
        placement: Affine,
        lookup: &impl Fn(&str) -> Result<Anchor>,
    ) -> Result<Mesh> {
        if let Shape::Sweep {
            route: Some(route),
            path: None,
            up: None,
            bend_segments: None,
            section,
        } = &self.shape
        {
            if self.translate.is_some()
                || self.rotate_deg.is_some()
                || self.attach.is_some()
                || self.orient.is_some()
                || self.scale != V3::splat(ONE)
                || placement != Affine::IDENTITY
            {
                return Err(Error::new(
                    "invalid_route",
                    "dual-port route already defines the complete world placement",
                ));
            }
            return route.build(section, lookup);
        }
        self.shape.stock(machining)
    }

    pub fn anchors(&self, mesh: &Mesh) -> Result<Anchors> {
        let (min, max) = mesh
            .positions
            .iter()
            .fold((V3::splat(Q::MAX), V3::splat(-Q::MAX)), |(a, b), &p| {
                (a.min(p), b.max(p))
            });
        let mut center = (min + max) * MID;
        // Even a three-sided cylinder must mount concentrically on its shaft.
        if matches!(
            self.shape,
            Shape::Sphere { .. }
                | Shape::Cone { .. }
                | Shape::Cylinder { .. }
                | Shape::Lathe { .. }
        ) {
            center.x = ZERO;
            center.z = ZERO;
        }
        let mut result = Anchors::new();
        let mut insert = |name: &str, origin, normal| {
            result.insert(
                name.to_owned(),
                Anchor {
                    origin,
                    normal,
                    tangent: tangent(normal),
                },
            );
        };
        insert("center", center, V3::Y);
        insert("origin", V3::ZERO, V3::Y);
        for (name, normal) in [
            ("top", V3::Y),
            ("bottom", -V3::Y),
            ("+x", V3::X),
            ("-x", -V3::X),
            ("+y", V3::Y),
            ("-y", -V3::Y),
            ("+z", V3::Z),
            ("-z", -V3::Z),
        ] {
            let axis = normal.abs().max_position();
            let mut point = center;
            point[axis] = if normal[axis] > ZERO {
                max[axis]
            } else {
                min[axis]
            };
            insert(name, point, normal);
        }
        if let Shape::Lathe { profile, .. } = &self.shape {
            for (i, p) in profile.iter().enumerate() {
                insert(&format!("port.{i}"), V3::Y * p.y, V3::Y);
                insert(&format!("port.{i}.bottom"), V3::Y * p.y, -V3::Y);
            }
        }
        if let Shape::Loft { sections, .. } = &self.shape {
            for (i, s) in sections.iter().enumerate() {
                result.insert(format!("section.{i}"), s.anchor(crate::fixed::ONE));
            }
        }
        if let Some([first, last]) = mesh.ports {
            result.insert("start".into(), first);
            result.insert("end".into(), last);
        }
        for (name, a) in &self.anchors {
            check_id(name)?;
            let (origin, normal, axis) = match *a {
                AnchorSpec::Frame {
                    origin,
                    normal,
                    tangent,
                } => (origin, normal, tangent),
                AnchorSpec::Surface {
                    triangle_index,
                    barycentric: b,
                    tangent,
                } => {
                    let err = || {
                        Error::new(
                            "invalid_anchor",
                            format!("{name}: triangle {triangle_index} barycentric {b:?}"),
                        )
                    };
                    let t = mesh.triangles.get(triangle_index).ok_or_else(err)?;
                    if b.iter().any(|v| !(ZERO..=ONE).contains(v))
                        || (b.iter().copied().sum::<Q>() - ONE).abs() > ONE / q(100000)
                    {
                        return Err(err());
                    }
                    let interpolate =
                        |values: [V3; 3]| (0..3).map(|k| values[k] * b[k]).sum::<V3>();
                    (
                        interpolate(t.indices.map(|v| mesh.positions[v as usize])),
                        interpolate(t.normals).normalize(),
                        tangent,
                    )
                }
            };
            let x = axis.unwrap_or_else(|| tangent(normal));
            if !origin.is_finite()
                || !normal.is_normalized()
                || !x.is_normalized()
                || x.dot(normal).abs() > (q(1) / q(100000u128))
            {
                return Err(Error::new(
                    "invalid_anchor",
                    format!(
                        "anchor '{name}' requires a finite origin and orthonormal normal and tangent"
                    ),
                ));
            }
            if result
                .insert(
                    name.clone(),
                    Anchor {
                        origin,
                        normal,
                        tangent: x,
                    },
                )
                .is_some()
            {
                return Err(Error::new(
                    "duplicate_anchor",
                    format!("'{name}' shadows a built-in anchor"),
                ));
            }
        }
        Ok(result)
    }

    pub fn local(
        &self,
        own: &Anchors,
        parent: Option<&Anchors>,
        parent_world: Affine,
        lookup: &impl Fn(&str) -> Result<Anchor>,
    ) -> Result<Affine> {
        if !self.scale.is_finite() || self.scale.min_element() <= ZERO {
            return Err(Error::new(
                "invalid_transform",
                "expected finite strictly positive scale",
            ));
        }
        let local = if matches!(self.shape, Shape::Sweep { route: Some(_), .. }) {
            parent_world.inverse()
        } else if let Some(o) = &self.orient {
            if self.translate.is_some()
                || self.rotate_deg.is_some()
                || self.attach.is_some()
                || self.scale != V3::splat(ONE)
            {
                return Err(Error::new(
                    "invalid_orient",
                    "orient defines a rigid placement",
                ));
            }
            let from = port(&o.from, lookup)?;
            let to = port(&o.to, lookup)?;
            let axis = (to.origin - from.origin).normalize();
            let x = axis.cross(from.tangent).cross(axis).normalize();
            if !x.is_finite() {
                return Err(Error::new(
                    "invalid_orient",
                    "coincident ports or start tangent parallel to axis",
                ));
            }
            parent_world.inverse()
                * Affine {
                    basis: Matrix3([x, axis, x.cross(axis)]),
                    origin: from.origin,
                }
        } else if let Some(a) = &self.attach {
            let parent =
                parent.ok_or_else(|| Error::new("missing_parent", "attach requires parent"))?;
            if self.translate.is_some()
                || self.rotate_deg.is_some()
                || !a.offset.is_finite()
                || !a.twist_deg.is_finite()
            {
                return Err(Error::new(
                    "invalid_attach",
                    "attach replaces translate and rotate_deg, offset and twist_deg must be finite",
                ));
            }
            let base = parent.get(&a.parent_anchor).ok_or_else(|| {
                Error::new(
                    "missing_anchor",
                    format!("unknown parent_anchor '{}'", a.parent_anchor),
                )
            })?;
            let child = own.get(&a.self_anchor).ok_or_else(|| {
                Error::new(
                    "missing_anchor",
                    format!("unknown self_anchor '{}'", a.self_anchor),
                )
            })?;
            // Tangents coincide at zero twist and the mating normals oppose.
            // Apply the local scale before constructing the moving frame.
            base.frame(unit_scale())
                * Affine::from_translation(a.offset)
                * Affine::from_axis_angle(V3::Y, a.twist_deg.to_radians())
                * Affine::from_scale(V3::new(ONE, -ONE, -ONE))
                * child.frame(self.scale).inverse()
                * Affine::from_scale(self.scale)
        } else {
            let t = self.translate.unwrap_or(V3::ZERO);
            let r = self.rotate_deg.unwrap_or(V3::ZERO);
            if !r.is_finite() || !t.is_finite() {
                return Err(Error::new(
                    "invalid_transform",
                    "expected finite translation and angles",
                ));
            }
            Affine::placement(t, r) * Affine::from_scale(self.scale)
        };
        Ok(local)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Axis {
    X,
    Y,
    Z,
}
impl Axis {
    fn unit(&self) -> V3 {
        match self {
            Self::X => V3::X,
            Self::Y => V3::Y,
            Self::Z => V3::Z,
        }
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Array {
    Linear {
        count: u32,
        step: V3,
    },
    Circular {
        count: u32,
        axis: Axis,
        #[serde(default)]
        start_deg: Q,
        #[serde(default)]
        rise: Q,
    },
    Mirror {
        axis: Axis,
    },
}
impl Array {
    fn placements(&self) -> Result<Vec<Affine>> {
        let count = match self {
            Self::Linear { count, step } if step.is_finite() && *step != V3::ZERO => *count,
            Self::Circular {
                count,
                start_deg,
                rise,
                ..
            } if start_deg.is_finite() && rise.is_finite() => *count,
            Self::Mirror { axis } => {
                return Ok(vec![
                    Affine::IDENTITY,
                    Affine::from_scale(V3::splat(ONE) - axis.unit() * TWO),
                ]);
            }
            _ => {
                return Err(Error::new(
                    "invalid_array",
                    "expected finite array parameters and nonzero linear step",
                ));
            }
        };
        if !(2..=1024).contains(&count) {
            return Err(Error::new(
                "invalid_array",
                format!("count {count} outside 2..=1024"),
            ));
        }
        Ok((0..count)
            .map(|i| match self {
                Self::Linear { step, .. } => Affine::from_translation(*step * q(i)),
                Self::Circular {
                    axis,
                    start_deg,
                    rise,
                    ..
                } => {
                    let angle = start_deg.to_radians() + TAU * q(i) / q(count);
                    Affine::from_translation(axis.unit() * (*rise * q(i)))
                        * Affine::from_axis_angle(axis.unit(), angle)
                }
                Self::Mirror { .. } => unreachable!(),
            })
            .collect())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    #[serde(default)]
    translate: V3,
    id: String,
    template: String,
    #[serde(default)]
    share_mesh: bool,
    parent: Option<String>,
    attach: Option<serde_json::Value>,
    array: Option<Array>,
    #[serde(default)]
    materials: BTreeMap<String, String>,
}

pub fn expand(
    parts: &mut Vec<Entry>,
    templates: BTreeMap<String, Vec<Entry>>,
    instances: Vec<Instance>,
) -> Result<()> {
    for (name, body) in &templates {
        check_id(name)?;
        let ids: BTreeSet<_> = body.iter().map(|p| &p.part_id).collect();
        if ids.len() != body.len() || body.iter().filter(|p| p.parent.is_none()).count() != 1 {
            return Err(Error::new(
                "invalid_template",
                format!("{name}: expected unique IDs and one root"),
            ));
        }
        for p in body {
            check_id(&p.part_id)?;
            if let Some(id) = &p.parent
                && !ids.contains(id)
            {
                return Err(Error::new(
                    "missing_parent",
                    format!("{name}: unknown template parent '{id}'"),
                )
                .part(&p.part_id));
            }
        }
    }
    let mut names = BTreeSet::new();
    for instance in instances {
        check_id(&instance.id)?;
        if !instance.translate.is_finite()
            || instance.translate != V3::ZERO && instance.attach.is_some()
        {
            return Err(
                Error::new("invalid_instance", "translation requires a free root")
                    .part(&instance.id),
            );
        }
        if !names.insert(instance.id.clone()) {
            return Err(Error::new("duplicate_instance", instance.id));
        }
        let body = templates.get(&instance.template).ok_or_else(|| {
            Error::new(
                "missing_template",
                format!("{}: unknown template '{}'", instance.id, instance.template),
            )
        })?;
        for key in instance.materials.keys() {
            if !body.iter().any(|p| p.material == *key) {
                return Err(Error::new(
                    "missing_material",
                    format!("{}: unknown slot '{key}'", instance.id),
                ));
            }
        }
        let mats = match &instance.array {
            Some(array) => array.placements().map_err(|e| e.part(&instance.id))?,
            None => vec![Affine::IDENTITY],
        };
        for (i, matrix) in mats.into_iter().enumerate() {
            let prefix = if instance.array.is_some() {
                format!("{}.{i:02}", instance.id)
            } else {
                instance.id.clone()
            };
            for member in body {
                let mut p = member.clone();
                if instance.share_mesh {
                    p.shared = Some((instance.template.clone(), member.part_id.clone()));
                }
                p.part_id = format!("{prefix}.{}", member.part_id);
                if let Some(slot) = instance.materials.get(&p.material) {
                    p.material = slot.clone();
                }
                if let Some(id) = &member.parent {
                    p.parent = Some(format!("{prefix}.{id}"));
                } else {
                    p.parent = instance.parent.clone();
                    if instance.translate != V3::ZERO && p.fields.get("attach").is_some() {
                        return Err(
                            Error::new("invalid_instance", "cannot move an attached root")
                                .part(&instance.id),
                        );
                    }
                    p.placement = Affine::from_translation(instance.translate) * matrix;
                    if let Some(attach) = &instance.attach {
                        if p.fields.get("attach").is_some() {
                            return Err(Error::new(
                                "invalid_attach",
                                "attach specified on both instance and root",
                            )
                            .part(&p.part_id));
                        }
                        p.fields["attach"] = attach.clone();
                    }
                }
                parts.push(p);
            }
        }
    }
    Ok(())
}
