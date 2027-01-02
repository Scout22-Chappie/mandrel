use crate::compute::{self, Bindings, Buffer, Engine, Program};
use crate::fixed::{ONE, Q, V3, V4, ZERO, q};
use crate::gpu_fixed::{Wide, pack, rows, scalar};
use crate::{
    camera::{self, Camera},
    cli::{Options, Pass},
    d3d::{Gpu, compile_group, texture},
    error::{Error, Result},
    scene::Scene,
};
use std::collections::BTreeSet;
use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};

const RASTER_SOURCE: &str = concat!(
    include_str!("material_root.hlsl"),
    include_str!("wide.hlsl"),
    include_str!("textile.hlsl"),
    include_str!("noise.hlsl"),
    include_str!("screen_math.hlsl"),
    include_str!("graph_math.hlsl"),
    include_str!("optics.hlsl"),
    include_str!("angle.hlsl"),
    include_str!("radiance.hlsl"),
    include_str!("channel.hlsl"),
    include_str!("visibility.hlsl"),
    include_str!("gpu_storage.hlsl"),
    include_str!("binary.hlsl"),
    include_str!("model.hlsl")
);
pub const FORMAT: DXGI_FORMAT = DXGI_FORMAT_R8G8B8A8_UNORM;

impl Pass {
    pub fn samples(self) -> u32 {
        // Never blend a semantic ID, normal or depth across a silhouette.
        if self == Pass::Shaded { 4 } else { 1 }
    }
}

#[repr(C)]
#[derive(PartialEq)]
pub(crate) struct Vertex<T = Q> {
    edge_tint: [T; 3],
    transmission: [T; 3],
    position: [T; 3],
    diffusion: [T; 3],
    normal: [T; 3],
    base_metal: [T; 4],
    roughness: T,
    id: [u8; 4],
    uv: [T; 2],
    tangent: [T; 4],
    emission: [T; 3],
    opacity: T,
    // Clearcoat factor and roughness, signed clip distance, section edge bits.
    layer: [T; 4],
}
impl Vertex {
    fn upload(self) -> Result<Vertex<Wide>> {
        Ok(Vertex {
            edge_tint: pack(self.edge_tint)?,
            transmission: pack(self.transmission)?,
            position: pack(self.position)?,
            diffusion: pack(self.diffusion)?,
            normal: pack(self.normal)?,
            base_metal: pack(self.base_metal)?,
            roughness: scalar(self.roughness)?,
            id: self.id,
            uv: pack(self.uv)?,
            tangent: pack(self.tangent)?,
            emission: pack(self.emission)?,
            opacity: scalar(self.opacity)?,
            layer: pack(self.layer)?,
        })
    }
}

#[repr(C)]
#[derive(Default, Copy, Clone, serde::Serialize)]
pub struct Spot<T = Q> {
    center: [T; 3],
    inner_cos: T,
    axis: [T; 3],
    outer_cos: T,
    intensity_rgb: [T; 3],
    radius_squared: T,
}
impl Spot {
    fn upload(self) -> Result<Spot<Wide>> {
        Ok(Spot {
            center: pack(self.center)?,
            inner_cos: scalar(self.inner_cos)?,
            axis: pack(self.axis)?,
            outer_cos: scalar(self.outer_cos)?,
            intensity_rgb: pack(self.intensity_rgb)?,
            radius_squared: scalar(self.radius_squared)?,
        })
    }
}

#[repr(C)]
#[derive(Default)]
struct Constants<T = Q> {
    view_projection: [T; 16],
    to_eye: [T; 3],
    up: [T; 3],
    eye: [T; 3],
    tint: [T; 3],
    near: T,
    lights: [[T; 4]; 32],
    spot: Spot<T>,
    tile: [T; 4],
    pass: u32,
    flags: u32,
    light_count: u32,
    reserved: u32,
}
impl Constants {
    fn upload(self) -> Result<Constants<Wide>> {
        Ok(Constants {
            view_projection: pack(self.view_projection)?,
            to_eye: pack(self.to_eye)?,
            pass: self.pass,
            up: pack(self.up)?,
            flags: self.flags,
            eye: pack(self.eye)?,
            light_count: self.light_count,
            tint: pack(self.tint)?,
            near: scalar(self.near)?,
            lights: rows(self.lights)?,
            spot: self.spot.upload()?,
            tile: pack(self.tile)?,
            reserved: self.reserved,
        })
    }
}

// RGB8 is lossless with an integer target. Assign in semantic order
// so reordering unrelated parts cannot swap labels. Black is background.
fn palette(scene: &Scene) -> Vec<[u8; 3]> {
    let mut used = BTreeSet::new();
    let mut order: Vec<_> = (0..scene.parts.len()).collect();
    order.sort_by_key(|&i| &scene.parts[i].id);
    let mut colors = vec![[0; 3]; order.len()];
    for i in order {
        let mut hash = scene.parts[i]
            .id
            .bytes()
            .fold(2166136261u32, |h, b| (h ^ b as u32).wrapping_mul(16777619));
        loop {
            let [r, g, b, _] = hash.to_le_bytes();
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            if max > 160 && max - min > 90 && used.insert([r, g, b]) {
                colors[i] = [r, g, b];
                break;
            }
            hash = hash.wrapping_add(0x9e3779b9);
        }
    }
    colors
}

