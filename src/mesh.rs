pub(crate) use crate::stock::count;
use crate::{
    bevel::Bevel,
    error::{Error, Result},
    lathe::ProfilePoint,
    scene::Bounds,
};
use crate::{
    fixed::*,
    stock::{self, extrude, frustum, positive, sphere, triangulate},
};

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Import {
        #[serde(flatten)]
        source: Box<crate::import::Source>,
    },
    BmeshSkeleton {
        #[serde(flatten)]
        skeleton: Box<crate::bmesh::Skeleton>,
    },
    Heightfield {
        #[serde(flatten)]
        grid: Box<crate::relief::Height>,
    },
    VoxelField {
        #[serde(flatten)]
        grid: Box<crate::field_mesh::Volume>,
    },
    ControlCage {
        #[serde(flatten)]
        cage: Box<crate::subdiv::Cage>,
    },
    ParametricSurface {
        #[serde(flatten)]
        patch: Box<crate::parametric::Patch>,
    },
    GeneralizedSweep {
        #[serde(flatten)]
        sweep: Box<crate::sweep::Generalized>,
    },
    Helix {
        #[serde(flatten)]
        helix: Box<crate::sweep::Helix>,
    },
    Ffd {
        source: Box<Shape>,
        displacements: Vec<Vec<Vec<crate::fixed::V3>>>,
    },
    Csg {
        op: crate::solid::Operation,
        left: Box<Shape>,
        right: Box<Shape>,
        #[serde(default)]
        translate: V3,
        #[serde(default)]
        rotate_deg: V3,
    },
    PlasterCast {
        auricle: bool,
    },
    Membrane {
        center_mm: V3,
        radius_mm: Q,
        open_deg: Q,
    },
    Fitted {
        #[serde(flatten)]
        pattern: Box<crate::wrap::Wrap>,
    },
    Panel {
        #[serde(flatten)]
        pattern: Box<crate::panel::Pattern>,
    },
    Sdf {
        #[serde(flatten)]
        model: Box<crate::sdf::Model>,
    },
    Subdiv {
        cage: crate::subdiv::Cage,
    },
    Box {
        size: V3,
        bevel: Option<Bevel>,
    },
    Cylinder {
        radius: Q,
        height: Q,
        segments: u32,
        wall: Option<Q>,
        bevel: Option<Bevel>,
        socket: Option<crate::bevel::Socket>,
    },
    Sphere {
        radius: Q,
        segments: u32,
        rings: u32,
    },
    Cone {
        radius: Q,
        #[serde(default)]
        top_radius: Q,
        height: Q,
        segments: u32,
        wall: Option<Q>,
    },
    Extrude {
        points: Vec<V2>,
        height: Q,
        bevel: Option<Bevel>,
    },
    #[serde(alias = "revolve")]
    Lathe {
        profile: Vec<ProfilePoint>,
        segments: u32,
        #[serde(default = "default_fillet_segments")]
        fillet_segments: u32,
    },
    #[serde(alias = "multi_section_loft")]
    Loft {
        sections: Vec<crate::loft::Station>,
        segments: u32,
        steps: u32,
    },
    Sweep {
        path: Option<Vec<crate::sweep::Knot>>,
        up: Option<crate::fixed::V3>,
        section: crate::sweep::Section,
        bend_segments: Option<u32>,
        route: Option<Box<crate::sweep::Route>>,
    },
}

fn default_fillet_segments() -> u32 {
    4
}

// One index per topological vertex, one normal per face corner. A cap and a
// smooth side share an edge even though they have different shading normals.
#[derive(Debug, PartialEq, Clone)]
pub struct Triangle {
    pub indices: [u32; 3],
    pub normals: [V3; 3],
    pub machined: bool,
    // One-based longitudinal surface of a loft. A UV seam or a change
    // in curvature along this surface does not introduce another land.
    pub panel: u8,
    // Zero denotes the blank. Positive values index the machining report.
    pub feature: u32,
}

#[derive(Default, Debug, Clone)]
pub struct Mesh {
    pub support: Option<String>,
    pub glide: Option<(V3, Q)>,
    pub positions: Vec<V3>,
    pub ports: Option<[crate::assembly::Anchor; 2]>,
    pub route: serde_json::Value,
    pub edit_metrics: Vec<serde_json::Value>,
    // Metric warp/weft coordinates before conformal packing.
    pub panel_uv: Vec<[V2; 3]>,
    pub stitches: Vec<[Q; 3]>,
    pub hair: Option<crate::hair::Data>,
    pub sdf: Option<crate::sdf::Metrics>,
    // For each developed strip, its starting arc length and circumference.
    pub strips: Vec<(Q, Q)>,
    pub triangles: Vec<Triangle>,
    // Sweep coordinates emitted while the generating curve is still known.
    pub charts: Vec<(u32, [V2; 3])>,
}

impl Mesh {
    pub fn project_charts(&mut self, shape: &Shape) {
        if self.charts.is_empty() {
            self.charts = self
                .triangles
                .iter()
                .map(|t| crate::uv::project(shape, self, t))
                .collect();
        }
    }

