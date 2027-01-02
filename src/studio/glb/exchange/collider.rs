//! Fit once in world metres. Standalone measurements are snapshots; only the
//! StrataWeave sidecar carries transforms relative to live glTF nodes.
use super::*;
use crate::contact::Solid;

mod fit;
mod hull;
mod mesh;
mod sidecar;
mod source;
pub(super) use source::Instances;

#[derive(Clone, Copy, Default, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    #[default]
    Box,
    Sphere,
    Capsule,
    ConvexHull,
    Compound,
    StaticTriangleMesh,
}

#[derive(Clone, Copy, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Usage {
    #[default]
    Static,
    Dynamic,
    Trigger,
    Query,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(default)]
    kind: Kind,
    #[serde(default)]
    usage: Usage,
    nodes: Option<Vec<usize>>,
    max_colliders: Option<usize>,
    max_parts: Option<usize>,
    max_vertices: Option<usize>,
    max_triangles: Option<usize>,
    max_error_m: Option<Q>,
    min_thickness_m: Option<Q>,
}

impl Options {
    fn parse(value: &Value) -> Result<Self> {
        if !value.is_object() || value.as_object().unwrap().values().any(Value::is_null) {
            return Err(error(
                "collision options require an object with non-null fields",
            ));
        }
        let o = Self::deserialize(value).map_err(error)?;
        if o.kind == Kind::StaticTriangleMesh && !matches!(o.usage, Usage::Static | Usage::Query) {
            return Err(unsupported(
                "static_triangle_mesh requires static or query usage",
            ));
        }
        if o.max_colliders == Some(0) || o.max_error_m.is_some_and(|m| m < ZERO) {
            return Err(error("expected max_colliders > 0 and max_error_m >= 0"));
        }
        if o.max_parts
            .is_some_and(|n| o.kind != Kind::Compound || n == 0)
        {
            return Err(error("max_parts must be positive and requires compound"));
        }
        if o.min_thickness_m
            .is_some_and(|m| !matches!(o.kind, Kind::Box | Kind::Compound) || m <= ZERO)
        {
            return Err(error(
                "min_thickness_m must be positive and requires box or compound",
            ));
        }
        if o.max_vertices.is_some() || o.max_triangles.is_some() {
            let (v, t) = match o.kind {
                Kind::ConvexHull => (4, 4),
                Kind::StaticTriangleMesh => (3, 1),
                _ => {
                    return Err(error(
                        "max_vertices and max_triangles require convex_hull or static_triangle_mesh",
                    ));
                }
            };
            if o.max_vertices.is_some_and(|n| n < v) || o.max_triangles.is_some_and(|n| n < t) {
                return Err(error(format!(
                    "expected max_vertices >= {v} and max_triangles >= {t}"
                )));
            }
        }
        Ok(o)
    }
}

type Triangle = [usize; 3];

#[derive(Default)]
struct Surface {
    vertices: Vec<V3>,
    faces: Vec<Triangle>,
}

impl Surface {
    fn tree(&self) -> Solid {
        Solid::indexed(&self.vertices, self.faces.iter().copied().enumerate(), ONE)
    }

    fn samples(&self) -> impl Iterator<Item = V3> + '_ {
        self.vertices
            .iter()
            .copied()
            .chain(self.faces.iter().map(|&f| {
                let [a, b, c] = f.map(|i| self.vertices[i]);
                a + ((b - a) + (c - a)) / num(3)
            }))
    }

    fn mesh_collider(&self, shape: &Self, simplified: bool) -> Result<(Value, Q)> {
        let forward = deviation(self.samples(), &shape.tree())?;
        let reverse = deviation(shape.samples(), &self.tree())?;
        Ok((shape.mesh_json(simplified), forward.max(reverse)))
    }

    fn mesh_json(&self, simplified: bool) -> Value {
        json!({"vertices_m":self.vertices,"triangles":self.faces,"vertex_count":self.vertices.len(),
            "triangle_count":self.faces.len(),"simplified":simplified})
    }
}

fn finite(x: Q) -> Result<Q> {
    if x.is_finite() {
        Ok(x)
    } else {
        Err(error("collision metric outside fixed-point range"))
    }
}