struct Batch {
    emitter: bool,
    atlas: usize,
    center: V3,
    first: u32,
    count: u32,
}

struct DrawData {
    vertices: Vec<Vertex<Wide>>,
    opaque: Vec<Batch>,
    cards: Vec<Batch>,
    glass: Vec<Batch>,
    sections: serde_json::Value,
}

fn vertices(
    scene: &Scene,
    palette: &[[u8; 3]],
    mut order: Vec<usize>,
    downlight: Option<&str>,
    plane: Option<crate::section::Plane>,
) -> Result<DrawData> {
    let mut sections = serde_json::json!({});
    let mut vertices = Vec::new();
    let mut glass = Vec::new();
    let mut cards = Vec::new();
    let mut opaque: Vec<Batch> = Vec::new();
    order.sort_by_key(|&i| {
        (
            scene.materials[scene.parts[i].material].translucent(),
            scene.parts[i].atlas,
        )
    });
    for index in order {
        let p = &scene.parts[index];
        let [r, g, b] = palette[index];
        let mapping = &scene.uv.parts[index];
        let m = &scene.materials[p.material];
        if p.mesh.hair.is_some() && plane.is_some() {
            return Err(Error::new("invalid_clip", "cannot cap open hair cards").part(&p.id));
        }
        let slice = plane
            .map(|plane| crate::section::cut(p, plane))
            .transpose()?;
        let [coat, coat_rough] = m
            .clearcoat
            .as_ref()
            .map_or([q(0); 2], |c| [c.factor, c.roughness]);
        // The refractive eye shader evaluates the slit analytically.
        // Share its normalized width with the actual UV-deforming target.
        let optics = if m
            .finish
            .as_ref()
            .is_some_and(|f| matches!(f.pattern, crate::material::Pattern::BeastEye))
        {
            let mut width = ONE;
            if let Some(shapes) = scene.morphs.get(&p.id) {
                for target in shapes {
                    if let Some(a) = target.contraction {
                        width -= a * target.sampled;
                    }
                }
            }
            width
        } else {
            coat_rough
        };
        let run = Batch {
            emitter: downlight == Some(m.id.as_str()),
            atlas: p.atlas,
            center: (p.bounds.min + p.bounds.max) * crate::fixed::MID,
            first: vertices.len() as u32,
            count: (3 * (p.mesh.triangles.len() + slice.as_ref().map_or(0, |s| s.faces.len())))
                as u32,
        };
        if m.fiber() {
            cards.push(run)
        } else if m.translucent() {
            glass.push(run);
        } else if let Some(prev) = opaque.last_mut()
            && prev.atlas == p.atlas
            && prev.emitter == run.emitter
        {
            prev.count += run.count;
        } else {
            opaque.push(run);
        }
        let diffusion = m
            .diffusion_mm
            .map(|r| crate::diffusion::transport(p, r))
            .transpose()?;
        let [x, y, z] = m.linear();
        let emission = if m.emits() && m.emissive == [0; 3] {
            [q(1); 3]
        } else {
            crate::material::linear(m.emissive)
        };
        for (tri, uv) in p.mesh.triangles.iter().zip(mapping) {
            for i in if p.parity < ZERO {
                [0, 2, 1]
            } else {
                [0, 1, 2]
            } {
                let (v, n) = (tri.indices[i], tri.normals[i]);
                let t = uv.tangent[i];
                vertices.push(
                    Vertex {
                        edge_tint: m.edge_tint.map_or([q(1); 3], crate::material::linear),
                        transmission: m
                            .refraction
                            .as_ref()
                            .map_or([q(0); 3], |r| [r.ior, r.thickness_mm, r.coating_ior]),
                        diffusion: diffusion.as_ref().map_or([q(-1); 3], |d| d[v as usize]),
                        position: p
                            .world
                            .transform_point3(p.mesh.positions[v as usize])
                            .to_array(),
                        normal: (p.normal_matrix * n).normalize().to_array(),
                        base_metal: [x, y, z, m.metallic],
                        roughness: m.roughness,
                        id: [r, g, b, 255],
                        uv: uv.uv[i].to_array(),
                        tangent: p
                            .world
                            .transform_vector3(t.truncate())
                            .normalize()
                            .extend(t.w * p.parity)
                            .to_array(),
                        emission,
                        opacity: m.opacity,
                        layer: [
                            if m.fiber() {
                                q(uv.island)
                            } else if scene.bake.is_some() && m.coated() {
                                q(-1)
                            } else {
                                coat
                            },
                            optics,
                            slice.as_ref().map_or(q(1), |s| s.distance[v as usize]),
                            if m.alpha_map() {
                                -crate::fixed::MID
                            } else {
                                m.finish.as_ref().map_or(q(0), |f| -q(f.pattern as u32))
                            },
                        ],
                    }
                    .upload()?,
                );
            }
        }
        if let (Some(plane), Some(slice)) = (plane, slice)
            && !slice.faces.is_empty()
        {
            sections[&p.id] = serde_json::json!({"contours":slice.loops,"area_mm2":slice.area*crate::fixed::q(1_000_000),
                "perimeter_mm":slice.perimeter*crate::fixed::q(1000), "triangles":slice.faces.len()});
            for cap in slice.faces {
                for i in 0..3 {
                    vertices.push(
                        Vertex {
                            edge_tint: m.edge_tint.map_or([q(1); 3], crate::material::linear),
                            transmission: m
                                .refraction
                                .as_ref()
                                .map_or([q(0); 3], |r| [r.ior, r.thickness_mm, r.coating_ior]),
                            position: cap.xyz[i].to_array(),
                            diffusion: [q(-1); 3],
                            normal: plane.normal.to_array(),
                            base_metal: [x, y, z, m.metallic],
                            roughness: m.roughness,
                            id: [r, g, b, 255],
                            uv: cap.uv[i],
                            tangent: [q(0); 4],
                            emission: [q(0); 3],
                            opacity: q(1),
                            layer: [q(0), q(0), q(0), q(8 | cap.boundary)],
                        }
                        .upload()?,
                    );
                }
            }
        }
    }
    Ok(DrawData {
        vertices,
        opaque,
        cards,
        glass,
        sections,
    })
}

