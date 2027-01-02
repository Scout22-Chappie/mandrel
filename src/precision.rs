//! Integer-only interchange. Raw samples stay in their original representation
//! until an operation explicitly requests fixed-point values.
pub use crate::texel::{Image, MAGIC, Sample, UNIT, bad};
use crate::{
    error::{Error, Result},
    fixed::{Q, q},
    material::fingerprint,
};
use Sample::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
#[derive(Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Preview,
    #[default]
    Production,
}
#[derive(Serialize, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    #[serde(deserialize_with = "mode", skip_serializing_if = "Option::is_none")]
    pub mode: Option<Sample>,
    pub purpose: Purpose,
    pub overrides: BTreeMap<String, Sample>,
    pub allow_lossy_master: bool,
    pub evidence: bool,
    pub max_error: Option<Q>,
    pub gpu_bytes: Option<u64>,
}
fn mode<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Sample>, D::Error> {
    let v = String::deserialize(d)?;
    if v == "auto" {
        Ok(None)
    } else {
        serde_json::from_value(json!(v))
            .map(Some)
            .map_err(serde::de::Error::custom)
    }
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        if self.max_error.is_some_and(|v| !(q(0)..=q(1)).contains(&v)) {
            return Err(bad("max_error must be in [0,1]"));
        }
        for (name, &s) in &self.overrides {
            if !crate::maps::NAMES.contains(&name.as_str())
                && !matches!(
                    name.as_str(),
                    "height_mm"
                        | "clearcoat"
                        | "opacity"
                        | "ao"
                        | "roughness"
                        | "metallic"
                        | "curvature"
                        | "thickness"
                        | "gradient"
                )
            {
                return Err(bad(format!("unknown map {name}")));
            }
            if self.mode.is_some_and(|m| m != s) {
                return Err(bad(format!("conflicting master and {name}")));
            }
        }
        for (map, bindings) in [
            ("base_color", &["opacity"][..]),
            ("orm", &["ao", "roughness", "metallic"]),
            ("geometry", &["curvature", "thickness", "gradient"]),
        ] {
            let mut request = self.overrides.get(map);
            for key in bindings {
                if let Some(value) = self.overrides.get(*key)
                    && request.replace(value).is_some_and(|v| v != value)
                {
                    return Err(bad(format!("conflicting packed requests for {map}")));
                }
            }
        }
        Ok(())
    }
    pub fn select(
        &self,
        name: &str,
        src: &[[i64; 4]],
        width: u32,
        channels: usize,
    ) -> Result<(Sample, Value)> {
        let group: &[&str] = match name {
            "base_color" => &["opacity"],
            "orm" => &["ao", "roughness", "metallic"],
            "geometry" => &["curvature", "thickness", "gradient"],
            _ => &[],
        };
        let forced = self
            .overrides
            .get(name)
            .or_else(|| group.iter().find_map(|&k| self.overrides.get(k)))
            .copied()
            .or(self.mode);
        let mut limit = self.max_error.map_or_else(
            || {
                UNIT / if name == "height_mm" {
                    1000000
                } else if self.purpose == Purpose::Preview {
                    500
                } else {
                    100000
                }
            },
            |e| (e * q(UNIT)).floor().int() as i64,
        );
        // For unit normals, decoded vector error <= 2*sqrt(3)*component error.
        // 1/20000 gives an angular bound asin(sqrt(3)/10000) < 0.01 degree.
        if name == "normal" {
            limit = limit.min(UNIT / 20000)
        }
        let mut decisions = vec![];
        let mut choice = None;
        for kind in [Unorm8, Unorm16, Float16, Float32] {
            let mut worst = 0;
            let mut at = [0; 3];
            let mut reason = None;
            'scan: for (i, p) in src.iter().enumerate() {
                for (c, &x) in p[..channels].iter().enumerate() {
                    let pos = [i % width as usize, i / width as usize, c];
                    let Some(y) = kind.encode(x).and_then(|v| kind.fixed(v)) else {
                        at = pos;
                        reason = Some("range");
                        break 'scan;
                    };
                    if x != 0 && y == 0 && kind == Float16 {
                        at = pos;
                        reason = Some("underflow");
                        break 'scan;
                    }
                    let delta = x.abs_diff(y);
                    if delta > worst {
                        worst = delta;
                        at = pos;
                    }
                }
            }
            if reason.is_none()
                && worst > limit as u64
                && !(self.max_error.is_none()
                    && (kind == Float32 || self.allow_lossy_master && forced == Some(kind)))
            {
                reason = Some("error_budget")
            }
            if reason.is_none() && forced.is_some_and(|v| v != kind) {
                reason = Some("explicit_format")
            }
            if reason.is_none() && choice.is_none() {
                choice = Some((kind, worst, at));
            }
            decisions.push(json!({"sample":kind,"rejected":reason,"max_error_q32":worst,"xyc":at}));
        }
        let Some((kind, worst, at)) = choice else {
            return Err(bad(format!(
                "{name}: no representation meets range and error budget"
            ))
            .details(json!(decisions)));
        };
        Ok((
            kind,
            json!({"policy":1,"requested":forced,"purpose":self.purpose,"sample":kind,"max_error_q32":worst,"xyc":at,"lossy":worst!=0,"budget_q32":limit,"candidates":decisions}),
        ))
    }
}
pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let name = path.file_name().ok_or_else(|| bad("missing output name"))?;
    let tmp = path.with_file_name(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut f = fs::File::create_new(&tmp).map_err(|e| Error::file(&tmp, e))?;
    let result = f.write_all(data).and_then(|_| f.sync_all());
    drop(f);
    if let Err(e) = result.and_then(|_| fs::rename(&tmp, path)) {
        fs::remove_file(&tmp).map_err(|e| Error::file(&tmp, e))?;
        return Err(Error::file(path, e));
    }
    Ok(())
}