fn deviation(samples: impl Iterator<Item = V3>, tree: &Solid) -> Result<Q> {
    let mut worst = ZERO;
    for p in samples {
        worst = worst.max(finite(p.distance_squared(tree.closest_surface(p)))?);
    }
    Ok(worst.sqrt())
}

pub(super) fn generate(src: &Source, options: &Value) -> Result<Value> {
    measure(src, &Options::parse(options)?, None)
}

pub(super) fn local(src: &Source, options: &Value) -> Result<Value> {
    let mut input = options.clone();
    let triangle_mesh = input["kind"] == "triangle_mesh";
    if triangle_mesh {
        input["kind"] = json!("static_triangle_mesh");
    }
    let mut o = Options::parse(&input)?;
    if triangle_mesh {
        input["kind"] = json!("triangle_mesh");
    }
    if !matches!(o.usage, Usage::Static) {
        return Err(unsupported(
            "StrataWeave has no per-collider usage; set prefab physics instead",
        ));
    }
    // The importer references the delivered mesh. Measure the complete shape
    // and check its limits rather than contracting an unrelated report mesh.
    let mut local = sidecar::Attachments::new(o.max_vertices.take(), o.max_triangles.take());
    let mut report = measure(src, &o, Some(&mut local))?;
    if let Some(limit) = o.max_colliders
        && local.colliders.len() > limit
    {
        return Err(error(format!(
            "{} compound parts exceed max_colliders {limit}",
            local.colliders.len()
        ))
        .details(json!({"required_colliders":local.colliders.len(),"max_colliders":limit})));
    }
    let world = report["colliders"].take();
    report["world_colliders"] = world;
    report["colliders"] = Value::Array(local.colliders);
    report["bindings"] = Value::Array(local.bindings);
    report["options"] = input;
    Ok(report)
}

fn measure(
    src: &Source,
    o: &Options,
    mut local: Option<&mut sidecar::Attachments>,
) -> Result<Value> {
    let mut colliders = Vec::new();
    let mut worst = ZERO;
    let mut triangles = 0usize;
    let mut shapes = 0usize;
    source::visit(src, o, local.is_some(), |frame, surface| {
        let node = frame.node;
        let mesh = frame.mesh;
        let instance = frame.instance.map(|(id, _)| id);
        let result = match o.kind {
            Kind::ConvexHull => hull::generate(&surface, o),
            Kind::StaticTriangleMesh => mesh::generate(&surface, o),
            _ => fit::generate(&surface, o),
        };
        let (mut shape, measured) = result.map_err(|mut e| {
            e.message = format!("node {node}, instance {instance:?}: {}", e.message);
            e
        })?;
        if let Some(limit) = o.max_error_m
            && measured > limit
        {
            return Err(error(format!("node {node}: collision error {measured} m exceeds {limit} m"))
                .details(json!({"node":node,"instance":instance,"kind":o.kind,"error_m":measured,"max_error_m":limit})));
        }
        if let Some(attachments) = &mut local {
            attachments
                .append(&frame, o.kind, &shape)
                .map_err(|mut e| {
                    e.message = format!("node {node}, instance {instance:?}: {}", e.message);
                    e
                })?;
        }
        worst = worst.max(measured);
        triangles += surface.faces.len();
        shapes += shape["parts"].as_array().map_or(1, Vec::len);
        shape["kind"] = json!(o.kind);
        shape["usage"] = json!(o.usage);
        shape["node"] = json!(node);
        shape["mesh"] = json!(mesh);
        if let Some(id) = instance {
            shape["instance"] = json!(id);
        }
        shape["space"] = json!("world");
        shape["source_triangles"] = json!(surface.faces.len());
        shape["error_m"] = json!(measured);
        colliders.push(shape);
        Ok(())
    })?;
    let mut result = json!({"units":"m","space":"world","pose":"default",
        "source_triangles":triangles,"collider_count":colliders.len(),"shape_count":shapes,
        "max_error_m":worst,"error_metric":"bidirectional_surface_samples",
        "source_modified":false});
    result["colliders"] = Value::Array(colliders);
    Ok(result)
}