    // The renderer still stores transformed positions at the legacy boundary.
    // Recompute the geometric invariants on those values using Q127.128.
    pub fn inspect(&self, world: Affine, normal_matrix: Matrix3) -> Result<(Bounds, Q, Q, usize)> {
        let _perf = crate::perf::span("mesh_inspect_ns");
        let compact_world = Affine {
            origin: world.origin.stored_position(),
            basis: Matrix3(world.basis.0.map(V3::stored_position)),
        };
        let positions: Vec<_> = self
            .positions
            .iter()
            .map(|&p| world.transform_point3(p))
            .collect();
        let stored: Vec<_> = self
            .positions
            .iter()
            .map(|&p| {
                compact_world
                    .transform_point3(p.stored_position())
                    .stored_position()
            })
            .collect();
        // For each vertex i, an oriented face (i,j,k) gives a link j -> k.
        // Exactly one cycle per vertex proves both opposite edge pairing
        // and vertex manifoldness (including pinched vertices).
        let mut links = vec![BTreeMap::new(); positions.len()];
        let normal_limit = ONE / q(10000u128);
        let mut volume6 = ZERO;
        let (mut aspect, mut worst) = (ZERO, 0);
        let parity = world.basis.determinant().signum();
        let transform = normal_matrix;
        let origin = positions[0];
        for (face, tri) in self.triangles.iter().enumerate() {
            let [a, b, c] = tri.indices.map(|i| positions[i as usize] - origin);
            let raw_cross = (b - a).cross(c - a);
            let cross = raw_cross * parity;
            let [x, y, z] = tri.indices.map(|i| stored[i as usize]);
            let compact = (y - x).cross(z - x) * parity;
            if !compact.is_finite()
                || compact.length_squared() == ZERO
                || !cross.is_finite()
                || cross.length_squared() == ZERO
            {
                return Err(Error::new(
                    "degenerate_triangle",
                    format!(
                        "face {face} {:?} has zero or non-finite world area",
                        tri.indices
                    ),
                ));
            }
            volume6 += a.dot(cross);
            // Valid parity is +/-1. Keep the original unscaled cross for
            // the aspect test even when a determinant overflows.
            let ratio = a
                .distance_squared(b)
                .max(b.distance_squared(c))
                .max(c.distance_squared(a))
                / raw_cross.length();
            if !ratio.is_finite() {
                return Err(Error::new(
                    "precision_unverified",
                    format!("face {face} exceeds fixed-point range"),
                ));
            }
            if ratio > aspect {
                aspect = ratio;
                worst = face;
            }
            let mut previous = None;
            for k in 0..3 {
                let n = tri.normals[k];
                let (normal, deviation) = match previous {
                    Some((key, value)) if key == n => value,
                    _ => {
                        let value = (
                            (transform * n).normalize(),
                            (n.length_squared() - ONE).abs(),
                        );
                        previous = Some((n, value));
                        value
                    }
                };
                if deviation > normal_limit
                    || !normal.is_finite()
                    || normal.dot(cross) <= ZERO
                    || normal.dot(compact) <= ZERO
                {
                    return Err(Error::new(
                        "invalid_normal",
                        format!(
                            "face {face}, corner {k}: {n} is non-unit, invalid or reversed at {:?}",
                            positions[tri.indices[k] as usize]
                        ),
                    ));
                }
                let (i, j) = (tri.indices[k], tri.indices[(k + 1) % 3]);
                if links[i as usize]
                    .insert(j, tri.indices[(k + 2) % 3])
                    .is_some()
                {
                    return Err(Error::new(
                        "invalid_edge",
                        format!("face {face}: repeated directed edge {i}->{j}"),
                    ));
                }
            }
        }
        for (i, mut link) in links.into_iter().enumerate() {
            let (start, mut next) = link
                .pop_first()
                .ok_or_else(|| Error::new("invalid_vertex", format!("unused vertex {i}")))?;
            while next != start {
                next = link.remove(&next).ok_or_else(|| {
                    Error::new(
                        "invalid_edge",
                        format!("edge {next}->{i} is missing its reverse"),
                    )
                })?;
            }
            if !link.is_empty() {
                return Err(Error::new(
                    "non_manifold_vertex",
                    format!("disconnected face fans at vertex {i}"),
                ));
            }
        }
        if volume6 <= ZERO || !volume6.is_finite() {
            return Err(Error::new(
                "invalid_volume",
                format!(
                    "expected outward solid, signed volume {}",
                    volume6 / (q(60) / q(10))
                ),
            ));
        }
        Ok((
            Bounds::from_points(positions.into_iter()),
            volume6 / (q(60) / q(10)),
            aspect,
            worst,
        ))
    }

    pub fn triangle(&mut self, indices: [u32; 3], normals: [V3; 3]) {
        self.triangles.push(Triangle {
            indices,
            normals,
            machined: false,
            panel: 0,
            feature: 0,
        });
    }

    pub fn mapped(&mut self, indices: [u32; 3], normals: [V3; 3], key: u32, uv: [V2; 3]) {
        self.triangle(indices, normals);
        self.charts.push((key, uv));
    }
}

