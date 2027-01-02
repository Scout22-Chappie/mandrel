use crate::compute::{self, Bindings, Engine};
use crate::{
    cli::Adapter,
    d3d::{compile_group, image_desc, texture},
    error::{Error, Result},
    maps,
    material::{fingerprint, linear},
    scene::{Part, Scene},
    stencil,
    trace::Tree,
};
use crate::{
    fixed::Q,
    gpu_fixed::{Wide, pack, rows, scalar},
};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

const COMMON_SHADER: &str = concat!(
    include_str!("material_root.hlsl"),
    include_str!("wide.hlsl"),
    include_str!("textile.hlsl"),
    include_str!("noise.hlsl"),
    include_str!("channel.hlsl"),
    include_str!("screen_math.hlsl"),
    include_str!("angle.hlsl"),
    include_str!("sample_uv.hlsl"),
    include_str!("graph_math.hlsl"),
    include_str!("binary.hlsl"),
    include_str!("bake_streams.hlsl"),
    include_str!("ray.hlsl")
);

// Keep the mechanical shader and its content-addressed maps independent.
pub fn compute_source(scene: &Scene) -> std::borrow::Cow<'static, [u8]> {
    let base = solid_shader(scene);
    if !scene.groomed() {
        return base;
    }
    [base.as_ref(), FIBER_SHADER.as_bytes()].concat().into()
}
// Reuse UV addressing, 2x2 integration, padding and readback. Specialize
// the sampling kernel because a ribbon has no back-wall thickness ray.
const FIBER_SHADER: &str = concat!(
    include_str!("material_root.hlsl"),
    "#define RIBBON 1\n",
    include_str!("wide.hlsl"),
    include_str!("textile.hlsl"),
    include_str!("noise.hlsl"),
    include_str!("channel.hlsl"),
    include_str!("screen_math.hlsl"),
    include_str!("sample_uv.hlsl"),
    include_str!("graph_math.hlsl"),
    include_str!("binary.hlsl"),
    include_str!("bake_streams.hlsl"),
    include_str!("ray.hlsl"),
    include_str!("hair/fiber.hlsl"),
    include_str!("hair/atlas.hlsl"),
    include_str!("integrate.hlsl")
);
fn solid_shader(scene: &Scene) -> std::borrow::Cow<'static, [u8]> {
    let mut base = surface_shader(scene);
    let linear = scene.bake.as_ref().is_some_and(|b| b.precision.is_some());
    if linear {
        base = [b"#define LINEAR_MASTER 1\n".as_slice(), base.as_ref()]
            .concat()
            .into();
        if scene.materials.iter().any(|m| m.alpha_map()) {
            base = [b"#define PREMULTIPLY 1\n".as_slice(), base.as_ref()]
                .concat()
                .into();
        }
    }
    if linear || scene.materials.iter().any(|m| m.directional()) {
        base = [b"#define FLOW_MAP 1\n".as_slice(), base.as_ref()]
            .concat()
            .into();
    }
    if scene.graph.code.is_empty() {
        return base;
    }
    [
        b"#define GRAPH_EXECUTION 1\n".as_slice(),
        base.as_ref(),
        include_bytes!("graph_noise.hlsl"),
        include_bytes!("graph_filter.hlsl"),
        include_bytes!("graph_nodes.hlsl"),
        include_bytes!("graph.hlsl"),
        scene.graph.code.as_bytes(),
    ]
    .concat()
    .into()
}
#[derive(Default)]
struct Profiles {
    organic: bool,
    cloth: bool,
    laminate: bool,
    tissue: bool,
    fauna: bool,
    mixed: bool,
    groom: bool,
}
impl Profiles {
    fn for_scene(scene: &Scene) -> Self {
        use crate::material::Pattern;
        let patterns = || {
            scene
                .materials
                .iter()
                .filter_map(|m| m.finish.as_ref().map(|f| f.pattern))
        };
        let organic = scene
            .materials
            .iter()
            .any(|m| !m.fiber() && m.finish.as_ref().is_some_and(|f| f.pattern as u32 >= 10));
        let cloth = scene.parts.iter().any(|p| p.cloth.is_some());
        let laminate = patterns().any(|kind| (17..=22).contains(&(kind as u32)));
        let tissue = patterns().any(|kind| matches!(kind, Pattern::Dermis | Pattern::Stroma));
        let fauna = patterns().any(|kind| kind as u32 >= 27);
        Self {
            organic,
            cloth,
            laminate,
            tissue,
            fauna,
            mixed: (fauna || tissue) && (scene.sculpted() || cloth),
            groom: scene.groomed(),
        }
    }
    // Each feature adds a complete, typed kernel. There is no substitution
    // inside expressions or outside the declared material domains.
    fn source(&self) -> Vec<u8> {
        let mut src = String::from(COMMON_SHADER);
        for (active, flag, body) in [
            (
                self.organic,
                "ORGANIC",
                concat!(include_str!("skin.hlsl"), include_str!("organic.hlsl")),
            ),
            (self.cloth || self.laminate, "TEXTILE", ""),
            (
                self.cloth,
                "KNIT",
                concat!(
                    include_str!("cloth.hlsl"),
                    include_str!("cloth_sample.hlsl")
                ),
            ),
            (
                self.laminate,
                "LAMINATE",
                concat!(
                    include_str!("laminate.hlsl"),
                    include_str!("laminate_sample.hlsl")
                ),
            ),
            (
                self.tissue,
                "TISSUE",
                include_str!("human/portrait/tissue.hlsl"),
            ),
            (self.fauna, "FAUNA", include_str!("scales.hlsl")),
            (self.mixed, "MIXED", ""),
            (self.groom, "GROOM", ""),
        ] {
            if active {
                src.push_str("\n#define ");
                src.push_str(flag);
                src.push_str(" 1\n");
                src.push_str(body);
            }
        }
        src.push('\n');
        src.push_str(include_str!("bake.hlsl"));
        src.push_str(include_str!("integrate.hlsl"));
        src.into_bytes()
    }
}
pub(crate) fn surface_shader(scene: &Scene) -> std::borrow::Cow<'static, [u8]> {
    Profiles::for_scene(scene).source().into()
}
#[cfg(all(test, feature = "hardware-tests"))]
#[test]
fn hardware_textile_and_ribbon() {
    let adapter = Adapter::Hardware;
    let (gpu, engine) = Engine::new(adapter).unwrap();
    assert!(gpu.info.actual == adapter);
    eprintln!("textile and ribbon device {}", gpu.info.name);
    let textile = Profiles {
        organic: true,
        cloth: true,
        laminate: true,
        ..Default::default()
    }
    .source();
    std::thread::scope(|scope| {
        let ribbon = scope.spawn(|| compute::compile(FIBER_SHADER.as_bytes(), "ribbon_texel"));
        let fabric = compute::compile(&textile, "bake_texel").unwrap();
        engine.program(&ribbon.join().unwrap().unwrap()).unwrap();
        engine.program(&fabric).unwrap();
    });
}

