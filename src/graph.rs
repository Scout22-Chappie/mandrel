//! Compile named, typed value graphs to straight-line SM5. Only generated
//! registers and finite numeric literals enter shader source.
use crate::fixed::*;
use crate::{
    error::{Error, Result},
    material::Material,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    path::PathBuf,
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Graph {
    pub nodes: BTreeMap<String, Node>,
    pub outputs: Channels,
    #[serde(default)]
    pub layers: Vec<Layer>,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Channels {
    pub base_color: Option<String>,
    pub anisotropy: Option<String>,
    pub anisotropy_rotation: Option<String>,
    pub clearcoat: Option<String>,
    pub clearcoat_roughness: Option<String>,
    pub roughness: Option<String>,
    pub metallic: Option<String>,
    pub ao: Option<String>,
    pub height_mm: Option<String>,
    pub normal: Option<String>,
    pub emissive: Option<String>,
    pub opacity: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub id: String,
    pub mask: String,
    pub blend: Blend,
    pub channels: Channels,
}
#[derive(Serialize, Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    Mix,
    Multiply,
    Add,
    Screen,
}
#[derive(Serialize, Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    X,
    Y,
    Z,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectedPhoto {
    image: String,
    camera: crate::fit::Camera,
    gain: V3,
    weight: Q,
}
#[derive(Serialize, Deserialize, Copy, Clone)]
#[serde(rename_all = "snake_case")]
pub enum Shape2d {
    RoundedRect,
    ChamferRect,
    Capsule,
    Chevron,
    Ring,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    Scalar {
        value: Q,
    },
    LinearColor {
        value: V3,
        space: crate::precision::Space,
    },
    Color {
        srgb: [u8; 3],
    },
    Vector {
        value: V3,
    },
    LocalMm,
    WorldMm,
    ReliefCurvature,
    ReliefAo,
    Combine {
        x: String,
        y: String,
        z: String,
    },
    Rotate2d {
        coord: String,
        #[serde(default)]
        center: [Q; 2],
        angle: String,
    },
    Repeat {
        coord: String,
        pitch: Vec<Q>,
        #[serde(default)]
        stagger: Q,
        count: Option<Vec<u32>>,
        seed: u32,
    },
    CellId {
        input: String,
    },
    Fbm {
        coord: String,
        period: Q,
        octaves: u8,
        lacunarity: Q,
        gain: Q,
        ridge: bool,
        seed: u32,
    },
    Voronoi {
        coord: String,
        period: Q,
        dimensions: u8,
        jitter: Q,
        seed: u32,
    },
    Streak {
        coord: String,
        direction: V3,
        period: Q,
        stretch: Q,
        seed: u32,
    },
    PanelGrid {
        coord: String,
        size: [Q; 2],
        groove: Q,
        chamfer: Q,
        #[serde(default)]
        miter: Q,
        #[serde(default)]
        notch: Q,
        #[serde(default)]
        subdiv: u8,
        seed: u32,
    },
    HexGrid {
        coord: String,
        pitch: Q,
        wall: Q,
        seed: u32,
    },
    Sdf2d {
        coord: String,
        shape: Shape2d,
        size: Option<[Q; 2]>,
        radius: Option<Q>,
        chamfer: Option<Q>,
        stroke: Option<Q>,
    },
    Stencil {
        coord: String,
        text: String,
        height: Q,
        stroke: Q,
        spacing: Q,
    },
    Uv,
    SurfaceNormal,
    Curvature,
    Occlusion,
    Thickness,
    Elevation,
    Component {
        input: String,
        axis: Axis,
    },
    Add {
        a: String,
        b: String,
    },
    Subtract {
        a: String,
        b: String,
    },
    Multiply {
        a: String,
        b: String,
    },
    Min {
        a: String,
        b: String,
    },
    Max {
        a: String,
        b: String,
    },
    Mix {
        a: String,
        b: String,
        mask: String,
    },
    Curve {
        input: String,
        points: Vec<[Q; 2]>,
    },
    Gradient {
        input: String,
        stops: Vec<(Q, [u8; 3])>,
    },
    Invert {
        input: String,
    },
    Abs {
        input: String,
    },
    Smooth {
        input: String,
        range: [Q; 2],
    },
    Noise {
        coord: String,
        period: Q,
        seed: u32,
    },
    Wave {
        input: String,
        period: Q,
    },
    Tile {
        coord: String,
        size: [Q; 2],
        stagger: Q,
        joint: Q,
    },
    Distance {
        coord: String,
        center: V3,
        radius: Q,
    },
    Warp {
        coord: String,
        offset: String,
    },
    Project {
        coord: String,
        origin: V3,
        u: V3,
        v: V3,
    },
    SurfaceStroke {
        part: String,
        geometry: Option<String>,
        radius_mm: Q,
        hardness: Q,
        segments: Vec<SurfaceSegment>,
    },
    Stroke {
        coord: String,
        points: Vec<V3>,
        radius: Q,
        hardness: Q,
        #[serde(default)]
        cubic: bool,
    },
    Image {
        path: PathBuf,
        #[serde(skip_serializing_if = "Option::is_none")]
        space: Option<crate::precision::Space>,
        #[serde(default)]
        delight: bool,
        quilt: Option<crate::sample::Quilt>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        photometric_weight: bool,
    },
    PhotoBlend {
        base: String,
        views: Vec<ProjectedPhoto>,
    },
    SampleAlpha {
        image: String,
        coord: String,
        period: Q,
        #[serde(default)]
        blur: Q,
    },
    Sample {
        image: String,
        coord: String,
        period: Q,
        #[serde(default)]
        triplanar: bool,
        #[serde(default)]
        blur: Q,
    },
    Luma {
        input: String,
    },
    Clamp01 {
        input: String,
    },
    Polynomial {
        input: String,
        coefficients: Vec<Q>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Scalar,
    Color,
    Vector,
    Texture,
}
impl Kind {
    fn hlsl(self) -> &'static str {
        match self {
            Self::Scalar => "uint2",
            Self::Color | Self::Vector => "G3",
            Self::Texture => "uint3",
        }
    }
}
fn error(code: &'static str, id: &str, msg: impl Into<String>) -> Error {
    Error::new(code, msg).details(json!({"node":id}))
}
// Graph constants are signed Q31.32. Preserve the sign and all 32
// fractional bits as two integer words in the generated program.
fn lit(v: Q) -> String {
    let numerator = (v * q(1u64 << 32)).round();
    if !numerator.is_finite()
        || numerator <= q(i64::MIN)
        || numerator > q(i64::MAX)
        || v != ZERO && numerator == ZERO
    {
        return String::from("invalidG()");
    }
    let bits = numerator.int() as u64;
    format!("uint2({}u,{}u)", bits as u32, bits >> 32)
}
fn vec3(v: V3) -> String {
    format!("g3({},{},{})", lit(v.x), lit(v.y), lit(v.z))
}
fn rgb(v: [u8; 3]) -> String {
    vec3(V3::from_array(
        v.map(|v| crate::sample::linear(u16::from(v) * 257)),
    ))
}

type SourceInfo = (usize, usize, usize, u64, crate::texel::Sample, bool);
#[derive(Default)]
pub struct Compiled {
    linear: bool,
    pub world_materials: BTreeSet<usize>,
    pub code: String,
    pub texels: Vec<[crate::gpu_fixed::Wide; 4]>,
    sources: BTreeMap<String, SourceInfo>,
    pub reports: BTreeMap<String, serde_json::Value>,
}
struct Compiler<'a> {
    parts: &'a [crate::scene::Part],
    slot: usize,
    graph: &'a Graph,
    active: BTreeSet<String>,
    values: BTreeMap<String, (Kind, String)>,
    code: String,
    program: &'a mut Compiled,
    height_phase: bool,
    strokes: BTreeMap<String, serde_json::Value>,
    images: BTreeMap<String, serde_json::Value>,
}
impl Compiler<'_> {
    fn expect(&mut self, id: &str, want: Kind) -> Result<String> {
        let (kind, v) = self.eval(id)?;
        if kind != want {
            return Err(error(
                "graph_type",
                id,
                format!("expected {want:?}, found {kind:?}"),
            ));
        }
        Ok(v)
    }
    fn eval(&mut self, id: &str) -> Result<(Kind, String)> {
        if let Some(value) = self.values.get(id) {
            return Ok(value.clone());
        }
        if self.active.len() >= 48 {
            return Err(error("invalid_graph", id, "graph path exceeds 48 nodes"));
        }
        if !self.active.insert(id.into()) {
            return Err(error("graph_cycle", id, "cyclic node reference"));
        }
        let invalid = |s: &str| error("invalid_graph", id, s);
        let finite = |x: Q| {
            if x.is_finite() {
                Ok(lit(x))
            } else {
                Err(invalid("non-finite number"))
            }
        };
        let positive = |x: Q| {
            if x > ZERO {
                finite(x)
            } else {
                Err(invalid("expected positive scale"))
            }
        };
        let vector = |p: V3| {
            if p.is_finite() {
                Ok(vec3(p))
            } else {
                Err(invalid("non-finite coordinate"))
            }
        };
        let n = self
            .graph
            .nodes
            .get(id)
            .ok_or_else(|| error("missing_node", id, "unknown graph input"))?;
        use Kind::{Color as C, Scalar as S, Texture as I, Vector as V};
        use Node::*;
        let (ty, expr) = match n {
            Scalar { value } => (S, finite(*value)?),
            LinearColor { value, space } => (C, vec3(space.linear(*value))),
            Color { srgb } => (C, rgb(*srgb)),
            Vector { value } => (V, vector(*value)?),
            WorldMm => (V, "gmul(g.world,gi(1000))".into()),
            ReliefAo | ReliefCurvature if self.height_phase => {
                return Err(error(
                    "graph_cycle",
                    id,
                    "relief cannot feed height or its mask",
                ));
            }
            ReliefAo => (S, "relief.ao".into()),
            ReliefCurvature => (S, "relief.curvature".into()),
            Combine { x, y, z } => (
                V,
                format!(
                    "g3({},{},{})",
                    self.expect(x, S)?,
                    self.expect(y, S)?,
                    self.expect(z, S)?
                ),
            ),
            Rotate2d {
                coord,
                center,
                angle,
            } => (
                V,
                format!(
                    "graphRotate({},g2({},{}),{})",
                    self.expect(coord, V)?,
                    finite(center[0])?,
                    finite(center[1])?,
                    self.expect(angle, S)?
                ),
            ),
            Repeat {
                coord,
                pitch,
                stagger,
                count,
                seed,
            } => {
                if !(2..=3).contains(&pitch.len())
                    || !(ZERO..=ONE).contains(stagger)
                    || count.as_ref().is_some_and(|c| {
                        c.len() != pitch.len() || c.iter().any(|&v| !(1..=16777216).contains(&v))
                    })
                {
                    return Err(invalid(
                        "repeat requires 2 or 3 pitches, matching positive counts and stagger in [0,1]",
                    ));
                }
                let mut step = V3::splat(ONE);
                let mut limit = V3::ZERO;
                for (i, &p) in pitch.iter().enumerate() {
                    positive(p)?;
                    step[i] = p;
                    if let Some(c) = count {
                        limit[i] = q(c[i]);
                    }
                }
                let p = self.expect(coord, V)?;
                let k = self.values.len();
                writeln!(
                    self.code,
                    "G4 cell_v{k}=graphRepeat({p},{},{},{},{},{}u);",
                    vec3(step),
                    vec3(limit),
                    lit(*stagger),
                    pitch.len() == 3,
                    seed
                )
                .unwrap();
                (V, format!("cell_v{k}.xyz"))
            }
            CellId { input } => {
                let var = self.expect(input, V)?;
                if !matches!(self.graph.nodes[input], Repeat { .. }) {
                    return Err(error("graph_type", id, "cell_id requires repeat"));
                }
                (S, format!("cell_{var}.w"))
            }
            Fbm {
                coord,
                period,
                octaves,
                lacunarity,
                gain,
                ridge,
                seed,
            } => {
                if !(2..=8).contains(octaves)
                    || !(*lacunarity > ONE && *gain > ZERO && *gain <= ONE)
                {
                    return Err(invalid(
                        "fbm requires 2..8 octaves, lacunarity > 1, gain in (0,1]",
                    ));
                }
                positive(*period / lacunarity.powi(i32::from(*octaves) - 1))?;
                (
                    S,
                    format!(
                        "graphFbm(gdiv({},{}),{}u,{},{},{},{}u)",
                        self.expect(coord, V)?,
                        positive(*period)?,
                        octaves,
                        finite(*lacunarity)?,
                        lit(*gain),
                        ridge,
                        seed
                    ),
                )
            }
            Voronoi {
                coord,
                period,
                dimensions,
                jitter,
                seed,
            } => {
                if !matches!(dimensions, 2 | 3) || !(ZERO..=ONE).contains(jitter) {
                    return Err(invalid(
                        "voronoi requires dimensions 2 or 3 and jitter in [0,1]",
                    ));
                }
                (
                    V,
                    format!(
                        "graphVoronoi(gdiv({},{}),{},{},{}u)",
                        self.expect(coord, V)?,
                        positive(*period)?,
                        *dimensions == 3,
                        lit(*jitter),
                        seed
                    ),
                )
            }
            Streak {
                coord,
                direction,
                period,
                stretch,
                seed,
            } => {
                if *stretch <= ONE {
                    return Err(invalid("streak stretch must exceed one"));
                }
                let axis = direction
                    .try_normalize()
                    .ok_or_else(|| invalid("expected nonzero streak direction"))?;
                (
                    S,
                    format!(
                        "graphStreak(gdiv({},{}),{},{},{}u)",
                        self.expect(coord, V)?,
                        positive(*period)?,
                        vec3(axis),
                        finite(*stretch)?,
                        seed
                    ),
                )
            }
            PanelGrid {
                coord,
                size: [w, h],
                groove,
                chamfer,
                miter,
                notch,
                subdiv,
                seed,
            } => {
                // Each split leaves at least 40 percent of the parent span.
                if *subdiv > 3
                    || !(*miter >= ZERO && *notch >= ZERO)
                    || *groove + TWO * (*chamfer + (*miter).max(*notch))
                        >= (*w).min(*h) * (q(2) / q(5)).powi(i32::from(*subdiv))
                {
                    return Err(invalid(
                        "panel cuts must fit smallest possible leaf and subdiv must be 0..3",
                    ));
                }
                (
                    V,
                    format!(
                        "graphPanel(gxy({}),g2({},{}),{},{},{},{},{}u,{}u)",
                        self.expect(coord, V)?,
                        positive(*w)?,
                        positive(*h)?,
                        positive(*groove)?,
                        positive(*chamfer)?,
                        lit(*miter),
                        lit(*notch),
                        subdiv,
                        seed
                    ),
                )
            }
            HexGrid {
                coord,
                pitch,
                wall,
                seed,
            } => {
                if wall >= pitch {
                    return Err(invalid("hex wall must be smaller than pitch"));
                }
                (
                    V,
                    format!(
                        "graphHex(gxy({}),{},{},{}u)",
                        self.expect(coord, V)?,
                        positive(*pitch)?,
                        positive(*wall)?,
                        seed
                    ),
                )
            }
            Sdf2d {
                coord,
                shape,
                size,
                radius,
                chamfer,
                stroke,
            } => {
                use Shape2d::*;
                let p = self.expect(coord, V)?;
                let dims = if let Some([w, h]) = size {
                    format!("g2({},{})", positive(*w)?, positive(*h)?)
                } else {
                    String::new()
                };
                let expr = match (shape, *size, *radius, *chamfer, *stroke) {
                    (RoundedRect, Some([w, h]), Some(r), None, None) if TWO * r <= w.min(h) => {
                        format!("graphRound(gxy({p}),{dims},{})", positive(r)?)
                    }
                    (ChamferRect, Some([w, h]), None, Some(c), None) if TWO * c <= w.min(h) => {
                        format!("graphChamfer(gxy({p}),{dims},{})", positive(c)?)
                    }
                    (Capsule, Some([w, h]), None, None, None) => {
                        format!("graphRound(gxy({p}),{dims},{})", lit(w.min(h) * MID))
                    }
                    (Chevron, Some(_), None, None, Some(t)) => {
                        format!("graphChevron(gxy({p}),{dims},{})", positive(t)?)
                    }
                    (Ring, None, Some(r), None, Some(t)) if t < TWO * r => {
                        format!(
                            "gsub(gabs(gsub(glength(gxy({p})),{})),gmul(GHALF,{}))",
                            positive(r)?,
                            positive(t)?
                        )
                    }
                    _ => return Err(invalid("invalid or extraneous dimensions for sdf2d shape")),
                };
                (S, expr)
            }
            Stencil {
                coord,
                text,
                height,
                stroke,
                spacing,
            } => {
                if !(1..=128).contains(&text.len())
                    || text.trim().is_empty()
                    || !text.bytes().all(|c| {
                        c.is_ascii_uppercase() || c.is_ascii_digit() || b" -./:+".contains(&c)
                    })
                    || *spacing < ZERO
                    || stroke > height
                {
                    return Err(invalid(
                        "stencil needs 1..128 supported bytes, nonnegative spacing and stroke <= height",
                    ));
                }
                let first = self.program.texels.len();
                for c in text.bytes() {
                    for word in crate::stencil::glyph(c) {
                        for [a, b] in word.to_le_bytes().as_chunks::<2>().0 {
                            self.program.texels.push(crate::gpu_fixed::pack([
                                q(a >> 4),
                                q(a & 15),
                                q(b >> 4),
                                q(b & 15),
                            ])?);
                        }
                    }
                }
                (
                    S,
                    format!(
                        "graphStencil(gxy({}),{first}u,{}u,{},{},{})",
                        self.expect(coord, V)?,
                        text.len(),
                        positive(*height)?,
                        positive(*stroke)?,
                        finite(*spacing)?
                    ),
                )
            }
            LocalMm => (V, "g.p".into()),
            Uv => (V, "g.uv".into()),
            SurfaceNormal => (V, "g.n".into()),
            Curvature => (S, "g.geom.x".into()),
            Occlusion => (S, "g.orm.x".into()),
            Thickness => (S, "g.geom.y".into()),
            Elevation => (S, "g.geom.z".into()),
            Component { input, axis } => {
                let (k, x) = self.eval(input)?;
                if !matches!(k, V | C) {
                    return Err(error("graph_type", id, "component needs color or vector"));
                }
                (
                    S,
                    format!(
                        "{x}.{}",
                        match axis {
                            Axis::X => "x",
                            Axis::Y => "y",
                            Axis::Z => "z",
                        }
                    ),
                )
            }
            Add { a, b } | Subtract { a, b } | Multiply { a, b } | Min { a, b } | Max { a, b } => {
                let (x, a) = self.eval(a)?;
                let (y, b) = self.eval(b)?;
                if x == I || y == I || x != y && x != S && y != S {
                    return Err(error("graph_type", id, "incompatible operands"));
                }
                (
                    if x == S { y } else { x },
                    match n {
                        Add { .. } => format!("gadd({a},{b})"),
                        Subtract { .. } => format!("gsub({a},{b})"),
                        Multiply { .. } => format!("gmul({a},{b})"),
                        Min { .. } => format!("gmin({a},{b})"),
                        _ => format!("gmax({a},{b})"),
                    },
                )
            }
            Mix { a, b, mask } => {
                let (ty, x) = self.eval(a)?;
                if ty == I {
                    return Err(error("graph_type", id, "sample textures before mixing"));
                }
                let y = self.expect(b, ty)?;
                let m = self.expect(mask, S)?;
                (ty, format!("gmix({x},{y},gunit({m}))"))
            }
            Invert { input } => (S, format!("gsub(GONE,{})", self.expect(input, S)?)),
            Abs { input } => (S, format!("gabs({})", self.expect(input, S)?)),
            Clamp01 { input } => (S, format!("gunit({})", self.expect(input, S)?)),
            Polynomial {
                input,
                coefficients,
            } => {
                if !(2..=9).contains(&coefficients.len()) {
                    return Err(invalid("polynomial degree must be 1..8"));
                }
                let x = self.expect(input, S)?;
                let mut out = String::from("GZERO");
                for &a in coefficients.iter().rev() {
                    out = format!("gadd(gmul({out},{x}),{})", finite(a)?)
                }
                (S, out)
            }
            Luma { input } => (S, format!("gluma({})", self.expect(input, C)?)),
            Smooth {
                input,
                range: [a, b],
            } => {
                if a >= b {
                    return Err(invalid("smooth range must increase"));
                }
                (
                    S,
                    format!(
                        "gsmooth({},{},{})",
                        finite(*a)?,
                        finite(*b)?,
                        self.expect(input, S)?
                    ),
                )
            }
            Curve { input, .. } | Gradient { input, .. } => {
                let x = self.expect(input, S)?;
                let (kind, stops) = match n {
                    Curve { points, .. } => (
                        S,
                        points
                            .iter()
                            .map(|&[t, y]| Ok((t, finite(y)?)))
                            .collect::<Result<Vec<_>>>()?,
                    ),
                    Gradient { stops, .. } => {
                        (C, stops.iter().map(|&(t, c)| (t, rgb(c))).collect())
                    }
                    _ => unreachable!(),
                };
                if !(2..=32).contains(&stops.len()) || stops.windows(2).any(|w| w[0].0 >= w[1].0) {
                    return Err(invalid("need 2..32 strictly increasing stops"));
                }
                let mut out = stops[0].1.clone();
                for w in stops.windows(2) {
                    out = format!(
                        "gmix({out},{},gunit(gdiv(gsub({x},{}),{})))",
                        w[1].1,
                        finite(w[0].0)?,
                        positive(w[1].0 - w[0].0)?
                    )
                }
                (kind, out)
            }
            Noise {
                coord,
                period,
                seed,
            } => (
                S,
                format!(
                    "gnoise(gdiv({},{}),{}u)",
                    self.expect(coord, V)?,
                    positive(*period)?,
                    seed
                ),
            ),
            Wave { input, period } => (
                S,
                format!("gwave({},{})", self.expect(input, S)?, positive(*period)?),
            ),
            Tile {
                coord,
                size,
                stagger,
                joint,
            } => {
                if !(ZERO..=ONE).contains(stagger) || *joint >= size[0].min(size[1]) {
                    return Err(invalid("invalid stagger or joint"));
                }
                (
                    S,
                    format!(
                        "graphTile(gxy({}),g2({},{}),{},{})",
                        self.expect(coord, V)?,
                        positive(size[0])?,
                        positive(size[1])?,
                        lit(*stagger),
                        positive(*joint)?
                    ),
                )
            }
            Distance {
                coord,
                center,
                radius,
            } => (
                S,
                format!(
                    "gsub(glength(gsub({},{})),{})",
                    self.expect(coord, V)?,
                    vector(*center)?,
                    positive(*radius)?
                ),
            ),
            Warp { coord, offset } => (
                V,
                format!(
                    "gadd({},{})",
                    self.expect(coord, V)?,
                    self.expect(offset, V)?
                ),
            ),
            Project {
                coord,
                origin,
                u,
                v,
            } => {
                if !u.is_normalized()
                    || !v.is_normalized()
                    || u.dot(*v).abs() > (q(1) / q(100000u128))
                {
                    return Err(invalid("projection axes must be orthonormal"));
                }
                (
                    V,
                    format!(
                        "graphPlane(gsub({},{}), {}, {})",
                        self.expect(coord, V)?,
                        vector(*origin)?,
                        vec3(*u),
                        vec3(*v)
                    ),
                )
            }
            SurfaceStroke {
                part,
                geometry,
                radius_mm,
                hardness,
                segments,
            } => {
                if segments.is_empty() || !(ZERO..ONE).contains(hardness) || *radius_mm <= ZERO {
                    return Err(invalid(
                        "expected face segments, positive radius_mm and hardness in [0,1)",
                    ));
                }
                let i = self
                    .parts
                    .iter()
                    .position(|p| p.id == *part)
                    .ok_or_else(|| invalid("unknown stroke part"))?;
                let p = &self.parts[i];
                if p.material != self.slot
                    || p.owner != i
                    || self
                        .parts
                        .iter()
                        .enumerate()
                        .any(|(j, o)| o.owner == i && j != i)
                {
                    return Err(invalid(
                        "surface stroke requires independent part UVs and assigned material",
                    ));
                }
                let base: usize = self.parts[..i].iter().map(|p| p.mesh.triangles.len()).sum();
                let start = self.program.texels.len();
                prepare_stroke(
                    p,
                    geometry.as_deref(),
                    segments,
                    TWO * *radius_mm / (ONE + *hardness),
                    &mut self.program.texels,
                )?;
                let rows = self.program.texels.len() - start;
                let faces = p.mesh.triangles.len();
                self.strokes.insert(
                    id.to_owned(),
                    json!({"faces":faces,"records":rows-faces.div_ceil(32),"bytes":rows*128}),
                );
                let [a, b, c] = p.world.basis.0.map(vec3);
                (
                    S,
                    format!(
                        "graphSurfaceStroke(g.p,g.part,g.face,{i}u,{base}u,{start}u,{a},{b},{c},{},{})",
                        positive(*radius_mm)?,
                        lit(*hardness)
                    ),
                )
            }
            Stroke {
                coord,
                points,
                radius,
                hardness,
                cubic,
            } => {
                if points.is_empty()
                    || points.len() > 256
                    || points.iter().any(|p| !p.is_finite())
                    || !(ZERO..ONE).contains(hardness)
                    || *cubic && (points.len() < 4 || !(points.len() - 1).is_multiple_of(3))
                {
                    return Err(invalid(
                        "stroke needs finite controls, cubic 3n+1, hardness in [0,1)",
                    ));
                }
                let mut path = vec![points[0]];
                if *cubic {
                    for p in points.windows(4).step_by(3) {
                        for j in 1..=24 {
                            let t = q(j) / q(24);
                            let s = ONE - t;
                            path.push(
                                s * s * s * p[0]
                                    + q(3) * s * t * (s * p[1] + t * p[2])
                                    + t * t * t * p[3],
                            )
                        }
                    }
                } else {
                    path.extend_from_slice(&points[1..])
                }
                if path.windows(2).any(|v| v[0] == v[1]) {
                    return Err(invalid("zero-length stroke segment"));
                }
                let start = self.program.texels.len();
                for p in &path {
                    self.program
                        .texels
                        .push(crate::gpu_fixed::pack(p.extend(ONE).to_array())?);
                }
                (
                    S,
                    format!(
                        "graphStroke({},{start}u,{}u,{},{})",
                        self.expect(coord, V)?,
                        path.len(),
                        positive(*radius)?,
                        lit(*hardness)
                    ),
                )
            }
            Image {
                path,
                space,
                delight,
                quilt,
                photometric_weight,
            } => {
                if *photometric_weight && (!delight || quilt.is_some()) {
                    return Err(invalid("photometric_weight requires unquilted delight"));
                }
                let key = serde_json::to_string(&(path, space, delight, quilt, photometric_weight))
                    .unwrap();
                let (start, w, h, hash, kind, linear_input) = if let Some(t) =
                    self.program.sources.get(&key)
                {
                    *t
                } else {
                    let ((w, h, mut pixels, hash), kind, linear_input) =
                        crate::sample::image(path, *delight, quilt.as_ref(), *space)?;
                    if *photometric_weight {
                        let ((_, _, mut observed, identity), _, _) =
                            crate::sample::image(path, false, None, *space)?;
                        if identity != hash {
                            return Err(invalid("photo content changed during processing"));
                        }
                        crate::sample::confidence(&mut observed, w, h);
                        for (c, p) in pixels.iter_mut().zip(observed) {
                            c[3] = p[3];
                        }
                    }
                    let data = (self.program.texels.len(), w, h, hash, kind, linear_input);
                    for [r, g, b, a] in pixels {
                        // Bilinear filtering must integrate coverage, including
                        // the colour of partially transparent source texels.
                        let sample = [r * a, g * a, b * a, a];
                        if let Some(c) = sample.iter().position(|&v| {
                            !v.is_finite()
                                || if self.program.linear {
                                    v.abs() >= q(1 << 29)
                                        || v != ZERO && (v * q(1u64 << 32)).round() == ZERO
                                } else {
                                    v < ZERO || v >= q(256)
                                }
                        }) {
                            return Err(invalid(&format!(
                                "premultiplied image pixel {} channel {c} outside Q31.32 filtering domain",
                                self.program.texels.len() - data.0
                            )));
                        }
                        self.program.texels.push(crate::gpu_fixed::pack(sample)?);
                    }
                    self.program.sources.insert(key.clone(), data);
                    data
                };
                self.images.insert(
                    id.into(),
                    json!({"hash":format!("{hash:016x}"),"max_dimension":w.max(h),"sample":kind,"space":space,"linear_input":linear_input,"dimensions":[w,h]}),
                );
                (I, format!("uint3({start}u,{w}u,{h}u)"))
            }
            PhotoBlend { base, views } => {
                let background = self.expect(base, C)?;
                if views.is_empty() || views.len() > 8 {
                    return Err(invalid("expected 1..8 projected photos"));
                }
                let mut terms = Vec::new();
                for view in views {
                    let texture = self.expect(&view.image, I)?;
                    if !matches!(
                        self.graph.nodes[&view.image],
                        Image {
                            delight: true,
                            quilt: None,
                            ..
                        }
                    ) {
                        return Err(invalid(
                            "use an unquilted image with delight enabled for projection",
                        ));
                    }
                    if !(view.weight > ZERO && view.weight <= ONE && view.gain.min_element() > ZERO)
                    {
                        return Err(invalid("expected positive gain and weight in (0,1]"));
                    }
                    let c = view.camera.projection()?;
                    terms.push(format!(
                        "graphPhoto(g,{texture},{},{},{},{},{},{},{},{},{})",
                        vector(c.origin)?,
                        vector(c.right)?,
                        vector(c.down)?,
                        vector(c.back)?,
                        vector(c.principal.extend(crate::fixed::ZERO))?,
                        positive(c.focal)?,
                        c.perspective,
                        vector(view.gain)?,
                        lit(view.weight)
                    ));
                }
                (
                    C,
                    format!(
                        "graphComposite({background},{})",
                        terms
                            .into_iter()
                            .reduce(|a, b| format!("gadd4({a},{b})"))
                            .unwrap()
                    ),
                )
            }
            SampleAlpha {
                image,
                coord,
                period,
                blur,
            } => {
                if *blur < ZERO {
                    return Err(invalid("negative filter radius"));
                }
                (
                    S,
                    format!(
                        "graphFilter({},gdiv({},{}),{}).w",
                        self.expect(image, I)?,
                        self.expect(coord, V)?,
                        positive(*period)?,
                        finite(*blur)?
                    ),
                )
            }
            Sample {
                image,
                coord,
                period,
                triplanar,
                blur,
            } => {
                if *blur < ZERO {
                    return Err(invalid("negative filter radius"));
                }
                (
                    C,
                    format!(
                        "graphSample({},gdiv({},{}),g.n,{},{})",
                        self.expect(image, I)?,
                        self.expect(coord, V)?,
                        positive(*period)?,
                        triplanar,
                        finite(*blur)?
                    ),
                )
            }
        };
        let name = format!("v{}", self.values.len());
        writeln!(self.code, "{} {name} = {expr};", ty.hlsl()).unwrap();
        self.active.remove(id);
        self.values.insert(id.into(), (ty, name.clone()));
        Ok((ty, name))
    }
    fn layer(&mut self, slots: &Channels, blend: Blend, mask: &str) -> Result<()> {
        use Kind::{Color as C, Scalar as S, Vector as V};
        let mut any = false;
        for (src, field, kind) in [
            (&slots.base_color, "base", C),
            (&slots.anisotropy, "strength", S),
            (&slots.anisotropy_rotation, "angle", S),
            (&slots.clearcoat, "coat.x", S),
            (&slots.clearcoat_roughness, "coat.y", S),
            (&slots.roughness, "orm.y", S),
            (&slots.metallic, "orm.z", S),
            (&slots.ao, "orm.x", S),
            (&slots.height_mm, "height", S),
            (&slots.normal, "tn", V),
            (&slots.emissive, "emission", C),
            (&slots.opacity, "alpha", S),
        ] {
            if (field == "height") == self.height_phase
                && let Some(id) = src
            {
                let v = self.expect(id, kind)?;
                if field.starts_with("coat.")
                    && let Node::Scalar { value } = self.graph.nodes[id]
                    && !(ZERO..=ONE).contains(&value)
                {
                    return Err(error(
                        "invalid_graph",
                        id,
                        "clearcoat and clearcoat_roughness require values in [0,1]",
                    ));
                }
                let dst = format!("r.{field}");
                let x = match blend {
                    Blend::Mix => v,
                    Blend::Add => format!("gadd({dst},{v})"),
                    Blend::Multiply => format!("gmul({dst},{v})"),
                    Blend::Screen => format!("gsub(GONE,gmul(gsub(GONE,{dst}),gsub(GONE,{v})))"),
                };
                writeln!(self.code, "{dst}=gmix({dst},{x},gunit({mask}));").unwrap();
                any = true;
            }
        }
        if !any && !self.height_phase && slots.height_mm.is_none() {
            return Err(error("invalid_graph", "outputs", "no channels connected"));
        }
        Ok(())
    }
}
impl Graph {
    pub fn channels(&self) -> impl Iterator<Item = &Channels> {
        std::iter::once(&self.outputs).chain(self.layers.iter().map(|l| &l.channels))
    }
}
impl Compiled {
    pub fn new(materials: &[Material], linear: bool, parts: &[crate::scene::Part]) -> Result<Self> {
        let mut p = Self {
            linear,
            ..Self::default()
        };
        let mut cases = String::new();
        let mut heights = String::new();
        for (index, m) in materials.iter().enumerate() {
            let Some(graph) = &m.graph else { continue };
            if graph.nodes.len() > 256 || graph.layers.len() > 32 {
                return Err(error(
                    "invalid_graph",
                    &m.id,
                    "limit 256 nodes and 32 layers",
                ));
            }
            let world = graph
                .nodes
                .values()
                .any(|n| matches!(n, Node::WorldMm | Node::PhotoBlend { .. }));
            if world {
                p.world_materials.insert(index);
            }
            let mut c = Compiler {
                parts,
                slot: index,
                graph,
                active: BTreeSet::new(),
                values: BTreeMap::new(),
                code: String::new(),
                height_phase: true,
                strokes: BTreeMap::new(),
                program: &mut p,
                images: BTreeMap::new(),
            };
            let mut compile = || -> Result<()> {
                // Emit the height dependency closure first. The centre keeps
                // those registers for shading, neighbours run only this prefix.
                let has_height = graph.channels().any(|ch| ch.height_mm.is_some());
                if has_height {
                    c.layer(&graph.outputs, Blend::Mix, "GONE")?;
                    for layer in &graph.layers {
                        if layer.channels.height_mm.is_some() {
                            let mask = c.expect(&layer.mask, Kind::Scalar)?;
                            c.layer(&layer.channels, layer.blend, &mask)?;
                        }
                    }
                    writeln!(
                        heights,
                        "case {index}u: {{GraphSurface r=(GraphSurface)0;\n{}return r.height;}}",
                        c.code
                    )
                    .unwrap();
                    writeln!(c.code, "Relief relief=graphRelief({index}u,g,d,r.height);").unwrap();
                } else if graph
                    .nodes
                    .values()
                    .any(|n| matches!(n, Node::ReliefAo | Node::ReliefCurvature))
                {
                    return Err(error("invalid_graph", &m.id, "relief requires height_mm"));
                }
                c.height_phase = false;
                if m.alpha_map() || c.program.linear && materials.iter().any(Material::alpha_map) {
                    c.code.push_str("r.alpha=GONE;\n")
                }
                c.layer(&graph.outputs, Blend::Mix, "GONE")?;
                let mut seen = BTreeSet::new();
                for layer in &graph.layers {
                    crate::scene::check_id(&layer.id)?;
                    if !seen.insert(&layer.id) {
                        return Err(error("invalid_graph", &layer.id, "duplicate layer"));
                    }
                    let mask = c.expect(&layer.mask, Kind::Scalar)?;
                    c.layer(&layer.channels, layer.blend, &mask)?;
                }
                if has_height {
                    c.code.push_str("r.tn=gsub(r.tn,relief.slope);\n");
                }
                if graph.nodes.values().any(|n| matches!(n, Node::ReliefAo)) {
                    c.code.push_str("r.orm.x=gmul(r.orm.x,relief.ao);\n");
                }
                let used = c.values.len();
                for k in graph.nodes.keys() {
                    crate::scene::check_id(k)?;
                    c.eval(k)?;
                }
                if used != graph.nodes.len() {
                    return Err(error("invalid_graph", &m.id, "disconnected graph nodes"));
                }
                Ok(())
            };
            compile().map_err(|e| e.part(&m.id))?;
            let report = json!({"nodes":c.values.len(),"layers":graph.layers.len(),"images":c.images,"surface_strokes":c.strokes,"world_projection":world});
            let code = c.code;
            p.reports.insert(m.id.clone(), report);
            writeln!(
                p.code,
                "GraphSurface material{index}(GraphInput g,GraphSurface r,GraphStep d){{\n{code}return r;}}"
            )
            .unwrap();
            writeln!(cases, "case {index}u: return material{index}(g,r,d);").unwrap();
        }
        if !cases.is_empty() {
            writeln!(p.code,"uint2 graphHeight(uint slot,GraphInput g){{switch(slot){{{heights} default:return 0;}}}}").unwrap();
            writeln!(p.code,"GraphSurface graphEval(uint slot,GraphInput g,GraphSurface r,GraphStep d){{switch(slot){{{cases} default: return r;}}}}").unwrap();
        }
        Ok(p)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSegment {
    vertices: [usize; 3],
    barycentric: [V3; 2],
}
// Local mesh positions and affine origins are both in millimetres here.
// Canonicalize at one nanometre for Studio container round trips.
pub(crate) fn stroke_geometry(
    points: &[V3],
    faces: &[[usize; 3]],
    world: Affine,
) -> Result<String> {
    let quant = |x: Q| (x * q(1_000_000)).round();
    let encoded = serde_json::to_vec(&(
        points
            .iter()
            .map(|p| p.to_array().map(quant))
            .collect::<Vec<_>>(),
        faces,
        world.columns().map(quant),
    ))
    .map_err(|e| Error::new("invalid_graph", e.to_string()))?;
    Ok(format!("{:016x}", crate::material::fingerprint(&encoded)))
}
fn prepare_stroke(
    part: &crate::scene::Part,
    geometry: Option<&str>,
    segments: &[SurfaceSegment],
    radius: Q,
    data: &mut Vec<[crate::gpu_fixed::Wide; 4]>,
) -> Result<()> {
    let invalid = |s: &str| error("invalid_surface_stroke", &part.id, s);
    let local: Vec<_> = part.mesh.positions.iter().map(|&p| p * q(1000)).collect();
    let faces: Vec<_> = part
        .mesh
        .triangles
        .iter()
        .map(|f| f.indices.map(|x| x as usize))
        .collect();
    let mut world = part.world;
    world.origin *= q(1000);
    if let Some(hash) = geometry
        && stroke_geometry(&local, &faces, world)? != hash
    {
        return Err(invalid("mesh or millimetre transform changed"));
    }
    let points: Vec<_> = local.iter().map(|&p| world.transform_vector3(p)).collect();
    geodesic::compile(&points, &faces, segments, radius, data).map_err(|e| e.part(&part.id))
}
#[path = "geodesic.rs"]
mod geodesic;