struct Textures {
    skin: bool,
    emissive: bool,
    views: [Option<ID3D11ShaderResourceView>; 6],
    size: u32,
    padding: u32,
}

pub struct Renderer<'a> {
    pub sections: serde_json::Value,
    pub fixtures: Vec<[Q; 4]>,
    downlights: bool,
    pub spot: Spot,
    tint: [Q; 3],
    clipped: bool,
    fabric: bool,
    studio: bool,
    studio_yaw_deg: Option<crate::fixed::Q>,
    pub gpu: std::rc::Rc<Gpu>,
    pub width: u32,
    pub height: u32,
    pub cameras: Vec<Camera>,
    pub colors: Vec<[u8; 3]>,
    pub color: ID3D11Texture2D,
    engine: std::rc::Rc<Engine>,
    opaque: Vec<Batch>,
    cards: Vec<Batch>,
    points: Vec<crate::visibility::Point>,
    vertices: Buffer,
    raster: Program,
    starts: Buffer,
    bytes: Buffer,
    contacts: Option<[ID3D11ShaderResourceView; 3]>,
    lighting: Option<ID3D11ShaderResourceView>,
    glass: Vec<Batch>,
    maps: Option<&'a crate::maps::Maps>,
    textures: Vec<Textures>,
    refracts: bool,
    through_glass: bool,
    resolve: ID3D11ComputeShader,
    master: bool,
    pub linear: Option<Vec<[i64; 4]>>,
    pub dxil: u64,
}

fn texture_desc(width: u32, height: u32) -> D3D11_TEXTURE2D_DESC {
    crate::d3d::image_desc(
        width,
        height,
        DXGI_FORMAT_R8G8B8A8_UINT,
        D3D11_BIND_UNORDERED_ACCESS,
    )
}

pub const SHADOW_TILE: u32 = 640;

fn opaque_maps(
    gpu: &Gpu,
    vertices: &[Vertex<Wide>],
    opaque: &[Batch],
    lights: &[[Q; 4]],
    size: [u32; 2],
    cameras: &[Camera],
    scale: u32,
) -> Result<[ID3D11ShaderResourceView; 3]> {
    use crate::visibility::{Bins, Point};
    let points = |shadow: bool| {
        opaque
            .iter()
            .filter(move |b| !shadow || !b.emitter)
            .flat_map(|batch| {
                let start = batch.first as usize;
                vertices[start..start + batch.count as usize]
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .map(|tri| {
                        tri.each_ref().map(|v| Point {
                            world: V3::from_array(v.position.map(Wide::value)),
                            side: v.layer[2].value(),
                        })
                    })
            })
    };
    let mut shadow = Bins::new(
        [
            6 * SHADOW_TILE,
            (lights.len() as u32).div_ceil(6) * SHADOW_TILE,
        ],
        true,
    );
    for (i, &[x, y, z, _]) in lights.iter().enumerate() {
        let w = V4::new(ZERO, -ONE, ZERO, y);
        let near = q(35) / q(1000);
        let matrix = crate::camera::Matrix4::from_rows(
            V4::new(ONE, ZERO, ZERO, -x) * (q(2) / q(5)),
            V4::new(ZERO, ZERO, -ONE, z) * (q(2) / q(5)),
            (w - V4::new(ZERO, ZERO, ZERO, near)) * (q(12) / (q(12) - near)),
            w,
        );

        shadow.project(
            points(true),
            matrix,
            [
                (i as u32 % 6) * SHADOW_TILE,
                (i as u32 / 6) * SHADOW_TILE,
                SHADOW_TILE,
                SHADOW_TILE,
            ],
        )?;
    }
    let atlas = shadow.draw(gpu)?;
    let mut contacts = Bins::new(size.map(|v| v * scale), false);
    for camera in cameras {
        contacts.project(
            points(false),
            camera.view_projection,
            camera.tile.map(|v| v * scale),
        )?;
    }
    let pos = contacts.draw(gpu)?;
    Ok([gpu.srv(&atlas[0])?, gpu.srv(&pos[0])?, gpu.srv(&pos[1])?])
}