#[repr(C)]
struct Face<T = Q> {
    pos_u: [[T; 4]; 3],
    normal_v: [[T; 4]; 3],
    tangent: [[T; 4]; 3],
    bend: [T; 3],
    part: u32,
    first_crease: u32,
    crease_count: u32,
    grip: T,
    curvature: T,
    bright_cut: T,
    recess: u32,
    yarn: [[T; 2]; 3],
    grad_u: [T; 3],
    grad_v: [T; 3],
    du: [T; 3],
    dv: [T; 3],
    geometric: [T; 3],
    texel: [u32; 2],
}
impl Face {
    fn upload(self) -> Result<Face<Wide>> {
        Ok(Face {
            pos_u: rows(self.pos_u)?,
            normal_v: rows(self.normal_v)?,
            tangent: rows(self.tangent)?,
            bend: pack(self.bend)?,
            part: self.part,
            first_crease: self.first_crease,
            crease_count: self.crease_count,
            grip: scalar(self.grip)?,
            curvature: scalar(self.curvature)?,
            bright_cut: scalar(self.bright_cut)?,
            recess: self.recess,
            yarn: rows(self.yarn)?,
            grad_u: pack(self.grad_u)?,
            grad_v: pack(self.grad_v)?,
            du: pack(self.du)?,
            dv: pack(self.dv)?,
            geometric: pack(self.geometric)?,
            texel: self.texel,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Crease<T = Q> {
    origin: [T; 3],
    bend: T,
    delta: [T; 3],
    inverse_length2: T,
}
impl Crease {
    fn upload(self) -> Result<Crease<Wide>> {
        Ok(Crease {
            origin: pack(self.origin)?,
            bend: scalar(self.bend)?,
            delta: pack(self.delta)?,
            inverse_length2: scalar(self.inverse_length2)?,
        })
    }
}

// The three values correspond to the edges opposite each corner. Convex
// edges are positive and concave edges negative. Coplanar diagonals vanish.
type SurfaceBuffers = (Vec<Face<Wide>>, Vec<Crease<Wide>>);
fn surfaces(scene: &Scene) -> Result<SurfaceBuffers> {
    use crate::fixed::{RIGHT, V3, ZERO, q};
    let mut faces: Vec<Face> =
        Vec::with_capacity(scene.parts.iter().map(|p| p.mesh.triangles.len()).sum());
    let mut creases = Vec::new();
    for (id, (p, mapping)) in scene.parts.iter().zip(&scene.uv.parts).enumerate() {
        let shadow = crate::hair::shadow(scene, id);
        let radius = outer_radius(p);
        let ply_axis = if scene.materials[p.material]
            .finish
            .as_ref()
            .is_some_and(|f| matches!(f.pattern, crate::material::Pattern::Carbon))
        {
            Some(
                crate::scene::Bounds::from_points(p.mesh.positions.iter().copied())
                    .extent()
                    .min_position(),
            )
        } else {
            None
        };
        let bright = scene.materials[p.material]
            .patina
            .as_ref()
            .map_or(q(0), |p| p.bright_cut);
        let width = scene.bake.as_ref().unwrap().edge_width;
        let start = faces.len();
        let mut sharp = Vec::new();
        let mut incident = vec![Vec::new(); p.mesh.positions.len()];
        let mut edges = BTreeMap::<(u32, u32), (usize, usize, V3, Q, V3)>::new();
        for (tri, tex) in p.mesh.triangles.iter().zip(mapping) {
            let [a, b, c] = tex.uv;
            let original = (b - a).perp_dot(c - a);
            let [[x, y], [u, v], [r, s]] = tex
                .uv
                .map(|p| p.to_array().map(|v| (v * q(1u32 << 30)).round().int()));
            let area = (u - x) * (s - y) - (v - y) * (r - x);
            if area == 0 || (area < 0) != (original < ZERO) {
                return Err(Error::new(
                    "gpu_range",
                    format!(
                        "UV face {} collapses or reverses on the Q2.30 sample grid",
                        faces.len() - start
                    ),
                )
                .part(&p.id));
            }
            let pos = tri.indices.map(|i| {
                scene
                    .bake_world(p)
                    .transform_point3(p.mesh.positions[i as usize])
            });
            let n = (pos[1] - pos[0]).cross(pos[2] - pos[0]).normalize() * p.parity;
            // Only straight, outward-facing generator lines at the outer
            // radius belong to the grip. Both triangles of a fillet are out.
            let side = p.rotary
                && tri.indices.iter().zip(tri.normals).all(|(&index, n)| {
                    let v = p.mesh.positions[index as usize];
                    n.y == crate::fixed::ZERO && v.dot(n) > crate::fixed::ZERO
                });
            let v = p.mesh.positions[tri.indices[0] as usize];
            let grip = if !side {
                q(0)
            } else if (v.x.hypot(v.z) - radius).abs() < radius / q(100000) {
                q(1)
            } else {
                q(-1)
            };
            let normals = tri.normals.map(|v| (p.normal_matrix * v).normalize());
            // Normal change per metre survives subdivision of a rounded
            // shoulder. The angle at a single tessellation edge does not.
            let mut curvature = ZERO;
            for k in 0..3 {
                let j = (k + 1) % 3;
                let d = pos[j] - pos[k];
                let c = (normals[j] - normals[k]).dot(d) / d.length_squared();
                if c.abs() > curvature.abs() {
                    curvature = c;
                }
            }
            // Dual basis in UV per metre. Computing this once in the
            // geometry domain avoids fourth powers of tiny edges on GPU.
            let u = pos[1] - pos[0];
            let v = pos[2] - pos[0];
            let area = u.cross(v);
            let gu = v.cross(area) / area.length_squared();
            let gv = area.cross(u) / area.length_squared();
            let texel = (area.length() / original.abs()).sqrt() / q(scene.uv.sets[p.atlas].size);
            let step = (texel * q(1u64 << 32)).round();
            if !step.is_finite() || step <= ZERO || step > q(i64::MAX) {
                return Err(Error::new("gpu_range", "invalid metric texel size").part(&p.id));
            }
            let raw = step.int() as u64;
            let mut face = Face {
                du: gu.to_array(),
                dv: gv.to_array(),
                geometric: n.to_array(),
                texel: [raw as u32, (raw >> 32) as u32],
                grad_u: (gu * (b.x - a.x) + gv * (c.x - a.x)).to_array(),
                grad_v: (gu * (b.y - a.y) + gv * (c.y - a.y)).to_array(),
                yarn: p
                    .cloth
                    .as_ref()
                    .map(|c| &c.yarn)
                    .or(p.braid.as_ref())
                    .map_or([[q(0); 2]; 3], |b| {
                        b[faces.len() - start].map(|v| v.to_array())
                    }),
                recess: if tri.feature == 0 {
                    0
                } else if let Some(axis) = ply_axis {
                    2 + axis as u32
                } else {
                    u32::from(!tri.machined)
                },
                bright_cut: if tri.machined { bright } else { q(0) },
                grip,
                curvature,
                pos_u: std::array::from_fn(|k| pos[k].extend(tex.uv[k].x).to_array()),
                normal_v: std::array::from_fn(|k| normals[k].extend(tex.uv[k].y).to_array()),
                tangent: tex.tangent.map(|t| {
                    p.world
                        .transform_vector3(t.truncate())
                        .normalize()
                        .extend(t.w * p.parity)
                        .to_array()
                }),
                bend: [q(0); 3],
                part: id as u32,
                first_crease: 0,
                crease_count: 0,
            };
            if let Some(ref factor) = shadow {
                face.grip = q(-2);
                face.yarn = tri.indices.map(|i| [factor[i as usize], q(0)]);
            }
            if let Some(h) = &p.mesh.hair {
                let columns = crate::hair::ACROSS + 1;
                face.yarn = tri.indices.map(|i| {
                    let j = i as usize % (columns * (h.steps + 1));
                    [
                        (q(j / columns) / q(h.steps)),
                        (q(j % columns) / q(columns - 1)),
                    ]
                });
                let lo = tex.uv.iter().map(|v| v.y).min().unwrap();
                let hi = tex.uv.iter().map(|v| v.y).max().unwrap();
                face.bright_cut = crate::fixed::ONE
                    / ((hi - lo)
                        * crate::fixed::q(columns - 1)
                        * crate::fixed::q(scene.uv.sets[p.atlas].size));
                face.bend = tri.indices.map(|i| h.fullness * h.density[i as usize]);
                face.grip = q(h.fibers);
                face.recess = tex.island ^ h.seed;
                faces.push(face);
                continue;
            }
            for (k, edge_bend) in face.bend.iter_mut().enumerate() {
                let (i, j) = ((k + 1) % 3, (k + 2) % 3);
                let (a, b) = (tri.indices[i], tri.indices[j]);
                if let Some((other, corner, adjacent, other_curve, twin_n)) = edges.remove(&(b, a))
                {
                    let edge = (pos[j] - pos[i]).normalize() * p.parity;
                    let bend = n.cross(adjacent).dot(edge).atan2(n.dot(adjacent)) / RIGHT;
                    // Detect the two tangency rails of a smooth fillet.
                    // A uniformly curved span and its internal diagonals
                    // must never turn into a sheet of exposed substrate.
                    let peak = curvature.max(other_curve);
                    let rail = peak > ZERO
                        && peak * width > q(15) / q(100)
                        && curvature.min(other_curve).abs() < q(35) / q(100) * peak
                        && bend > q(21) / q(1000);
                    let hard =
                        bend.abs() > q(15) / q(100) && normals[i].dot(twin_n) < q(975) / q(1000);
                    if hard || rail {
                        let delta = pos[j] - pos[i];
                        incident[a as usize].push(sharp.len());
                        incident[b as usize].push(sharp.len());
                        sharp.push(Crease {
                            origin: pos[i].to_array(),
                            bend: if hard {
                                bend
                            } else {
                                (peak * width).min(q(72) / q(100))
                            },
                            delta: delta.to_array(),
                            inverse_length2: delta.length_squared().recip(),
                        });
                    } else {
                        let twin: &mut Face = &mut faces[other];
                        twin.bend[corner] = bend;
                        *edge_bend = bend;
                    }
                } else {
                    edges.insert((a, b), (faces.len(), k, n, curvature, normals[j]));
                }
            }
            faces.push(face);
        }
        debug_assert!(edges.is_empty());
        if scene.materials[p.material]
            .finish
            .as_ref()
            .is_some_and(|f| (19..=22).contains(&(f.pattern as u32)))
        {
            for (k, f) in faces[start..].iter_mut().enumerate() {
                if !p.mesh.panel_uv.is_empty() {
                    f.yarn = p.mesh.panel_uv[k].map(|v| v.to_array());
                }
                f.bend = if p.mesh.stitches.is_empty() {
                    [q(100); 3]
                } else {
                    p.mesh.stitches[k]
                };
            }
        }
        if let Some(data) = &p.cloth {
            // Cloth carries seam distances instead of hard-surface edge wear.
            for ((f, d), tri) in faces[start..]
                .iter_mut()
                .zip(&data.distances)
                .zip(&p.mesh.triangles)
            {
                f.bend = *d;
                f.grip = q(tri.panel);
            }
        }
        // Include the one-ring of sharp edges. A split quad must show the
        // same continuous wear on both sides of its tessellation diagonal.
        for (face, tri) in faces[start..].iter_mut().zip(&p.mesh.triangles) {
            let mut domain: Vec<_> = tri
                .indices
                .into_iter()
                .flat_map(|i| incident[i as usize].iter().copied())
                .collect();
            domain.sort_unstable();
            domain.dedup();
            face.first_crease = creases.len() as u32;
            face.crease_count = domain.len() as u32;
            creases.extend(domain.into_iter().map(|i| sharp[i]));
        }
    }
    Ok((
        faces.into_iter().map(Face::upload).collect::<Result<_>>()?,
        creases
            .into_iter()
            .map(Crease::upload)
            .collect::<Result<_>>()?,
    ))
}

#[repr(C)]
struct Program<T = Q> {
    base_metal: [T; 4],
    emission_rough: [T; 4],
    finish: [T; 4],
    patina: [T; 4],
    oxide: T,
    cage: T,
    seed: u32,
    letters: u32,
    center_height: [T; 4],
    right_depth: [T; 4],
    up_radius: [T; 4],
    ink: [T; 4],
    substrate: [T; 4],
    substrate_rough: T,
    parity: T,
    repeats: i32,
    marks: u32,
    graduation: [T; 4],
    mark_ink: [T; 4],
    major_every: u32,
    labels: u32,
    self_ao_only: u32,
    low_root: u32,

    flow: [T; 4],
    coat: [T; 2],
}
impl Program {
    fn upload(self) -> Result<Program<Wide>> {
        Ok(Program {
            base_metal: pack(self.base_metal)?,
            emission_rough: pack(self.emission_rough)?,
            finish: pack(self.finish)?,
            patina: pack(self.patina)?,
            oxide: scalar(self.oxide)?,
            cage: scalar(self.cage)?,
            seed: self.seed,
            letters: self.letters,
            center_height: pack(self.center_height)?,
            right_depth: pack(self.right_depth)?,
            up_radius: pack(self.up_radius)?,
            ink: pack(self.ink)?,
            substrate: pack(self.substrate)?,
            substrate_rough: scalar(self.substrate_rough)?,
            parity: scalar(self.parity)?,
            repeats: self.repeats,
            marks: self.marks,
            graduation: pack(self.graduation)?,
            mark_ink: pack(self.mark_ink)?,
            major_every: self.major_every,
            labels: self.labels,
            self_ao_only: self.self_ao_only,
            low_root: self.low_root,

            flow: pack(self.flow)?,
            coat: pack(self.coat)?,
        })
    }
}

fn outer_radius(p: &Part) -> crate::fixed::Q {
    p.mesh
        .positions
        .iter()
        .map(|v| v.x.hypot(v.z))
        .max()
        .unwrap()
}

#[repr(C)]
#[derive(Default)]
struct Lettering {
    spans: [u32; 32],
    glyphs: [[u32; 6]; 32],
}

impl Program {
    fn for_part(lettering: &mut Lettering, scene: &Scene, p: &Part, low_root: u32) -> Self {
        let m = &scene.materials[p.material];
        use crate::fixed::{ONE, V3, ZERO, q};
        let rgba = |rgb: [u8; 3], a: Q| V3::from_array(linear(rgb)).extend(a).to_array();
        let mm = ONE / q(1000);
        let mut program = Self {
            base_metal: rgba(m.color, m.metallic),
            emission_rough: rgba(m.emissive, m.roughness),
            finish: [q(0); 4],
            patina: [q(0); 4],
            oxide: q(0),
            cage: p.high.as_ref().map_or(q(0), |h| h.cage),
            seed: fingerprint(p.id.as_bytes()) as u32,
            letters: 0,
            center_height: [q(0); 4],
            right_depth: [q(0); 4],
            up_radius: [q(0); 4],
            ink: [q(0); 4],
            substrate: rgba(m.color, m.metallic),
            substrate_rough: (m.roughness * q(64) / q(100)),
            parity: p.parity,
            repeats: 0,
            marks: 0,
            graduation: [q(0); 4],
            mark_ink: [q(0); 4],
            major_every: 0,
            labels: 0,
            low_root,
            self_ao_only: u32::from(m.self_ao_only),

            coat: m
                .clearcoat
                .as_ref()
                .map_or([q(0); 2], |c| [c.factor, c.roughness]),
            flow: m.anisotropy.as_ref().map_or([q(0); 4], |a| {
                use crate::material::Flow;
                let mode = match a.flow {
                    Flow::Tangent => q(0),
                    Flow::Linear => q(1),
                    Flow::Radial => q(2),
                    Flow::Circumferential => q(3),
                };
                [mode, a.strength, a.rotation_deg.to_radians(), q(0)]
            }),
        };
        if let Some(f) = &m.finish {
            program.finish = [
                q(f.pattern as u32),
                f.period_mm * mm,
                f.relief_mm * mm,
                f.roughness_variation,
            ];
            program.seed ^= fingerprint(f.id.as_bytes()) as u32;
            // Reuse decal projection registers for volumetric pigment.
            if let Some(a) = &f.pigment {
                program.center_height = (a.center_mm * mm).extend(-ONE).to_array();
                program.right_depth = (a.radii_mm * mm).extend(ZERO).to_array();
                program.ink = rgba(a.color, ONE);
            }
            if matches!(
                f.pattern,
                crate::material::Pattern::BeastEye
                    | crate::material::Pattern::Iris
                    | crate::material::Pattern::Stroma
            ) {
                let bounds = crate::scene::Bounds::from_points(p.mesh.positions.iter().copied());
                program.center_height = ((bounds.max + bounds.min) * crate::fixed::MID)
                    .extend(q(0))
                    .to_array();
            }
        }
        if let Some(p) = &m.patina {
            program.patina = [p.wear, p.scratches, p.dirt, p.oil];
            program.oxide = p.oxide;
            if let Some(s) = &p.substrate {
                program.substrate = rgba(s.color, s.metallic);
                program.substrate_rough = s.roughness;
            }
            program.seed ^= fingerprint(p.id.as_bytes()) as u32;
        }
        if let Some(d) = &p.decal {
            use crate::material::Projection;
            program.repeats = match d.projection {
                Projection::Planar => 0,
                Projection::Cylindrical => d.repeat as i32,
                Projection::Annular => -(d.repeat as i32),
            };
            program.center_height = d.center.extend(d.height_mm * mm).to_array();
            program.right_depth = d.right.extend(d.engraving_mm * mm).to_array();
            program.up_radius = d.up.extend(ZERO).to_array();
            program.ink = rgba(d.color, ONE);
            // Pack variable-length labels into one stroke stream. The
            // meridian of each major tick bisects its own label.
            for word in d.text.split('|') {
                lettering.spans[program.labels as usize] =
                    (program.letters << 16) | word.len() as u32;
                program.labels += 1;
                for c in word.bytes() {
                    lettering.glyphs[program.letters as usize] = stencil::glyph(c);
                    program.letters += 1;
                }
            }
        }
        if let Some(g) = &p.graduations {
            program.graduation = [
                g.start_deg.to_radians(),
                g.edge_y,
                g.length_mm * mm,
                g.width_mm * mm,
            ];
            program.mark_ink = rgba(g.color, g.engraving_mm * mm);
            program.marks = g.count;
            program.major_every = g.major_every;
        }
        program.up_radius[3] = outer_radius(p);
        program
    }
}

#[repr(C)]
struct Settings<T = Q> {
    size: u32,
    seed: u32,
    samples: u32,
    high_root: u32,
    max_distance: T,
    ao_radius: T,
    edge_width: T,
    epsilon: T,
    min_y: T,
    extent_y: T,
    start_y: u32,
    padding: u32,
    max_code: u32,
    reserved: u32,
}
impl Settings {
    fn upload(self) -> Result<Settings<Wide>> {
        Ok(Settings {
            size: self.size,
            seed: self.seed,
            samples: self.samples,
            high_root: self.high_root,
            max_distance: scalar(self.max_distance)?,
            ao_radius: scalar(self.ao_radius)?,
            edge_width: scalar(self.edge_width)?,
            epsilon: scalar(self.epsilon)?,
            min_y: scalar(self.min_y)?,
            extent_y: scalar(self.extent_y)?,
            start_y: self.start_y,
            padding: self.padding,
            max_code: self.max_code,
            reserved: self.reserved,
        })
    }
}

// Evaluate the specified exponential footprint once per squared distance.
// Entries beyond the first zero round to zero, as does a D3D structured
// buffer load beyond its last element.
fn padding_weights() -> Vec<u32> {
    use crate::fixed::{ONE, Q, q};
    let ln2: Q = "0.6931471805599453094172321214581765680755"
        .parse()
        .unwrap();
    let decay = (-q(22) * ln2 / q(25 * 144)).exp();
    let mut result = Vec::new();
    let mut value = ONE;
    loop {
        let w = (value * q(1 << 26)).round().int() as u32;
        if w == 0 {
            return result;
        }
        result.push(w);
        value *= decay;
    }
}

// A check runs a fresh device pass and only returns covered-pixel metrics.
// Only a requested bake writes or reuses the map directory.
pub fn evaluate(scene: &Scene, dir: Option<&Path>, adapter: Adapter) -> Result<Value> {
    evaluate_sets(scene, dir, adapter, |_, _, _| Ok(()))
}

// An acceptance run can audit the exact readback that is being saved.
fn evaluate_sets(
    scene: &Scene,
    dir: Option<&Path>,
    adapter: Adapter,
    mut inspect: impl FnMut(usize, &[u8], &[Vec<u8>]) -> Result<()>,
) -> Result<Value> {
    let _perf = crate::perf::span("bake_ns");
    let config = scene.bake.as_ref().ok_or_else(|| {
        Error::new(
            "missing_bake",
            "bake requires explicit resolution, seed, ao_samples, ao_radius and edge_width",
        )
    })?;
    let linear = config.precision.is_some();
    if linear && adapter != Adapter::Hardware {
        return Err(crate::precision::bad("precision bake requires hardware"));
    }
    if let Some(p) = &config.precision {
        for set in &scene.uv.sets {
            crate::maps::stripe(set.size, p.gpu_bytes)?;
        }
        for name in p.overrides.keys() {
            let active = match name.as_str() {
                "height_mm" => scene.materials.iter().any(|m| {
                    m.graph
                        .as_ref()
                        .is_some_and(|g| g.channels().any(|c| c.height_mm.is_some()))
                }),
                "opacity" => scene.materials.iter().any(|m| m.alpha_map() || m.fiber()),
                "clearcoat" => scene.materials.iter().any(|m| m.coated()),
                "anisotropy" => scene.materials.iter().any(|m| m.directional()),
                _ => true,
            };
            if !active {
                return Err(crate::precision::bad(format!(
                    "missing map for override {name}"
                )));
            }
        }
    }
    let (gpu, engine) = Engine::acquire(adapter)?;
    let adapter_info = serde_json::json!(&gpu.info);
    let keys = dir.map(|_| maps::Keys::new(scene));
    let cached = match dir {
        Some(path) => maps::cached(scene, path, &adapter_info, keys.as_ref().unwrap())?,
        None => vec![None; scene.uv.sets.len()],
    };
    if let Some(dir) = dir
        && cached.iter().all(Option::is_some)
    {
        crate::perf::event("bake_hit", cached.len() as u64);
        return maps::publish(
            scene,
            dir,
            adapter_info,
            cached.into_iter().map(Option::unwrap).collect(),
            keys.as_ref().unwrap(),
        );
    }
    let (faces, creases) = surfaces(scene)?;
    let face_srv = engine.upload("UV face buffer", &faces)?;
    drop(faces);
    let tree = Tree::build_scene(scene)?;
    let mut lettering = Vec::with_capacity(scene.parts.len());
    let matrices = scene
        .parts
        .iter()
        .map(|p| pack(scene.bake_world(p).inverse().to_cols_array()))
        .collect::<Result<Vec<_>>>()?;
    let programs: Vec<_> = scene
        .parts
        .iter()
        .zip(tree.roots.iter())
        .map(|(p, &root)| {
            let mut text = Lettering::default();
            let entry = Program::for_part(&mut text, scene, p, root).upload()?;
            lettering.push(text);
            Ok(entry)
        })
        .collect::<Result<_>>()?;
    let normals = if tree.high_normals.is_empty() {
        None
    } else {
        Some(engine.upload("high normals", &tree.high_normals)?)
    };
    let inputs = [
        Some(face_srv),
        None,
        Some(engine.upload("BVH nodes", &tree.nodes)?),
        Some(engine.upload("BVH primitives", &tree.primitives)?),
        normals,
        Some(engine.upload("surface programs", &programs)?),
        Some(engine.upload("stencil lettering", &lettering)?),
        if creases.is_empty() {
            None
        } else {
            Some(engine.upload("incident creases", &creases)?)
        },
        Some(engine.upload("bake matrices", &matrices)?),
    ];
    // Immutable D3D buffers own the uploaded bytes. Release CPU copies
    // before compiling material variants and allocating the atlases.
    let high_root = tree.high_root;
    drop((tree, programs, creases, lettering, matrices));
    let graph = !scene.graph.code.is_empty();
    let graph_data = (!scene.graph.texels.is_empty())
        .then(|| engine.upload("graph samples", &scene.graph.texels))
        .transpose()?;
    let slots = graph
        .then(|| {
            engine.upload(
                "graph materials",
                &scene
                    .parts
                    .iter()
                    .map(|p| {
                        if scene.materials[p.material].graph.is_some() {
                            p.material as u32
                        } else {
                            u32::MAX
                        }
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .transpose()?;
    let flow = linear || scene.materials.iter().any(|m| m.directional());
    let pad = include_bytes!("pad.hlsl");
    let pad = if flow {
        [b"#define FLOW_MAP 1\n".as_slice(), pad].concat()
    } else {
        pad.to_vec()
    };
    let solid = solid_shader(scene);
    let ribbon_source = if linear {
        [
            b"#define LINEAR_MASTER 1\n#define PREMULTIPLY 1\n".as_slice(),
            FIBER_SHADER.as_bytes(),
        ]
        .concat()
    } else {
        FIBER_SHADER.as_bytes().to_vec()
    };
    let groomed = scene.groomed();
    let (surface_code, pad_code, ribbon_code) = std::thread::scope(|scope| -> Result<_> {
        let surface = scope
            .spawn(|| compute::compile(&solid, if graph { "graph_texel" } else { "bake_texel" }));
        let ribbon =
            groomed.then(|| scope.spawn(|| compute::compile(&ribbon_source, "ribbon_texel")));
        let pad_code = compile_group(&[(&pad, c"pad.hlsl", c"pad_chart")])?;
        Ok((
            surface.join().expect("surface compiler")?,
            pad_code,
            ribbon
                .map(|r| r.join().expect("ribbon compiler"))
                .transpose()?,
        ))
    })?;
    let compute = engine.program(&surface_code)?;
    let fiber = ribbon_code
        .as_deref()
        .map(|c| engine.program(c))
        .transpose()?;
    crate::d3d::integer_instructions(&gpu, &pad_code[0])?;
    let dilate = gpu.compute(&pad_code[0])?;
    let weights = gpu.structured("padding weights", &padding_weights())?;
    let transfer = engine.table(
        "sRGB half-code thresholds",
        if linear {
            &[0]
        } else {
            crate::resolve::thresholds(config.bit_depth.into())
        },
    )?;
    let mut manifests = Vec::new();
    let bounds = scene.bake_bounds();
    for (atlas, (set, reuse)) in scene.uv.sets.iter().zip(cached).enumerate() {
        if let Some(record) = reuse {
            crate::perf::event("bake_hit", 1);
            manifests.push(record);
            continue;
        }
        let size = set.size;
        let ids = crate::uv_address::raster(&gpu, size * 2, scene, atlas)?;
        let address_view = gpu.srv(&ids)?;
        let band = if let Some(p) = &config.precision {
            maps::stripe(size, p.gpu_bytes)?
        } else {
            size
        };
        let desc = image_desc(
            size,
            band,
            if linear {
                DXGI_FORMAT_R32G32B32A32_UINT
            } else if config.bit_depth == 16 {
                DXGI_FORMAT_R16G16B16A16_UINT
            } else {
                DXGI_FORMAT_R8G8B8A8_UINT
            },
            D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
        );
        let mut outputs = Vec::new();
        let mut uavs = Vec::new();
        for name in &maps::NAMES[..5 + usize::from(flow)] {
            let image = texture(&gpu, name, desc)?;
            uavs.push(Some(gpu.uav(&image)?));
            outputs.push(image);
        }
        let resolved = texture(
            &gpu,
            "UV subpixel coverage",
            D3D11_TEXTURE2D_DESC {
                Format: DXGI_FORMAT_R32_UINT,
                ..desc
            },
        )?;
        uavs.insert(5, Some(gpu.uav(&resolved)?));
        let mut constants = None;
        let extent = bounds.extent();
        let mut settings = Settings {
            size,
            seed: config.seed,
            samples: config.ao_samples,
            high_root,
            max_distance: (extent.length() * crate::fixed::q(11) / crate::fixed::q(10)),
            ao_radius: config
                .atlas_ao_radius
                .get(&set.id)
                .copied()
                .unwrap_or(config.ao_radius),
            edge_width: config.edge_width,
            epsilon: (extent.max_element() / crate::fixed::q(1000000)),
            min_y: bounds.min.y,
            extent_y: extent.y,
            start_y: 0,
            padding: set.padding,
            max_code: if linear {
                0
            } else {
                (1u32 << config.bit_depth) - 1
            },
            reserved: 0,
        }
        .upload()?;
        let ctx = &gpu.ctx;
        let mut baked: Vec<Vec<u8>> = Vec::new();
        unsafe {
            gpu.check(
                "bake settings",
                gpu.device.CreateBuffer(
                    &D3D11_BUFFER_DESC {
                        ByteWidth: size_of::<Settings<Wide>>() as u32,
                        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut constants),
                ),
            )?;
            let cb = constants.expect("bake settings");
            ctx.CSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
            let program = if scene.fiber_atlas(atlas) {
                fiber.as_ref().expect("groomed atlas")
            } else {
                &compute
            };
            let mut bindings = Bindings::new(&uavs);
            for (slot, buffer) in inputs.iter().enumerate() {
                bindings.buffers[slot] = buffer.as_ref();
            }
            bindings.optional_stride[4] = size_of::<[[Wide; 3]; 3]>() as u32;
            bindings.optional_stride[7] = size_of::<Crease<Wide>>() as u32;
            bindings.optional_stride[13] = size_of::<[Wide; 4]>() as u32;
            bindings.optional_stride[14] = size_of::<u32>() as u32;
            bindings.textures[1] = Some(&address_view);
            bindings.buffers[12] = Some(&transfer);
            bindings.buffers[13] = graph_data.as_ref();
            bindings.buffers[14] = slots.as_ref();
            let rows = if (graph
                || scene.groomed()
                || scene.sculpted()
                || scene.rig.is_some()
                || scene.parts.iter().any(|p| p.cloth.is_some()))
                && gpu.info.actual == Adapter::Hardware
            {
                8
            } else {
                64
            };
            if linear {
                let master = texture(
                    &gpu,
                    "linear atlas FLOAT",
                    image_desc(
                        size,
                        band,
                        DXGI_FORMAT_R32G32B32A32_FLOAT,
                        D3D11_BIND_SHADER_RESOURCE,
                    ),
                )?;
                let mut coverage = Vec::with_capacity((size * size * 4) as usize);
                baked = (0..outputs.len())
                    .map(|_| Vec::with_capacity((size * size * 16) as usize))
                    .collect();
                for start in (0..size).step_by(band as usize) {
                    settings.reserved = start;
                    for y in (start..start + band).step_by(rows.min(band as usize)) {
                        settings.start_y = y;
                        engine.run(
                            &gpu,
                            program,
                            &bindings,
                            &settings,
                            [size / 4, (rows as u32).min(band) / 4, 1],
                        )?;
                    }
                    coverage.extend(gpu.read_texture(&resolved)?);
                    for (target, source) in baked.iter_mut().zip(&outputs) {
                        ctx.CopyResource(&master, source);
                        gpu.check("atlas UINT to FLOAT copy", Ok(()))?;
                        target.extend(gpu.read_master(&master)?);
                    }
                }
                manifests.push(maps::linear_set(
                    scene,
                    dir,
                    atlas,
                    &coverage,
                    baked,
                    band,
                    fingerprint(if scene.fiber_atlas(atlas) {
                        ribbon_code.as_ref().unwrap()
                    } else {
                        &surface_code
                    }),
                )?);
                continue;
            }
            for y in (0..size).step_by(rows) {
                settings.start_y = y;
                engine.run(
                    &gpu,
                    program,
                    &bindings,
                    &settings,
                    [size / 4, rows as u32 / 4, 1],
                )?;
            }
            ctx.UpdateSubresource(&cb, 0, None, (&raw const settings).cast(), 0, 0);
            let empty: [Option<ID3D11UnorderedAccessView>; 7] = Default::default();
            ctx.CSSetUnorderedAccessViews(0, 7, Some(empty.as_ptr()), None);
            ctx.CSSetShaderResources(1, Some(&[Some(gpu.srv(&resolved)?)]));
            drop(address_view);
            drop(ids);
            let mut donors = Vec::new();
            let mut padded = Vec::new();
            uavs.clear();
            for image in &outputs {
                let target = texture(&gpu, "dilated texture", desc)?;
                uavs.push(Some(gpu.uav(&target)?));
                padded.push(target);
                donors.push(Some(gpu.srv(image)?));
            }
            ctx.CSSetShader(&dilate, None);
            ctx.CSSetShaderResources(2, Some(&[Some(weights.clone())]));
            ctx.CSSetShaderResources(6, Some(&donors[..1]));
            ctx.CSSetShaderResources(8, Some(&donors[1..5]));
            if flow {
                ctx.CSSetShaderResources(15, Some(&donors[5..]));
                uavs.insert(5, None);
            }
            ctx.CSSetUnorderedAccessViews(0, uavs.len() as u32, Some(uavs.as_ptr()), None);
            ctx.Dispatch(size / 8, size / 8, 1);
            ctx.CSSetUnorderedAccessViews(0, 7, Some(empty.as_ptr()), None);
            let clear: [Option<ID3D11ShaderResourceView>; 16] = Default::default();
            ctx.CSSetShaderResources(0, Some(&clear));
            gpu.check("pad_chart", Ok(()))?;
            for image in padded.into_iter().take(maps::names(scene, atlas).len()) {
                baked.push(gpu.read_texture(&image)?);
            }
            gpu.check("bake complete", gpu.device.GetDeviceRemovedReason())?;
        }
        let coverage = gpu.read_texture(&resolved)?;
        inspect(atlas, &coverage, &baked)?;
        let mut record = match dir {
            Some(path) => maps::write_set(scene, path, atlas, &coverage, &baked)?,
            None => maps::check_readback(scene, atlas, &coverage, &baked)?,
        };
        if dir.is_some() && graph {
            let shader = fingerprint(if scene.fiber_atlas(atlas) {
                ribbon_code.as_ref().unwrap()
            } else {
                &surface_code
            });
            record["statistics"]["compute"] = serde_json::json!({"dxil":format!("{shader:016x}"),"profile":"cs_6_0","graph":"Q31.32","readback_bytes":coverage.len()+baked.iter().map(Vec::len).sum::<usize>()});
        }
        manifests.push(record);
    }
    match dir {
        Some(path) => maps::publish(scene, path, adapter_info, manifests, keys.as_ref().unwrap()),
        None => Ok(serde_json::json!({"adapter":adapter_info,"sets":manifests})),
    }
}

#[cfg(all(test, feature = "hardware-tests"))]
#[path = "../acceptance/meridian.rs"]
mod meridian;
