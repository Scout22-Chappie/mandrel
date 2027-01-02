use crate::error::{Error, Result};
use crate::fixed::{ONE, Q, V3, ZERO, q};
use serde::{
    Deserialize, Serialize,
    de::value::{Error as ParseError, StrDeserializer},
};
use std::path::PathBuf;

pub use crate::adapter::Adapter;
pub use crate::guide::HELP;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Pass {
    Shaded,
    Wireframe,
    Normal,
    Depth,
    PartId,
    UvChecker,
    TangentNormal,
    BaseColor,
    Roughness,
    Metallic,
    Ao,
    Curvature,
    Thickness,
    Emissive,
    ViewNormal,
    FiberAlpha,
    Furnace,
    Anisotropy,
    Clearcoat,
    ClearcoatRoughness,
}

pub const PASSES: [Pass; 20] = [
    Pass::Shaded,
    Pass::Wireframe,
    Pass::Normal,
    Pass::Depth,
    Pass::PartId,
    Pass::UvChecker,
    Pass::TangentNormal,
    Pass::BaseColor,
    Pass::Roughness,
    Pass::Metallic,
    Pass::Ao,
    Pass::Curvature,
    Pass::Thickness,
    Pass::Emissive,
    Pass::ViewNormal,
    Pass::FiberAlpha,
    Pass::Furnace,
    Pass::Anisotropy,
    Pass::Clearcoat,
    Pass::ClearcoatRoughness,
];