impl<'a> Renderer<'a> {
    pub fn new(scene: &Scene, opts: &Options, maps: Option<&'a crate::maps::Maps>) -> Result<Self> {
        Self::with_layout(scene, opts, maps, camera::layout(scene, opts)?)
    }
    pub(crate) fn with_layout(
        scene: &Scene,
        opts: &Options,
        maps: Option<&'a crate::maps::Maps>,
        (width, height, cameras): (u32, u32, Vec<Camera>),
    ) -> Result<Self> {
        if opts.pass.needs_bake() && maps.is_none() {
            return Err(Error::new(
                "missing_bake",
                "requested pass requires a baked texture set",
            ));
        }
        let master = opts.focus.sample.is_some();
        if (master || maps.is_some_and(|m| m.linear))
            && opts.adapter != crate::adapter::Adapter::Hardware
        {
            return Err(crate::precision::bad("linear rendering requires hardware"));
        }

        let visible: Vec<usize> = if opts.only.is_empty() {
            (0..scene.parts.len()).collect()
        } else {
            opts.only
                .iter()
                .map(|id| {
                    scene.parts.iter().position(|p| p.id == *id).ok_or_else(|| {
                        Error::new("missing_part", "unknown part in --only").part(id)
                    })
                })
                .collect::<Result<Vec<_>>>()?
        };
        let spot = if let Some((id, [inner, outer, power])) = &opts.focus.spot {
            let p = visible
                .iter()
                .map(|&i| &scene.parts[i])
                .find(|p| &p.id == id)
                .ok_or_else(|| {
                    Error::new("missing_part", "expected a visible --spot source").part(id)
                })?;
            let m = &scene.materials[p.material];
            if m.emissive == [0; 3] {
                return Err(Error::new(
                    "invalid_fixture",
                    "--spot requires a nonzero material emissive color",
                )
                .part(id));
            }
            Spot {
                center: ((p.bounds.min + p.bounds.max) * crate::fixed::MID).to_array(),
                inner_cos: inner.to_radians().cos(),
                axis: p.world.transform_vector3(-V3::Y).normalize().to_array(),
                outer_cos: outer.to_radians().cos(),
                intensity_rgb: crate::material::linear(m.emissive).map(|x| x * *power),
                radius_squared: (p.bounds.extent().max_element() * crate::fixed::MID).powi(2),
            }
        } else {
            Spot::default()
        };
        let mut fixtures = Vec::new();
        let mut tint = [ZERO; 3];
        let downlights = opts.focus.downlights.is_some();
        if let Some(id) = opts
            .focus
            .fixtures
            .as_ref()
            .or(opts.focus.downlights.as_ref())
        {
            for &i in &visible {
                let p = &scene.parts[i];
                let m = &scene.materials[p.material];
                if &m.id == id {
                    if m.emissive == [0; 3] {
                        return Err(Error::new(
                            "invalid_fixture",
                            format!("'{id}' has no emission"),
                        )
                        .part(&p.id));
                    }
                    tint = crate::material::linear(m.emissive);
                    let c = (p.bounds.min + p.bounds.max) * crate::fixed::MID;
                    fixtures.push(c.extend(p.bounds.extent().max_element()).to_array());
                }
            }
            if !(1..=32).contains(&fixtures.len()) {
                return Err(Error::new(
                    "invalid_fixture",
                    format!("'{id}' needs 1..32 visible sources, got {}", fixtures.len()),
                ));
            }
        }
        let colors = palette(scene);
        let DrawData {
            vertices,
            opaque,
            cards,
            glass,
            sections,
        } = vertices(
            scene,
            &colors,
            visible,
            opts.focus.downlights.as_deref(),
            opts.clip,
        )?;
        let (gpu, engine) = Engine::acquire(opts.adapter)?;
        if let Some(m) = maps
            && m.linear
            && m.adapter() != &serde_json::json!(gpu.info)
        {
            return Err(Error::new(
                "stale_bake",
                "actual adapter changed since linear bake",
            ));
        }
        let mut textures = Vec::new();
        if maps.is_some() {
            for (atlas, set) in scene.uv.sets.iter().enumerate() {
                textures.push(Textures {
                    skin: scene.parts.iter().any(|p| {
                        p.atlas == atlas
                            && scene.materials[p.material]
                                .finish
                                .as_ref()
                                .is_some_and(|f| {
                                    matches!(
                                        f.pattern,
                                        crate::material::Pattern::Skin
                                            | crate::material::Pattern::Dermis
                                    )
                                })
                    }),
                    emissive: scene.emissive(atlas),
                    size: set.size,
                    views: Default::default(),
                    // Restrict the largest filter footprint to the dilated gutter.
                    padding: set.padding,
                });
            }
        }
        let previous = engine.vertices.take();
        let vertex_data = if let Some((_, buffer)) = previous.filter(|(data, _)| data == &vertices)
        {
            crate::perf::event("vertex_hit", 1);
            buffer
        } else {
            engine.upload("scene vertices", &vertices)?
        };
        let contacts = if downlights {
            Some(opaque_maps(
                &gpu,
                &vertices,
                &opaque,
                &fixtures,
                [width, height],
                &cameras,
                if cards.is_empty() { 1 } else { 2 },
            )?)
        } else {
            None
        };
        let points = vertices
            .iter()
            .map(|v| crate::visibility::Point {
                world: V3::from_array(v.position.map(Wide::value)),
                side: v.layer[2].value(),
            })
            .collect();
        if vertices.capacity() * size_of::<Vertex<Wide>>() <= 32 << 20 {
            engine
                .vertices
                .replace(Some((vertices, vertex_data.clone())));
        } else {
            drop(vertices);
        }
        let patterns = || {
            scene
                .materials
                .iter()
                .filter_map(|m| m.finish.as_ref().map(|f| f.pattern as u32))
        };
        let mut source = String::from("#define SURFACE 1\n");
        // Only omit code whose material or light cannot occur in this
        // scene. All cameras and passes share the same compiled program.
        for (present, name) in [
            (master, "FRAME_MASTER"),
            (maps.is_some_and(|m| m.linear), "LINEAR_MAPS"),
            (!cards.is_empty(), "GROOM"),
            (downlights, "DOWNLIGHTS"),
            (!fixtures.is_empty(), "FIXTURES"),
            (opts.focus.spot.is_some(), "SPOT"),
            (scene.materials.iter().any(|m| m.coated()), "CLEARCOAT"),
            (
                scene.materials.iter().any(|m| m.refraction.is_some()),
                "REFRACTION",
            ),
            (
                scene.materials.iter().any(|m| m.diffusion_mm.is_some()),
                "DIFFUSION",
            ),
            (patterns().any(|k| k == 24), "DERMIS"),
            (patterns().any(|k| matches!(k, 10..=13)), "ORGANIC_LIGHT"),
            (patterns().any(|k| matches!(k, 15 | 16 | 19..=21)), "SHEEN"),
            (patterns().any(|k| matches!(k, 26 | 30)), "EYES"),
        ] {
            if present {
                source.push_str("#define ");
                source.push_str(name);
                source.push_str(" 1\n");
            }
        }
        source.push_str(RASTER_SOURCE);
        let (surface, resolve_code) = std::thread::scope(|scope| -> Result<_> {
            let program = scope.spawn(|| compute::compile(source.as_bytes(), "raster"));
            let resolve = compile_group(&[crate::resolve::RESOLVE])?;
            Ok((program.join().expect("raster compiler")?, resolve))
        })?;
        let raster = engine.program(&surface)?;
        crate::d3d::integer_instructions(&gpu, &resolve_code[0])?;
        let resolve = gpu.compute(&resolve_code[0])?;
        let bytes = engine.table("byte transfer", crate::resolve::linear_bytes())?;
        let starts = engine.table("sRGB thresholds", crate::resolve::thresholds(8))?;
        let color = texture(&gpu, "offscreen color", texture_desc(width, height))?;
        Ok(Self {
            sections,
            downlights,
            spot,
            fixtures,
            tint,
            clipped: opts.clip.is_some(),
            studio_yaw_deg: scene.studio_yaw_deg,
            studio: scene.groomed() && scene.parts.iter().any(|p| p.cloth.is_some()),
            fabric: scene.parts.iter().any(|p| p.cloth.is_some()),
            gpu,
            width,
            height,
            cameras,
            colors,
            color,
            engine,
            opaque,
            cards,
            points,
            vertices: vertex_data,
            raster,
            starts,
            bytes,
            contacts,
            lighting: None,
            maps,
            textures,
            glass,
            refracts: scene.materials.iter().any(|m| m.refraction.is_some()),
            through_glass: opts.through_glass,
            resolve,
            master,
            linear: None,
            dxil: crate::material::fingerprint(&surface),
        })
    }