impl Shape {
    pub fn build(&self) -> Result<Mesh> {
        self.stock(false)
    }

    pub fn stock(&self, machining: bool) -> Result<Mesh> {
        let _perf = crate::perf::span("stock_ns");
        match *self {
            Self::Import { ref source } => source.build(),
            Self::BmeshSkeleton { ref skeleton } => skeleton.build(),
            Self::Heightfield { ref grid } => surface(grid.build()?),
            Self::VoxelField { ref grid } => grid.build(),
            Self::ControlCage { ref cage } => cage.build(),
            Self::ParametricSurface { ref patch } => surface(patch.build()?),
            Self::GeneralizedSweep { ref sweep } => sweep.build(),
            Self::Helix { ref helix } => helix.build(),
            Self::Ffd {
                ref source,
                ref displacements,
            } => deform(source, displacements),
            Self::Csg {
                op,
                ref left,
                ref right,
                translate,
                rotate_deg,
            } => crate::solid::combine(op, left, right, translate, rotate_deg),
            Self::PlasterCast { auricle } => crate::hair::cast::build(auricle),
            Self::Membrane {
                center_mm,
                radius_mm,
                open_deg,
            } => crate::wrap::membrane(center_mm, radius_mm, open_deg),
            Self::Fitted { .. } | Self::Panel { .. } => Err(Error::new(
                "invalid_panel",
                "panel requires a scene surface",
            )),
            Self::Sdf { ref model } => model.build(),
            Self::Subdiv { ref cage } => cage.build(),
            Self::Loft {
                ref sections,
                segments,
                steps,
            } => crate::loft::build(sections, segments, steps),
            Self::Sweep {
                path: Some(ref path),
                up: Some(up),
                ref section,
                bend_segments: Some(bend_segments),
                route: None,
            } => crate::sweep::build(path, up, section, bend_segments),
            Self::Sweep { .. } => Err(Error::new(
                "invalid_sweep",
                "expected path + up + bend_segments, or a route on an assembly part",
            )),
            Self::Box { size, bevel } => {
                for (axis, x) in ["size.x", "size.y", "size.z"]
                    .into_iter()
                    .zip(size.to_array())
                {
                    positive(axis, x)?;
                }
                let (x, z) = (size.x * MID, size.z * MID);
                let points = [
                    V2::new(-x, -z),
                    V2::new(x, -z),
                    V2::new(x, z),
                    V2::new(-x, z),
                ];
                surface(match bevel {
                    Some(b) => crate::bevel::prism(&points, size.y, b, machining),
                    None => extrude(&points, size.y, &[[0, 1, 2], [0, 2, 3]]),
                }?)
            }
            Self::Extrude {
                ref points,
                height,
                bevel,
            } => {
                positive("height", height)?;
                let caps = triangulate(points)?;
                surface(match bevel {
                    Some(b) => crate::bevel::prism(points, height, b, machining),
                    None => extrude(points, height, &caps),
                }?)
            }
            Self::Cylinder {
                radius,
                height,
                segments,
                wall,
                bevel,
                socket,
            } => surface(match (bevel, socket) {
                (None, None) => frustum(radius, radius, height, segments, wall),
                _ => crate::bevel::cylinder(radius, height, segments, wall, bevel, socket),
            }?),
            Self::Lathe {
                ref profile,
                segments,
                fillet_segments,
            } => surface(crate::lathe::build(profile, segments, fillet_segments)?),
            Self::Cone {
                radius,
                top_radius,
                height,
                segments,
                wall,
            } => surface(frustum(radius, top_radius, height, segments, wall)?),
            Self::Sphere {
                radius,
                segments,
                rings,
            } => surface(sphere(radius, segments, rings)?),
        }
    }
}

pub(crate) fn surface(s: stock::Surface) -> Result<Mesh> {
    let mut mesh = Mesh {
        positions: s.positions,
        triangles: s
            .triangles
            .into_iter()
            .map(|t| Triangle {
                indices: t.indices,
                normals: t.normals,
                machined: t.machined,
                panel: 0,
                feature: 0,
            })
            .collect(),
        charts: s.charts,
        ..Mesh::default()
    };
    for (first, n, y, sign) in s.machining_caps {
        crate::cut::cap(&mut mesh, first, n, y, sign)?;
    }
    Ok(mesh)
}

// Legacy meshes can own chart and rig data outside a stock surface.
fn deform(source: &Shape, cage: &[Vec<Vec<V3>>]) -> Result<Mesh> {
    let mut mesh = source.build()?;
    mesh.project_charts(source);
    let mut shape = stock::Surface {
        positions: std::mem::take(&mut mesh.positions),
        triangles: mesh
            .triangles
            .iter()
            .map(|t| stock::Face {
                indices: t.indices,
                normals: t.normals,
                machined: t.machined,
            })
            .collect(),
        ..stock::Surface::default()
    };
    crate::parametric::deform(&mut shape, cage)?;
    mesh.positions = shape.positions;
    for (t, f) in mesh.triangles.iter_mut().zip(shape.triangles) {
        t.normals = f.normals;
    }
    mesh.ports = None;
    mesh.strips.clear();
    Ok(mesh)
}
