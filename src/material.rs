use crate::fixed::*;
use crate::{
    error::{Error, Result},
    mesh::{Mesh, Shape},
    scene::check_id,
};
use serde::{Deserialize, Serialize};

// One named program per slot, evaluated in the fixed order
// finish -> wear/contamination -> stencil -> tangent-space relief.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub distance_mm: Q,
    pub fov_y_deg: Q,
    pub height_px: u32,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Bake {
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub split_uv: std::collections::BTreeMap<String, Vec<ChartSplit>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub material_boundaries: std::collections::BTreeMap<String, Vec<[u32; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub precision: Option<crate::precision::Policy>,
    #[serde(default = "default_depth")]
    pub bit_depth: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observation: Option<Observation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_chart_px: Option<Q>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolution: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_px_per_mm: Option<Q>,
    pub seed: u32,
    pub ao_samples: u32,
    pub ao_radius: Q,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub atlas_ao_radius: std::collections::BTreeMap<String, Q>,
    pub edge_width: Q,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub atlas_resolutions: std::collections::BTreeMap<String, u32>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChartSplit {
    pub faces: Vec<usize>,
    #[serde(default)]
    pub mirror_u: bool,
}
fn default_depth() -> u8 {
    16
}
impl Bake {
    pub fn validate(&self) -> Result<()> {
        if let Some(policy) = &self.precision {
            policy.validate()?;
        }
        if self
            .min_chart_px
            .is_some_and(|v| !((q(75) / q(100))..=q(16)).contains(&v))
        {
            return Err(Error::new(
                "invalid_bake",
                "min_chart_px must be in 0.75..=16",
            ));
        }
        for (id, &radius) in &self.atlas_ao_radius {
            if !radius.is_finite() || radius <= ZERO {
                return Err(Error::new(
                    "invalid_bake",
                    format!("atlas_ao_radius.{id} must be finite and positive"),
                )
                .part(id));
            }
        }
        if self.observation.as_ref().is_some_and(|o| {
            !o.distance_mm.is_finite()
                || o.distance_mm <= ZERO
                || !(ONE..q(179)).contains(&o.fov_y_deg)
                || o.height_px == 0
        }) {
            return Err(Error::new(
                "invalid_bake",
                "observation requires positive distance_mm, height_px and vertical FOV in [1,179)",
            ));
        }
        if self.resolution.is_none()
            && self.target_px_per_mm.is_none()
            && self.atlas_resolutions.is_empty()
            || self
                .resolution
                .is_some_and(|s| !matches!(s, 256 | 512 | 1024 | 2048 | 4096))
            || self.target_px_per_mm.is_some_and(|d| {
                !d.is_finite() || d <= ZERO || self.resolution.is_some_and(|s| s < 1024)
            })
            || self
                .atlas_resolutions
                .values()
                .any(|s| !matches!(s, 256 | 512 | 1024 | 2048 | 4096))
            || !(1..=64).contains(&self.ao_samples)
            || !self.ao_radius.is_finite()
            || self.ao_radius <= ZERO
            || !self.edge_width.is_finite()
            || self.edge_width <= ZERO
        {
            return Err(Error::new(
                "invalid_bake",
                "expected sizes 256/512/1024/2048/4096 via resolution or atlas_resolutions, or a positive target_px_per_mm (limit >= 1024), ao_samples 1..=64, ao_radius and edge_width finite and positive",
            ));
        }
        Ok(())
    }
}

#[derive(Copy, Clone, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Pattern {
    Paint = 1,
    Brushed,
    Knurl,
    Groove,
    Weave,
    Carbon,
    Turned,
    Friction,
    Braid,
    Skin,
    Iris,
    Hair,
    Cloth,
    Leather,
    Jersey,
    CottonTwill,
    Eva,
    Rubber,
    SpacerMesh,
    Nubuck,
    WovenTape,
    Grain,
    Fiber,
    Dermis,
    Stroma,
    Cornea,
    Scales,
    Chitin,
    Veins,
    BeastEye,
    Keratin,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pigment {
    pub center_mm: V3,
    pub radii_mm: V3,
    pub color: [u8; 3],
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Finish {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pigment: Option<Pigment>,
    pub id: String,
    pub pattern: Pattern,
    pub period_mm: Q,
    pub relief_mm: Q,
    pub roughness_variation: Q,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Substrate {
    pub color: [u8; 3],
    pub metallic: Q,
    pub roughness: Q,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Patina {
    pub id: String,
    pub wear: Q,
    pub scratches: Q,
    pub dirt: Q,
    pub oil: Q,
    pub oxide: Q,
    pub substrate: Option<Substrate>,
    #[serde(default)]
    pub bright_cut: Q,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Clearcoat {
    pub factor: Q,
    pub roughness: Q,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Flow {
    Linear,
    Radial,
    Circumferential,
    Tangent,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Refraction {
    pub ior: Q,
    pub thickness_mm: Q,
    #[serde(default = "coating_ior")]
    pub coating_ior: Q,
}
fn coating_ior() -> Q {
    q(138) / q(100)
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Anisotropy {
    pub strength: Q,
    pub flow: Flow,
    #[serde(default)]
    pub rotation_deg: Q,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_tint: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refraction: Option<Refraction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anisotropy: Option<Anisotropy>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diffusion_mm: Option<[Q; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graph: Option<crate::graph::Graph>,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub atlas: Option<String>,
    #[serde(default)]
    pub self_ao_only: bool,
    pub color: [u8; 3],
    #[serde(default)]
    pub metallic: Q,
    #[serde(default = "matte")]
    pub roughness: Q,
    #[serde(default = "opaque")]
    pub opacity: Q,
    #[serde(default)]
    pub emissive: [u8; 3],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clearcoat: Option<Clearcoat>,
    pub finish: Option<Finish>,
    pub patina: Option<Patina>,
}

fn matte() -> Q {
    q(6) / q(10)
}

fn opaque() -> Q {
    ONE
}

pub fn linear(color: [u8; 3]) -> [Q; 3] {
    color.map(|x| crate::sample::linear(u16::from(x) * 257))
}

fn unit(value: Q, name: &str, layer: &str) -> Result<()> {
    if !(ZERO..=ONE).contains(&value) {
        return Err(Error::new(
            "invalid_material",
            format!("{layer}.{name} must be in [0,1], got {value}"),
        ));
    }
    Ok(())
}

impl Material {
    pub fn coated(&self) -> bool {
        self.clearcoat.is_some()
            || self.graph.as_ref().is_some_and(|g| {
                g.channels()
                    .any(|c| c.clearcoat.is_some() || c.clearcoat_roughness.is_some())
            })
    }
    pub fn directional(&self) -> bool {
        self.anisotropy.is_some()
            || self
                .graph
                .as_ref()
                .is_some_and(|g| g.channels().any(|c| c.anisotropy.is_some()))
    }
    pub fn emits(&self) -> bool {
        self.emissive != [0; 3]
            || self
                .graph
                .as_ref()
                .is_some_and(|g| g.channels().any(|c| c.emissive.is_some()))
    }
    pub fn alpha_map(&self) -> bool {
        self.graph
            .as_ref()
            .is_some_and(|g| g.channels().any(|c| c.opacity.is_some()))
    }
    pub fn translucent(&self) -> bool {
        self.opacity < ONE || self.alpha_map()
    }
    pub fn fiber(&self) -> bool {
        self.finish
            .as_ref()
            .is_some_and(|f| matches!(f.pattern, Pattern::Fiber))
    }

    pub fn linear(&self) -> [Q; 3] {
        linear(self.color)
    }

    pub fn validate(&self, baked: bool) -> Result<()> {
        check_id(&self.id)?;
        if self.refraction.as_ref().is_some_and(|r| {
            !self.translucent()
                || self.fiber()
                || self.metallic != ZERO
                || !(r.ior > ONE
                    && r.ior.is_finite()
                    && r.coating_ior.is_finite()
                    && r.coating_ior >= ONE
                    && r.thickness_mm > ZERO
                    && r.thickness_mm.is_finite())
        }) {
            return Err(Error::new(
                "invalid_material",
                "refraction needs translucent dielectric, ior > 1, coating_ior >= 1 and positive thickness_mm",
            )
            .part(&self.id));
        }
        if !self.directional()
            && self
                .graph
                .as_ref()
                .is_some_and(|g| g.channels().any(|c| c.anisotropy_rotation.is_some()))
        {
            return Err(Error::new(
                "invalid_graph",
                "anisotropy_rotation requires a material or graph anisotropy strength",
            )
            .part(&self.id));
        }
        if self.directional() && (!baked || self.fiber()) {
            return Err(
                Error::new("invalid_material", "anisotropy requires solid bake UVs").part(&self.id),
            );
        }
        if let Some(a) = &self.anisotropy {
            unit(a.strength, "anisotropy.strength", &self.id)?;
            if !a.rotation_deg.is_finite() {
                return Err(Error::new("invalid_material", "non-finite flow angle").part(&self.id));
            }
        }
        if let Some(r) = self.diffusion_mm
            && (r.iter().any(|v| !(*v > ZERO && *v <= q(10)))
                || self.translucent()
                || self.fiber()
                || self.metallic != ZERO)
        {
            return Err(Error::new(
                "invalid_diffusion",
                "expected opaque dielectric and three positive lengths up to 10 mm",
            )
            .part(&self.id));
        }
        if self.graph.is_some() && (!baked || self.fiber()) {
            return Err(Error::new(
                "invalid_graph",
                "material graph requires a solid bake atlas",
            )
            .part(&self.id));
        }
        if let Some(id) = &self.atlas {
            check_id(id)?;
        }
        unit(self.metallic, "metallic", &self.id)?;
        unit(self.roughness, "roughness", &self.id)?;
        if let Some(c) = &self.clearcoat {
            unit(c.factor, "clearcoat.factor", &self.id)?;
            unit(c.roughness, "clearcoat.roughness", &self.id)?;
        }
        if !(self.opacity > ZERO && self.opacity <= ONE) {
            return Err(Error::new(
                "invalid_material",
                format!("{}.opacity must be in (0,1]", self.id),
            ));
        }
        if !baked
            && (self.self_ao_only
                || self.finish.is_some()
                || self.patina.is_some()
                || self.atlas.is_some())
        {
            return Err(Error::new(
                "missing_bake",
                format!(
                    "material {} uses texture layers but the spec has no bake settings",
                    self.id
                ),
            ));
        }
        if let Some(f) = &self.finish {
            if let Some(a) = &f.pigment
                && (!(matches!(
                    f.pattern,
                    Pattern::Scales | Pattern::Chitin | Pattern::Keratin
                )) || !a.center_mm.is_finite()
                    || !a.radii_mm.is_finite()
                    || a.radii_mm.min_element() <= ZERO)
            {
                return Err(Error::new(
                    "invalid_material",
                    "local pigment needs positive radii on scales, chitin or keratin",
                ));
            }
            check_id(&f.id)?;
            if !f.period_mm.is_finite()
                || f.period_mm <= ZERO
                || !(ZERO..=f.period_mm * MID).contains(&f.relief_mm)
            {
                return Err(Error::new(
                    "invalid_material",
                    format!(
                        "{}: period_mm must be positive, relief_mm must be 0 to half the period",
                        f.id
                    ),
                ));
            }
            unit(f.roughness_variation, "roughness_variation", &f.id)?;
        }
        if let Some(p) = &self.patina {
            check_id(&p.id)?;
            unit(p.bright_cut, "bright_cut", &p.id)?;
            if p.bright_cut > ZERO && p.substrate.is_none() {
                return Err(Error::new(
                    "invalid_material",
                    format!("{}: bright_cut requires substrate", p.id),
                ));
            }
            if let Some(s) = &p.substrate {
                unit(s.metallic, "substrate.metallic", &p.id)?;
                unit(s.roughness, "substrate.roughness", &p.id)?;
            }
            if self.finish.as_ref().is_some_and(|f| f.id == p.id) {
                return Err(Error::new(
                    "duplicate_layer",
                    format!("{}/{}", self.id, p.id),
                ));
            }
            for (value, name) in [
                (p.wear, "wear"),
                (p.scratches, "scratches"),
                (p.dirt, "dirt"),
                (p.oil, "oil"),
                (p.oxide, "oxide"),
            ] {
                unit(value, name, &p.id)?;
            }
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize, Clone, Copy, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Projection {
    #[default]
    Planar,
    Cylindrical,
    Annular,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Decal {
    pub id: String,
    pub text: String,
    pub center: V3,
    pub right: V3,
    pub up: V3,
    pub height_mm: Q,
    pub color: [u8; 3],
    pub engraving_mm: Q,
    #[serde(default)]
    pub projection: Projection,
    #[serde(default = "single")]
    pub repeat: u32,
}
fn single() -> u32 {
    1
}

impl Decal {
    pub fn validate(&self) -> Result<()> {
        check_id(&self.id)?;
        if !(1..=128).contains(&self.repeat)
            || (self.projection == Projection::Planar && self.repeat != 1)
        {
            return Err(Error::new(
                "invalid_decal",
                format!(
                    "{}: repeat requires cylindrical or annular projection, 1..=128",
                    self.id
                ),
            ));
        }
        if self.projection != Projection::Planar {
            let outward = V3::new(self.center.x, ZERO, self.center.z);
            let valid = match self.projection {
                Projection::Cylindrical => self
                    .right
                    .cross(self.up)
                    .abs_diff_eq(outward.normalize(), q(1) / q(100000u128)),
                Projection::Annular => {
                    self.up
                        .abs_diff_eq(outward.normalize(), q(1) / q(100000u128))
                        && self.right.y.abs() < (q(1) / q(100000u128))
                }
                Projection::Planar => unreachable!(),
            };
            if outward.length_squared() == ZERO || !valid {
                return Err(Error::new(
                    "invalid_decal",
                    format!(
                        "{}: expected radial normal (cylinder) or radial up vector with an axial normal (annulus)",
                        self.id
                    ),
                ));
            }
        }
        if self.text.trim().is_empty()
            || self.text.len() > 32
            || self.text.split('|').any(|s| s.trim().is_empty())
            || (self.projection == Projection::Planar && self.text.contains('|'))
            || !self
                .text
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b" .-/|:+".contains(&c))
        {
            return Err(Error::new(
                "invalid_decal",
                format!(
                    "{}: expected 1..32 characters from A-Z 0-9 space . - / : + with nonempty | groups only on curved tracks",
                    self.id
                ),
            ));
        }
        if !self.center.is_finite()
            || !self.right.is_normalized()
            || !self.up.is_normalized()
            || self.right.dot(self.up).abs() > (q(1) / q(100000u128))
            || !self.height_mm.is_finite()
            || self.height_mm <= ZERO
            || !(ZERO..=self.height_mm / q(7)).contains(&self.engraving_mm)
        {
            return Err(Error::new(
                "invalid_decal",
                format!(
                    "{}: expected finite center, orthonormal right and up, positive height_mm, engraving_mm in [0,height_mm/7]",
                    self.id
                ),
            ));
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Graduations {
    pub id: String,
    pub count: u32,
    pub major_every: u32,
    pub start_deg: Q,
    pub edge_y: Q,
    pub length_mm: Q,
    pub width_mm: Q,
    pub engraving_mm: Q,
    pub color: [u8; 3],
}
impl Graduations {
    pub fn validate(&self) -> Result<()> {
        check_id(&self.id)?;
        if !(2..=2048).contains(&self.count)
            || self.major_every == 0
            || !self.count.is_multiple_of(self.major_every)
            || !self.edge_y.is_finite()
            || !self.start_deg.is_finite()
            || !self.length_mm.is_finite()
            || self.length_mm == ZERO
            || !self.width_mm.is_finite()
            || self.width_mm <= ZERO
            || !(ZERO..=self.width_mm).contains(&self.engraving_mm)
        {
            return Err(Error::new(
                "invalid_graduations",
                format!(
                    "{}: require 2..=2048 marks, a divisor major_every, finite start_deg and edge_y, signed nonzero length, positive width and depth in [0,width]",
                    self.id
                ),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HighSpec {
    pub cage: Q,
    pub shape: Shape,
}

pub struct HighMesh {
    pub cage: Q,
    pub mesh: Mesh,
}

// Stable FNV-1a content key. Used to reject stale bake outputs after editing.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    extend_fingerprint(0xcbf29ce484222325u64, bytes)
}
pub fn extend_fingerprint(initial: u64, bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(initial, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}