    // The sole draw path. The two consumers copy this same color texture
    // to a CPU-readable staging texture or to the preview back buffer.
    pub fn draw(&mut self, pass: Pass) -> Result<()> {
        debug_assert!(!pass.needs_bake() || !self.textures.is_empty());
        // Upload only the channels drawn by this pass, from the selected
        // batches. Preview keeps any already resident views when cycling.
        if let Some(maps) = self.maps {
            let channels: &[usize] = match pass {
                Pass::Shaded => &[0, 1, 2, 3, 4, 5],
                Pass::Furnace => &[0, 1, 2, 5],
                Pass::Anisotropy => &[5],
                Pass::Clearcoat | Pass::ClearcoatRoughness => &[1, 2],
                Pass::BaseColor => &[0],
                Pass::TangentNormal => &[1],
                Pass::Ao | Pass::Metallic | Pass::Roughness => &[2],
                Pass::Emissive => &[3],
                Pass::Curvature | Pass::Thickness => &[4],
                _ => &[],
            };
            for batch in self.opaque.iter().chain(&self.glass).chain(&self.cards) {
                let set = &mut self.textures[batch.atlas];
                if self.cards.iter().any(|b| b.atlas == batch.atlas) && set.views[0].is_none() {
                    set.views[0] = Some(crate::sampler::upload(
                        &self.gpu,
                        maps,
                        batch.atlas,
                        set.size,
                        0,
                        set.padding,
                    )?);
                }
                for &k in channels {
                    if k < maps.images[batch.atlas].len()
                        && (k != 3 || set.emissive)
                        && (k != 4 || pass != Pass::Shaded || set.skin)
                        && set.views[k].is_none()
                    {
                        set.views[k] = Some(crate::sampler::upload(
                            &self.gpu,
                            maps,
                            batch.atlas,
                            set.size,
                            k,
                            set.padding,
                        )?);
                    }
                }
            }
        }
        if matches!(pass, Pass::Shaded | Pass::Furnace) && self.lighting.is_none() {
            self.lighting = Some(self.gpu.sky(self.studio_yaw_deg, || {
                crate::ibl::environment(&self.gpu, self.studio_yaw_deg)
            })?);
        }
        let background = crate::resolve::background(
            match pass {
                Pass::Shaded if self.downlights => [1900000, 1900000, 2200000],
                Pass::Shaded if self.studio => [9758735, 9758735, 10702310],
                Pass::Shaded if !self.cards.is_empty() => [17500000, 17400000, 19100000],
                Pass::Shaded if self.fabric => [19000000, 21300000, 23800000],
                Pass::Shaded => [81400000, 84600000, 86300000],
                Pass::Wireframe => [3800000, 6300000, 9400000],
                Pass::Normal => [9500000, 11200000, 14100000],
                Pass::Depth | Pass::PartId => [0; 3],
                _ => [6500000, 7700000, 10000000],
            },
            pass == Pass::Shaded,
        );
        let multi = pass == Pass::Shaded;
        let scale = if multi && !self.cards.is_empty() {
            2
        } else {
            1
        };
        let [width, height] = [self.width, self.height].map(|v| v * scale);
        let grid = if multi { 2 } else { 1 };
        let make = |name| {
            texture(
                &self.gpu,
                name,
                crate::d3d::image_desc(
                    width * grid,
                    height * grid,
                    DXGI_FORMAT_R32_UINT,
                    D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_UNORDERED_ACCESS,
                ),
            )
        };
        let pixels = make("sample bytes")?;
        let depth_lo = make("depth low")?;
        let depth_hi = make("depth high")?;
        let fault = texture(
            &self.gpu,
            "arithmetic fault address",
            crate::d3d::image_desc(1, 1, DXGI_FORMAT_R32_UINT, D3D11_BIND_UNORDERED_ACCESS),
        )?;
        let hdr_desc = crate::d3d::image_desc(
            width * grid,
            height * grid,
            DXGI_FORMAT_R32G32B32A32_UINT,
            D3D11_BIND_UNORDERED_ACCESS,
        );
        let hdr = self
            .master
            .then(|| texture(&self.gpu, "linear samples", hdr_desc))
            .transpose()?;
        let mut targets = vec![
            Some(self.gpu.uav(&pixels)?),
            Some(self.gpu.uav(&depth_lo)?),
            Some(self.gpu.uav(&depth_hi)?),
            Some(self.gpu.uav(&fault)?),
        ];
        if let Some(image) = &hdr {
            targets.push(Some(self.gpu.uav(image)?));
        }
        let ctx = &self.gpu.ctx;
        unsafe {
            for (view, clear) in targets.iter().zip([background, 0, 1 << 28, u32::MAX, 0]) {
                ctx.ClearUnorderedAccessViewUint(view.as_ref().unwrap(), &[clear; 4]);
            }
            for cam in &self.cameras {
                let draw = |run: &Batch,
                            mode: u32,
                            backdrop: Option<&ID3D11ShaderResourceView>|
                 -> Result<()> {
                    let perspective = cam.lens_mm.is_some() || cam.fov_y_deg.is_some();
                    let mut lights = [[ZERO; 4]; 32];
                    for (dst, src) in lights.iter_mut().zip(&self.fixtures) {
                        *dst = *src;
                    }
                    let atlas = self.textures.get(run.atlas);
                    let constants = Constants {
                        view_projection: cam.view_projection.to_cols_array(),
                        to_eye: if perspective {
                            cam.eye
                        } else {
                            (cam.eye - cam.target).normalize()
                        }
                        .to_array(),
                        pass: pass as u32,
                        up: cam.up.to_array(),
                        flags: u32::from(!self.textures.is_empty())
                            | (u32::from(self.clipped) << 1)
                            | (u32::from(perspective) << 2)
                            | (u32::from(cam.fov_y_deg.is_some()) << 3)
                            | (u32::from(self.downlights) << 4)
                            | (u32::from(atlas.is_some_and(|a| a.views[5].is_some())) << 7)
                            | mode,
                        eye: cam.eye.to_array(),
                        light_count: self.fixtures.len() as u32,
                        tint: self.tint,
                        near: cam.near,
                        lights,
                        spot: self.spot,
                        tile: cam.tile.map(|v| q(v * scale)),
                        reserved: atlas.map_or(0, |a| a.size | ((a.padding.ilog2() + 1) << 16)),
                    }
                    .upload()?;

                    let mut bindings = Bindings::new(&targets);
                    bindings.buffers[10] = Some(&self.vertices);
                    bindings.buffers[12] = Some(&self.starts);
                    bindings.buffers[13] = Some(&self.bytes);
                    bindings.textures[0] = self.lighting.as_ref();
                    if let Some([shadow, lo, hi]) = &self.contacts {
                        bindings.textures[6] = Some(shadow);
                        bindings.textures[7] = Some(lo);
                        bindings.textures[11] = Some(hi);
                    }
                    bindings.textures[9] = backdrop;
                    if let Some(tex) = atlas {
                        for (&slot, view) in [1, 2, 3, 4, 5, 8].iter().zip(&tex.views) {
                            bindings.textures[slot] = view.as_ref();
                        }
                    }
                    let start = run.first as usize;
                    let mut bins = crate::visibility::Bins::surface(
                        [width, height],
                        run.first,
                        mode == 32,
                        multi,
                    );
                    let triangles = self.points[start..start + run.count as usize]
                        .as_chunks::<3>()
                        .0;
                    bins.project(
                        triangles.iter().copied(),
                        cam.view_projection,
                        cam.tile.map(|v| v * scale),
                    )?;
                    bins.dispatch(
                        &self.gpu,
                        &self.engine,
                        &self.raster,
                        bindings,
                        &constants,
                        pass.samples(),
                    )
                };
                for batch in &self.opaque {
                    draw(batch, 0, None)?;
                }
                for batch in &self.cards {
                    draw(batch, 32, None)?;
                }
                if multi && !self.glass.is_empty() {
                    let background_view = if self.refracts
                        && let Some(source) = &hdr
                    {
                        let copy = texture(
                            &self.gpu,
                            "linear refraction background",
                            D3D11_TEXTURE2D_DESC {
                                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                                ..hdr_desc
                            },
                        )?;
                        ctx.CopyResource(&copy, source);
                        self.gpu.check("linear refraction copy", Ok(()))?;
                        Some(self.gpu.srv(&copy)?)
                    } else if self.refracts {
                        let backdrop = texture(
                            &self.gpu,
                            "resolved optical background",
                            crate::d3d::image_desc(
                                width,
                                height,
                                DXGI_FORMAT_R8G8B8A8_UINT,
                                D3D11_BIND_SHADER_RESOURCE,
                            ),
                        )?;
                        crate::resolve::run(&self.gpu, &self.resolve, &pixels, &backdrop, 1)?;
                        Some(self.gpu.srv(&backdrop)?)
                    } else {
                        None
                    };
                    let dir = cam.eye - cam.target;
                    self.glass.sort_by(|a, b| {
                        a.center
                            .dot(dir)
                            .cmp(&b.center.dot(dir))
                            .then(a.first.cmp(&b.first))
                    });
                    for batch in &self.glass {
                        draw(batch, 64, background_view.as_ref())?;
                    }
                } else if pass != Pass::PartId || !self.through_glass {
                    for batch in &self.glass {
                        draw(batch, 0, None)?;
                    }
                }
                self.gpu.check(cam.name, Ok(()))?;
            }
            let at = u32::from_le_bytes(
                self.gpu
                    .read_texture(&fault)?
                    .try_into()
                    .expect("one R32_UINT"),
            );
            if at != u32::MAX {
                let stride = width * grid;
                return Err(Error::new(
                    "gpu_range",
                    format!(
                        "fixed-point arithmetic failed in {pass:?} at sample ({},{})",
                        at % stride,
                        at / stride
                    ),
                ));
            }
            if let Some(source) = hdr {
                let master = texture(
                    &self.gpu,
                    "linear master",
                    D3D11_TEXTURE2D_DESC {
                        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
                        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                        ..hdr_desc
                    },
                )?;
                ctx.CopyResource(&master, &source);
                self.gpu.check("master FLOAT transfer", Ok(()))?;
                self.linear = Some(crate::resolve::linear(
                    &self.gpu.read_master(&master)?,
                    self.width,
                    self.height,
                    grid * scale,
                )?);
            }
            crate::resolve::run(&self.gpu, &self.resolve, &pixels, &self.color, scale)?;
            self.gpu
                .check("draw offscreen", self.gpu.device.GetDeviceRemovedReason())
        }
    }