impl Pass {
    pub fn needs_bake(self) -> bool {
        matches!(
            self,
            Self::Anisotropy
                | Self::FiberAlpha
                | Self::TangentNormal
                | Self::Ao
                | Self::Curvature
                | Self::Thickness
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    Multiview,
    Iso,
    Front,
    Right,
    Top,
    Back,
    Left,
    Bottom,
    Orbit,
    Macro,
}

#[derive(Default)]
pub struct Focus {
    pub sample: Option<crate::precision::Sample>,
    pub rgb: bool,
    pub maps_from: Option<PathBuf>,
    pub spot: Option<(String, [Q; 3])>,
    pub morph: Option<(String, Q)>,
    pub camera: Option<[Q; 5]>,
    pub lens_mm: Option<Q>,
    pub part: Option<String>,
    pub anchor: Option<String>,
    pub face: Option<usize>,
    pub from: Option<View>,
    pub span: Option<Q>,
    pub fov: Option<Q>,
    pub height: Option<u32>,
    pub eye_offset: Option<V3>,
    pub fixtures: Option<String>,
    pub downlights: Option<String>,
}

pub struct Options {
    pub motion: Option<(String, Q, Q, usize)>,
    pub clip: Option<crate::section::Plane>,
    pub only: Vec<String>,
    pub through_glass: bool,
    pub adapter: Adapter,
    pub pass: Pass,
    pub view: View,
    pub size: u32,
    pub focus: Focus,
}

#[derive(Default)]
pub struct ExportOptions {
    pub preset: Option<String>,
    pub metadata: Option<PathBuf>,
    pub dry_run: bool,
    pub strict: bool,
    pub allow_loss: bool,
}

pub enum Command {
    Inspect,
    Check {
        geometry_only: bool,
        profile: Option<Box<crate::quality_profile::Profile>>,
        adapter: Option<Adapter>,
    },
    Bake(Adapter),
    Export(PathBuf, bool, Option<u32>, ExportOptions),
    Render(PathBuf, Options),
    Preview(Options, bool, u32),
}

fn invalid(msg: impl Into<String>) -> Error {
    Error::new("invalid_arguments", msg)
}

fn choice<'a, T: Deserialize<'a>>(key: &str, value: &'a str) -> Result<T> {
    T::deserialize(StrDeserializer::<ParseError>::new(value))
        .map_err(|e| invalid(format!("{key}: {e}")))
}

pub fn parse() -> Result<(PathBuf, Command, crate::params::Values, bool)> {
    parse_args(&mut std::env::args().skip(1))
}
// CLI, MCP and batch jobs supply different iterator types. Share the
// large parser body, keeping the original lazy, ordered argument stream.
pub fn parse_args(
    args: &mut dyn Iterator<Item = String>,
) -> Result<(PathBuf, Command, crate::params::Values, bool)> {
    let mut idle = false;
    let cmd = args.next().ok_or_else(|| invalid(HELP))?;
    if !matches!(
        cmd.as_str(),
        "inspect" | "check" | "bake" | "export" | "render" | "preview"
    ) {
        return Err(invalid(format!("unknown command '{cmd}'\n{HELP}")));
    }
    let spec = args
        .next()
        .filter(|s| !s.starts_with('-'))
        .ok_or_else(|| invalid("expected a spec path"))?;
    let visual = matches!(cmd.as_str(), "render" | "preview");
    let mut opts = Options {
        motion: None,
        clip: None,
        only: Vec::new(),
        through_glass: false,
        adapter: Adapter::Hardware,
        pass: Pass::Shaded,
        size: 768,
        focus: Focus::default(),
        view: if cmd == "preview" {
            View::Iso
        } else {
            View::Multiview
        },
    };
    let mut overrides = crate::params::Values::new();
    let mut output = None;
    let mut error_pm = None;
    let mut export = ExportOptions::default();
    let mut once = false;
    let mut fps = 60;
    let mut profile = None;
    let mut seen = std::collections::BTreeSet::new();
    while let Some(key) = args.next() {
        if key != "--set" && !seen.insert(key.clone()) {
            return Err(invalid(format!("duplicate option '{key}'")));
        }
        let mut value = || {
            args.next()
                .filter(|s| !s.starts_with('-'))
                .ok_or_else(|| invalid(format!("missing value for '{key}'")))
        };
        match key.as_str() {
            "--sample" if cmd == "render" => opts.focus.sample = Some(choice(&key, &value()?)?),
            "--rgb" if cmd == "render" => opts.focus.rgb = true,
            "--maps-from" if cmd == "render" => opts.focus.maps_from = Some(value()?.into()),
            "--profile" if cmd == "check" => {
                profile = Some(Box::new(crate::quality_profile::Profile::load(
                    value()?.as_ref(),
                )?))
            }
            "--geometry-only" if cmd == "check" => {}
            "--without-maps" if cmd == "export" => {}
            "--preset" if cmd == "export" => export.preset = Some(value()?),
            "--metadata" if cmd == "export" => export.metadata = Some(value()?.into()),
            "--dry-run" if cmd == "export" => export.dry_run = true,
            "--strict" if cmd == "export" => export.strict = true,
            "--allow-loss" if cmd == "export" => export.allow_loss = true,
            "--max-error-pm" if cmd == "export" => {
                error_pm = Some(
                    value()?
                        .parse::<u32>()
                        .map_err(|_| invalid("expected integer picometre budget"))?,
                )
            }
            "--pose" if visual || matches!(cmd.as_str(), "inspect" | "check") => {
                idle = match value()?.as_str() {
                    "bind" => false,
                    "idle" => true,
                    _ => return Err(invalid("expected bind or idle")),
                }
            }
            "--morph" if cmd == "render" => {
                let entry = value()?;
                let bad = || invalid("expected morph name=weight (0..1)");
                let (name, w) = entry.split_once('=').ok_or_else(bad)?;
                let w = w.parse::<Q>().map_err(|_| bad())?;
                if !(ZERO..=ONE).contains(&w) || opts.focus.morph.is_some() {
                    return Err(bad());
                }
                opts.focus.morph = Some((name.to_owned(), w));
            }
            "--set" => {
                let entry = value()?;
                let (k, v) = entry
                    .split_once('=')
                    .ok_or_else(|| invalid("--set expects key=value"))?;
                let v = match (k, v) {
                    ("pose", "stand" | "relaxed_stand") => "0",
                    ("pose", "t_pose") => "1",
                    ("style", "crop") => "0",
                    ("style", "parted") => "1",
                    _ => v,
                };
                let n: crate::fixed::Q = v
                    .parse()
                    .map_err(|_| invalid(format!("--set {entry}: expected a number")))?;
                if !crate::params::identifier(k)
                    || !n.is_finite()
                    || overrides.insert(k.to_owned(), n).is_some()
                {
                    return Err(invalid(format!("duplicate or invalid override '{entry}'")));
                }
            }
            "-o" if cmd == "render" || cmd == "export" => output = Some(PathBuf::from(value()?)),
            "--motion" if cmd == "render" => {
                let s = value()?;
                let fields: Vec<_> = s.split(':').collect();
                let err = || invalid("expected --motion param:start:end:frames (2..64)");
                let [name, a, b, n] = fields.as_slice() else {
                    return Err(err());
                };
                let n = n.parse().map_err(|_| err())?;
                if !(2..=64).contains(&n) {
                    return Err(err());
                }
                opts.motion = Some((
                    name.to_string(),
                    a.parse().map_err(|_| err())?,
                    b.parse().map_err(|_| err())?,
                    n,
                ));
            }
            "--clip" if visual => {
                opts.clip = Some(crate::section::Plane::parse(
                    &args.next().ok_or_else(|| invalid("missing clip plane"))?,
                )?)
            }
            "--once" if cmd == "preview" => once = true,
            "--fps" if cmd == "preview" => {
                let s = value()?;
                fps = s
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=240).contains(n))
                    .ok_or_else(|| invalid(format!("expected --fps integer 1..=240, got '{s}'")))?;
            }
            "--through-glass" if visual => opts.through_glass = true,
            "--only" if visual => {
                for id in value()?.split(',') {
                    if id.is_empty() || opts.only.iter().any(|other| other == id) {
                        return Err(invalid("--only requires distinct, nonempty part IDs"));
                    }
                    opts.only.push(id.to_owned());
                }
            }
            "--adapter" if visual || matches!(cmd.as_str(), "bake" | "check") => {
                opts.adapter = choice(&key, &value()?)?
            }
            "--pass" if visual => opts.pass = choice(&key, &value()?)?,
            "--view" if visual => opts.view = choice(&key, &value()?)?,
            "--camera" if visual => {
                let err = || invalid("expected x,y,z,yaw_deg,pitch_deg with |pitch| < 90");
                let a: [Q; 5] = args
                    .next()
                    .ok_or_else(err)?
                    .split(',')
                    .map(|v| v.parse().map_err(|_| err()))
                    .collect::<Result<Vec<_>>>()?
                    .try_into()
                    .map_err(|_| err())?;
                if !a.iter().all(|v| v.is_finite()) || a[4].abs() >= q(90) {
                    return Err(err());
                }
                opts.focus.camera = Some(a);
            }
            "--part" if visual => opts.focus.part = Some(value()?),
            "--anchor" if visual => {
                opts.focus.anchor = Some(args.next().ok_or_else(|| invalid("missing anchor name"))?)
            }
            "--from" if visual => opts.focus.from = Some(choice(&key, &value()?)?),
            "--face" if visual => {
                opts.focus.face = Some(
                    value()?
                        .parse()
                        .map_err(|e| invalid(format!("--face: {e}")))?,
                )
            }
            "--lens-mm" if visual => {
                let lens: Q = value()?
                    .parse()
                    .map_err(|e| invalid(format!("--lens-mm: {e}")))?;
                if !((q(120) / q(10))..=q(600)).contains(&lens) {
                    return Err(invalid("--lens-mm must be 12..600"));
                }
                opts.focus.lens_mm = Some(lens);
            }
            "--spot" if visual => {
                let err = || {
                    invalid(
                        "expected --spot part,inner_deg,outer_deg,intensity with 0 <= inner < outer < 90 and positive intensity",
                    )
                };
                let input = value()?;
                let (id, params) = input.split_once(',').ok_or_else(err)?;
                crate::scene::check_id(id)?;
                let values: [Q; 3] = params
                    .split(',')
                    .map(|v| v.parse().map_err(|_| err()))
                    .collect::<Result<Vec<_>>>()?
                    .try_into()
                    .map_err(|_| err())?;
                let [inner, outer, power] = values;
                if !(inner >= ZERO
                    && outer < q(90)
                    && inner.to_radians().cos() > outer.to_radians().cos()
                    && power > ZERO
                    && power.is_finite())
                    || outer <= inner
                {
                    return Err(err());
                }
                opts.focus.spot = Some((id.into(), values));
            }
            "--downlights" if visual => opts.focus.downlights = Some(value()?),
            "--fixtures" if visual => opts.focus.fixtures = Some(value()?),
            "--eye-offset" if visual => {
                let raw = args.next().ok_or_else(|| invalid("missing --eye-offset"))?;
                let v: V3 = serde_json::from_str(&format!("[{raw}]"))
                    .map_err(|e| invalid(format!("--eye-offset: {e}")))?;
                if !v.is_finite() {
                    return Err(invalid("--eye-offset must be finite"));
                }
                opts.focus.eye_offset = Some(v);
            }
            "--fov" if visual => {
                let fov: Q = value()?
                    .parse()
                    .map_err(|e| invalid(format!("--fov: {e}")))?;
                if !(ONE..=(q(1500) / q(10))).contains(&fov) {
                    return Err(invalid("--fov requires 1..150 vertical degrees"));
                }
                opts.focus.fov = Some(fov);
            }
            "--span" if visual => {
                let span: Q = value()?
                    .parse()
                    .map_err(|e| invalid(format!("--span: {e}")))?;
                if !span.is_finite() || span <= ZERO {
                    return Err(invalid("--span must be finite and positive"));
                }
                opts.focus.span = Some(span);
            }
            "--size" | "--height" if visual => {
                let s = value()?;
                let dimension = s.parse().map_err(|e| invalid(format!("{key}: {e}")))?;
                if !(64..=4096).contains(&dimension) {
                    return Err(invalid(format!("expected {key} 64..=4096, got '{s}'")));
                }
                if key == "--height" {
                    opts.focus.height = Some(dimension);
                } else {
                    opts.size = dimension;
                }
            }
            _ => return Err(invalid(format!("unknown option '{key}' for {cmd}"))),
        }
    }
    if let Some((name, _, _, n)) = &opts.motion {
        if overrides.contains_key(name) {
            return Err(invalid("motion and --set cannot drive the same parameter"));
        }
        let tile = opts.size as usize
            * if matches!(opts.view, View::Multiview | View::Orbit) {
                2
            } else {
                1
            };
        let height = opts.focus.height.map_or(tile, |h| h as usize);
        if tile * height * n > 128 * 1024 * 1024 {
            return Err(invalid("motion sheet exceeds 128 megapixels"));
        }
    }
    if opts.through_glass && opts.pass != Pass::PartId {
        return Err(invalid("--through-glass requires --pass part_id"));
    }
    let f = &opts.focus;
    if f.downlights.is_some()
        && (opts.pass != Pass::Shaded || f.fixtures.is_some() || f.spot.is_some())
    {
        return Err(invalid(
            "--downlights requires shaded rendering without --fixtures or --spot",
        ));
    }
    if f.spot.is_some() && (opts.pass != Pass::Shaded || f.fixtures.is_some()) {
        return Err(invalid("--spot needs shaded rendering without --fixtures"));
    }
    if f.height.is_some() && f.fov.is_none() {
        return Err(invalid("--height requires --fov"));
    }
    if f.fov.is_some()
        && ((f.anchor.is_none() && f.camera.is_none())
            || f.span.is_some()
            || f.from.is_some()
            || f.lens_mm.is_some())
    {
        return Err(invalid(
            "--fov requires a macro anchor or world camera, excludes span, lens and from",
        ));
    }
    if (f.fixtures.is_some() || f.eye_offset.is_some()) && f.fov.is_none() {
        return Err(invalid("--fixtures and --eye-offset require --fov"));
    }
    if f.lens_mm.is_some() && f.camera.is_none() {
        return Err(invalid("--lens-mm requires --camera"));
    }
    if f.camera.is_some() {
        if opts.view != View::Macro
            || (f.span.is_none() && f.fov.is_none())
            || f.from.is_some()
            || f.face.is_some()
            || f.part.is_some()
            || f.anchor.is_some()
        {
            return Err(invalid(
                "--camera requires --view macro with --span or --fov and no part focus",
            ));
        }
    } else if opts.view == View::Macro {
        if f.part.is_none()
            || (f.face.is_some() && (f.from.is_some() || f.anchor.is_some()))
            || matches!(f.from, Some(View::Multiview | View::Orbit | View::Macro))
        {
            return Err(invalid(
                "macro requires --part, with either one --from direction or one --face",
            ));
        }
    } else if f.part.is_some()
        || f.face.is_some()
        || f.span.is_some()
        || f.from.is_some()
        || f.anchor.is_some()
    {
        return Err(invalid(
            "--part, --anchor, --from, --face and --span require --view macro",
        ));
    }
    let dest = || output.ok_or_else(|| invalid("missing -o <output>"));
    let command = match cmd.as_str() {
        "inspect" => Command::Inspect,
        "check" => {
            let geometry_only = seen.contains("--geometry-only");
            if geometry_only && seen.contains("--adapter") {
                return Err(invalid("--geometry-only excludes GPU texture checks"));
            }
            if seen.contains("--adapter") && profile.as_ref().is_some_and(|p| !p.legacy()) {
                return Err(invalid(
                    "fresh GPU quality checks require the legacy profile",
                ));
            }
            Command::Check {
                geometry_only,
                profile,
                adapter: seen.contains("--adapter").then_some(opts.adapter),
            }
        }
        "bake" => Command::Bake(opts.adapter),
        "export" => {
            let path = dest()?;
            let geometry = path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.ends_with(".nm.json"));
            let without = seen.contains("--without-maps");
            if geometry != error_pm.is_some() || geometry && !without {
                return Err(invalid(
                    "integer geometry export requires .nm.json, --max-error-pm and --without-maps",
                ));
            }
            if export.metadata.is_some() && export.preset.as_deref() != Some("strataweave") {
                return Err(invalid("--metadata requires --preset strataweave"));
            }
            if (export.preset.is_some() || export.dry_run || export.strict || export.allow_loss)
                && (geometry
                    || path
                        .extension()
                        .is_some_and(|v| v.eq_ignore_ascii_case("mobj")))
            {
                return Err(invalid(
                    "exchange options require MGB or standard scene output",
                ));
            }
            Command::Export(path, without, error_pm, export)
        }
        "render" => {
            let path = dest()?;
            if path.extension().is_some_and(|e| e == "exr") && opts.focus.sample.is_none() {
                opts.focus.sample = Some(crate::precision::Sample::Float32);
            }
            if let Some(kind) = opts.focus.sample {
                if path.extension().is_none_or(|e| e != kind.ext())
                    || opts.motion.is_some()
                    || opts.pass == Pass::PartId
                    || opts.adapter != Adapter::Hardware
                {
                    return Err(invalid(format!(
                        "expected .{} single hardware frame. Use ordinary PNG for part_id",
                        kind.ext()
                    )));
                }
            } else if opts.focus.rgb || path.extension().is_none_or(|ext| ext != "png") {
                return Err(Error::new(
                    "invalid_output",
                    "render requires .png or .exr, --rgb requires --sample",
                ));
            }
            Command::Render(path, opts)
        }
        "preview" => Command::Preview(opts, once, fps),
        _ => unreachable!(),
    };
    Ok((spec.into(), command, overrides, idle))
}

#[test]
fn preview_fps_contract() {
    let parse = |args: &str| parse_args(&mut args.split_whitespace().map(str::to_owned));
    for (args, want) in [
        ("preview p", 60),
        ("preview p --fps 1", 1),
        ("preview p --once --fps 144", 144),
        ("preview p --fps 240", 240),
    ] {
        let (_, Command::Preview(_, _, limit), _, _) = parse(args).unwrap() else {
            unreachable!()
        };
        assert_eq!(limit, want);
    }
    for args in [
        "preview p --fps",
        "preview p --fps 0",
        "preview p --fps -1",
        "preview p --fps 59.94",
        "preview p --fps 241",
        "preview p --fps 60 --fps 90",
        "render p -o test.png --fps 60",
    ] {
        assert_eq!(
            parse(args).err().unwrap().code,
            "invalid_arguments",
            "{args}"
        );
    }
}