// Preserve native storage and row pitch even for operations which do not
// enter the material arithmetic domain (including subnormals and -0).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Job {
    input: PathBuf,
    output: PathBuf,
    precision: Policy,
}
// Linear transfer formats belong to the material pipeline only. The
// integer rasterizer uses the shared staging pool without these formats.
impl crate::d3d::Gpu {
    pub fn read_master(
        &self,
        source: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
    ) -> Result<Vec<u8>> {
        use windows::Win32::Graphics::Dxgi::Common::*;
        self.read_rows(source, |format| {
            Ok(match format {
                DXGI_FORMAT_R8G8B8A8_UNORM => 4,
                DXGI_FORMAT_R16G16B16A16_UNORM | DXGI_FORMAT_R16G16B16A16_FLOAT => 8,
                DXGI_FORMAT_R32G32B32A32_FLOAT => 16,
                other => return Err(bad(format!("invalid master format {other:?}"))),
            })
        })
    }
}

// Sample the device that actually ran the copy while the texture and
// staging allocation are still live. This is process usage, not a peak.
fn trace_texture_memory(gpu: &crate::d3d::Gpu) -> Result<()> {
    use crate::perf::event;
    use windows::{Win32::Graphics::Dxgi::*, core::Interface};

    let device = gpu.check("texture IDXGIDevice", gpu.device.cast::<IDXGIDevice>())?;
    let adapter = gpu.check("texture GetAdapter", unsafe { device.GetAdapter() })?;
    let luid = gpu
        .check("texture GetDesc", unsafe { adapter.GetDesc() })?
        .AdapterLuid;
    let adapter = gpu.check("texture IDXGIAdapter3", adapter.cast::<IDXGIAdapter3>())?;
    let mut memory = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
    gpu.check("texture QueryVideoMemoryInfo", unsafe {
        adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut memory)
    })?;
    event(
        "texture_luid",
        (u64::from(luid.HighPart as u32) << 32) | u64::from(luid.LowPart),
    );
    event("texture_local_usage_bytes", memory.CurrentUsage);
    event("texture_local_budget_bytes", memory.Budget);
    Ok(())
}