    pub fn readback(&self) -> Result<Vec<u8>> {
        self.gpu.read_texture(&self.color)
    }
}

#[cfg(all(test, feature = "hardware-tests"))]
mod integer_tests {
    use super::*;
    use crate::cli::{Adapter, Focus, PASSES, View};
    use serde_json::json;

    #[test]
    fn hardware_integer_material_passes_and_reload() {
        let adapter = Adapter::Hardware;
        let source = json!({
            "studio_yaw_deg":32,
            "materials":[{
                "id":"metal","color":[148,83,69],"roughness":q(3)/q(8),
                "metallic":q(3)/q(4),"clearcoat":{"factor":q(1)/q(2),"roughness":q(1)/q(4)},
                "anisotropy":{"flow":"linear","strength":q(1)/q(2)},
                "graph":{"nodes":{
                    "color":{"op":"color","srgb":[176,95,41]},
                    "rough":{"op":"scalar","value":q(3)/q(8)}
                },"outputs":{"base_color":"color","roughness":"rough"}}
            }],
            "parts":[{"part_id":"plate","material":"metal","shape":{"type":"box","size":[1,1,1]}}],
            "bake":{"resolution":256,"seed":131,"ao_samples":1,"ao_radius":q(1)/q(10),"edge_width":q(1)/q(100)}
        });
        let scene = Scene::parse(&serde_json::to_vec(&source).unwrap()).unwrap();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!(
                "integer-lighting-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
        std::fs::create_dir_all(&dir).unwrap();
        crate::bake::evaluate(&scene, Some(&dir), adapter).unwrap();
        let maps = crate::maps::Maps::load(&scene, &dir).unwrap();
        eprintln!("reopened {}", dir.display());
        let options = Options {
            motion: None,
            clip: None,
            only: Vec::new(),
            through_glass: false,
            adapter,
            pass: Pass::Shaded,
            view: View::Front,
            size: 65,
            focus: Focus::default(),
        };
        let mut renderer = Renderer::new(&scene, &options, Some(&maps)).unwrap();
        assert!(renderer.gpu.info.actual == adapter);
        eprintln!("physical or software device: {}", renderer.gpu.info.name);
        let center = 4 * (32 * 65 + 32);
        let mut initial = None;
        for pass in PASSES.into_iter().chain([Pass::Shaded]) {
            renderer.draw(pass).unwrap();
            let image = renderer.readback().unwrap();
            assert_eq!(image.len(), 65 * 65 * 4);
            let rgb: &[u8] = &image[center..center + 3];
            assert_eq!(image[center + 3], 255, "{pass:?}");
            assert_eq!(image[3], 0, "{pass:?}");
            match pass {
                Pass::PartId => assert_eq!(rgb, renderer.colors[0]),
                Pass::BaseColor => assert_eq!(rgb, [176, 95, 41]),
                Pass::Normal | Pass::ViewNormal | Pass::TangentNormal => {
                    assert!(
                        rgb[0].abs_diff(128) <= 1 && rgb[1].abs_diff(128) <= 1 && rgb[2] == 255,
                        "{pass:?} {rgb:?}"
                    );
                }
                Pass::FiberAlpha | Pass::Emissive => assert_eq!(rgb, [0; 3]),
                Pass::Roughness => assert_eq!(rgb, [96; 3]),
                Pass::Metallic => assert_eq!(rgb, [191; 3]),
                Pass::Clearcoat => assert_eq!(rgb, [128; 3]),
                Pass::ClearcoatRoughness => assert_eq!(rgb, [64; 3]),
                Pass::Shaded => {
                    assert_ne!(rgb, &image[..3]);
                    if let Some(first) = &initial {
                        assert_eq!(first, &image)
                    } else {
                        initial = Some(image)
                    }
                }
                Pass::Furnace => assert!(rgb[1] >= rgb[0] && rgb[2] > 0),
                Pass::Thickness | Pass::Ao => assert_eq!(rgb, [255; 3]),
                Pass::Depth | Pass::Curvature => {
                    assert!(rgb[0] > 0 && rgb[0] == rgb[1] && rgb[1] == rgb[2])
                }
                Pass::Anisotropy => assert!(rgb[2].abs_diff(128) <= 1),
                Pass::Wireframe | Pass::UvChecker => assert_ne!(rgb, &image[..3]),
            }
        }
    }

    #[test]
    fn hardware_combined_integer_profiles() {
        let adapter = Adapter::Hardware;
        let (_gpu, engine) = Engine::new(adapter).unwrap();
        let mut source = String::new();
        for flag in [
            "SURFACE",
            "GROOM",
            "FIXTURES",
            "DOWNLIGHTS",
            "SPOT",
            "CLEARCOAT",
            "DIFFUSION",
            "DERMIS",
            "SHEEN",
            "ORGANIC_LIGHT",
            "EYES",
            "REFRACTION",
        ] {
            source.push_str(&format!("#define {flag} 1\n"));
        }
        source.push_str(RASTER_SOURCE);
        let code = compute::compile(source.as_bytes(), "raster").unwrap();
        engine.program(&code).unwrap();
    }
}