pub fn job(path: &Path) -> Result<Value> {
    use crate::{
        adapter::Adapter,
        d3d::{Gpu, image_desc, texture},
        perf::span,
    };
    use windows::Win32::Graphics::{Direct3D11::*, Dxgi::Common::*};
    let spec: Job = serde_json::from_value(crate::script::document(path)?).map_err(bad)?;
    spec.precision.validate()?;
    if !spec.precision.overrides.is_empty() {
        return Err(bad("per-map overrides require an atlas"));
    }
    if spec.output.exists()
        && fs::canonicalize(&spec.output).map_err(bad)?
            == fs::canonicalize(&spec.input).map_err(bad)?
    {
        return Err(bad("input and output must differ"));
    }
    let input = span("texture_read_ns");
    let bytes = crate::script::read(&spec.input)?;
    drop(input);
    let decode = span("texture_decode_ns");
    let mut img = Image::decode(&bytes)?;
    drop(decode);
    let source = img.kind;
    if source == Float32 && spec.precision.mode.is_some_and(|m| m != Float32) {
        // A rounded Q31.32 intermediary can cross an exact half-way
        // boundary. Reject ambiguous conversion instead of double rounding.
        for (i, p) in img.pixels.iter().enumerate() {
            for (c, &word) in p[..img.n].iter().enumerate() {
                if word & 0x7fffffff != 0
                    && source.fixed(word).and_then(|v| source.encode(v)) != Some(word)
                {
                    return Err(bad(format!(
                        "conversion: source not exact in Q31.32 at ({},{}) channel {c}",
                        i % img.w as usize,
                        i / img.w as usize
                    )));
                }
            }
        }
    }
    let conservative = spec.precision.mode.is_none()
        && source == Float32
        && img.pixels.iter().any(|p| {
            p[..img.n]
                .iter()
                .any(|&word| source.fixed(word).and_then(|v| source.encode(v)) != Some(word))
        });
    let (mut report, kind) = if spec.precision.mode == Some(source) || conservative {
        (
            json!({"requested":spec.precision.mode,"sample":source,"conservative":conservative,"lossy":false,"max_error_q32":0,"compute":"bit_preserving"}),
            source,
        )
    } else {
        let values = img.values("texture conversion")?;
        let (kind, r) = spec.precision.select("texture", &values, img.w, img.n)?;
        if kind != source {
            let mut converted = Image::quantize(img.w, img.h, img.n, kind, &values)?;
            converted.origin = img.origin;
            img = converted;
        }
        (r, kind)
    };
    if spec.output.extension().is_none_or(|s| s != kind.ext()) {
        return Err(bad(format!("selected {kind:?} requires .{}", kind.ext())).details(report));
    }
    let format = match kind {
        Unorm8 => DXGI_FORMAT_R8G8B8A8_UNORM,
        Unorm16 => DXGI_FORMAT_R16G16B16A16_UNORM,
        Float16 => DXGI_FORMAT_R16G16B16A16_FLOAT,
        Float32 => DXGI_FORMAT_R32G32B32A32_FLOAT,
    };
    let stride = img.w as usize * 4 * kind.bytes();
    let row_bytes = 2 * stride.next_multiple_of(256) as u64;
    let rows = (spec.precision.gpu_bytes.unwrap_or(u64::MAX) / row_bytes)
        .min(u64::from(img.h.min(16384))) as usize;
    if rows == 0 {
        return Err(bad(format!(
            "texture staging requires at least {row_bytes} bytes"
        )));
    }
    let device = span("texture_device_ns");
    let gpu = Gpu::new(Adapter::Hardware)?;
    drop(device);
    for tile in img.pixels.chunks_mut(img.w as usize * rows) {
        let h = tile.len() / img.w as usize;
        let allocation = span("texture_allocate_ns");
        let tex = texture(
            &gpu,
            "texture master",
            image_desc(img.w, h as u32, format, D3D11_BIND_SHADER_RESOURCE),
        )?;
        drop(allocation);
        let pack = span("texture_pack_ns");
        let mut raw: Vec<u8> = Vec::with_capacity(h * stride);
        for word in tile.as_flattened() {
            raw.extend_from_slice(&word.to_le_bytes()[..kind.bytes()])
        }
        drop(pack);
        let upload = span("texture_upload_ns");
        unsafe {
            gpu.ctx
                .UpdateSubresource(&tex, 0, None, raw.as_ptr().cast(), stride as u32, 0)
        }
        gpu.check("texture upload", Ok(()))?;
        drop(upload);
        let read = gpu.read_master(&tex)?;
        if *crate::perf::ENABLED {
            trace_texture_memory(&gpu)?;
        }
        let _unpack = span("texture_verify_unpack_ns");
        if raw != read {
            return Err(bad("GPU bit transfer mismatch"));
        }
        for (word, v) in tile
            .as_flattened_mut()
            .iter_mut()
            .zip(read.chunks_exact(kind.bytes()))
        {
            let mut b = [0; 4];
            b[..v.len()].copy_from_slice(v);
            *word = u32::from_le_bytes(b);
        }
    }
    let encode = span("texture_encode_ns");
    let out = img.encode(if img.n == 1 { "data" } else { "linear_srgb" })?;
    drop(encode);
    let write = span("texture_write_ns");
    atomic(&spec.output, &out)?;
    drop(write);
    let reporting = span("texture_report_ns");
    report["adapter"] = json!(gpu.info);
    report["source"] =
        json!({"sample":source,"fingerprint":format!("{:016x}",fingerprint(&bytes))});
    report["purpose"] = json!(spec.precision.purpose);
    report["gpu"] =
        json!({"dxgi":format!("{format:?}"),"rows":rows,"estimated_bytes":rows as u64*row_bytes});
    report["master"] = json!({"output":spec.output,"fingerprint":format!("{:016x}",fingerprint(&out)),"channels":img.n,"size":[img.w,img.h],"origin":img.origin});
    drop(reporting);
    let release = span("texture_release_ns");
    drop(gpu);
    drop(release);
    Ok(report)
}
#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum Space {
    LinearSrgb,
    Acescg,
}
pub const AP1_TO_SRGB: [[i32; 3]; 3] = [
    [170502105, -62179068, -8323037],
    [-13025714, 114080276, -1054562],
    [-2400343, -12896877, 115297220],
];
impl Space {
    pub fn linear(self, v: crate::fixed::V3) -> crate::fixed::V3 {
        use crate::fixed::V3;
        match self {
            Self::LinearSrgb => v,
            Self::Acescg => V3::from_array(
                AP1_TO_SRGB.map(|row| v.dot(V3::from_array(row.map(q))) / q(100000000)),
            ),
        }
    }
}
#[cfg(test)]
#[path = "precision_tests.rs"]
mod tests;
