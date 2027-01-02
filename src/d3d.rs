use crate::{
    adapter::Adapter,
    error::{Error, Result},
};
use serde::Serialize;
use std::slice;
use windows::{
    Win32::Graphics::{Direct3D::Fxc::*, Dxgi::Common::*},
    core::PCSTR,
};
use windows::{
    Win32::Graphics::{Direct3D::*, Direct3D11::*, Dxgi::*},
    core::{self, Interface},
};

#[derive(Serialize)]
pub struct AdapterInfo {
    pub requested: Adapter,
    pub actual: Adapter,
    pub name: String,
    pub vendor_id: u32,
    pub device_id: u32,
    pub debug_layer: bool,
    pub feature_level: &'static str,
}

#[derive(Default)]
struct Pool {
    shaders: std::collections::VecDeque<(Vec<u8>, ID3D11ComputeShader)>,
    staging: std::collections::VecDeque<(D3D11_TEXTURE2D_DESC, ID3D11Texture2D, usize)>,
    sky: Option<(Option<crate::fixed::Q>, ID3D11ShaderResourceView)>,
}
pub struct Gpu {
    pool: std::cell::RefCell<Pool>,
    pub factory: IDXGIFactory6,
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub info: AdapterInfo,
    queue: Option<ID3D11InfoQueue>,
}

pub fn dx(site: &str, e: core::Error) -> Error {
    let mut error = Error::new("directx", format!("{site}: {e}"));
    error.hresult = Some(format!("0x{:08X}", e.code().0));
    error
}

pub fn hardware(factory: &IDXGIFactory6) -> Result<Option<IDXGIAdapter1>> {
    for i in 0.. {
        let result = unsafe {
            factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                i,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            )
        };
        let adapter = match result {
            Ok(adapter) => adapter,
            Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => return Ok(None),
            Err(e) => return Err(dx("EnumAdapterByGpuPreference", e)),
        };
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| dx("IDXGIAdapter1::GetDesc1", e))?;
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
            return Ok(Some(adapter));
        }
    }
    unreachable!()
}

// Applied before adapter selection in both Direct3D entry points, including
// child processes and the standalone integer executable.
pub(crate) fn ci_device(requested: Adapter) -> Result<()> {
    if let Some(policy) = std::env::var_os("MANDREL_CI_DEVICE")
        && (policy != "hardware" || requested != Adapter::Hardware)
    {
        return Err(Error::new(
            "ci_device_policy",
            format!("CI device policy {policy:?} forbids this adapter request"),
        ));
    }
    Ok(())
}

impl Gpu {
    pub fn new(requested: Adapter) -> Result<Self> {
        ci_device(requested)?;
        let factory = unsafe { CreateDXGIFactory2::<IDXGIFactory6>(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(|e| dx("CreateDXGIFactory2", e))?;
        let selected = match requested {
            Adapter::Warp => None,
            Adapter::Hardware | Adapter::Auto => hardware(&factory)?,
        };
        let (actual, driver) = match &selected {
            Some(_) => (Adapter::Hardware, D3D_DRIVER_TYPE_UNKNOWN),
            None if requested == Adapter::Hardware => {
                return Err(Error::new("no_hardware", "DXGI found no hardware adapter"));
            }
            None => (Adapter::Warp, D3D_DRIVER_TYPE_WARP),
        };
        let debug_layer = cfg!(debug_assertions);
        let mut flags = D3D11_CREATE_DEVICE_SINGLETHREADED;
        if debug_layer {
            flags |= D3D11_CREATE_DEVICE_DEBUG;
        }
        let mut device = None;
        let mut ctx = None;
        let adapter: Option<&IDXGIAdapter> = selected.as_deref();
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver,
                Default::default(),
                flags,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
        }
        .map_err(|e| {
            dx(
                &format!("D3D11CreateDevice(driver={driver:?}, debug={debug_layer})"),
                e,
            )
        })?;
        let device = device.expect("D3D11 device");
        let ctx = ctx.expect("immediate context");
        Self::from_device(factory, requested, actual, device, ctx)
    }

    pub fn from_device(
        factory: IDXGIFactory6,
        requested: Adapter,
        actual: Adapter,
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
    ) -> Result<Self> {
        let debug_layer = cfg!(debug_assertions);
        let queue = if debug_layer {
            Some(
                device
                    .cast::<ID3D11InfoQueue>()
                    .map_err(|e| dx("ID3D11InfoQueue", e))?,
            )
        } else {
            None
        };
        let dxgi = device
            .cast::<IDXGIDevice>()
            .map_err(|e| dx("IDXGIDevice", e))?;
        let adapter = unsafe { dxgi.GetAdapter() }.map_err(|e| dx("GetAdapter", e))?;
        let desc = unsafe { adapter.GetDesc() }.map_err(|e| dx("IDXGIAdapter::GetDesc", e))?;
        let name = String::from_utf16(
            &desc.Description[..desc
                .Description
                .iter()
                .position(|&c| c == 0)
                .expect("adapter name")],
        )
        .map_err(|e| Error::new("invalid_adapter_name", e.to_string()))?;
        let info = AdapterInfo {
            requested,
            actual,
            name,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
            debug_layer,
            feature_level: "11_0",
        };
        if std::env::var_os("MANDREL_CI_DEVICE").is_some() {
            use std::io::Write;
            let adapter: IDXGIAdapter1 = adapter.cast().map_err(|e| dx("IDXGIAdapter1", e))?;
            let desc = unsafe { adapter.GetDesc1() }.map_err(|e| dx("GetDesc1", e))?;
            if actual != Adapter::Hardware
                || desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                || info.name.trim().is_empty()
            {
                return Err(Error::new(
                    "ci_device_policy",
                    "physical DXGI device required",
                ));
            }
            let path = std::env::var_os("MANDREL_CI_DEVICE_LOG")
                .ok_or_else(|| Error::new("ci_device_policy", "missing MANDREL_CI_DEVICE_LOG"))?;
            let mut record = serde_json::to_vec(&info)
                .map_err(|e| Error::new("ci_device_policy", e.to_string()))?;
            record.push(b'\n');
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .and_then(|mut file| file.write_all(&record))
                .map_err(|e| Error::new("ci_device_policy", e.to_string()))?;
        }
        let gpu = Self {
            pool: Default::default(),
            factory,
            device,
            ctx,
            info,
            queue,
        };
        gpu.check("D3D11CreateDevice", Ok(()))?;
        Ok(gpu)
    }

    // Check HRESULT and the debug layer together. D3D11 draw/bind/copy
    // operations return void, so these checkpoints also cover void calls.
    pub fn check<T>(&self, site: &str, result: core::Result<T>) -> Result<T> {
        let mut messages = Vec::new();
        let mut fatal = false;
        if let Some(queue) = &self.queue {
            unsafe {
                let count = queue.GetNumStoredMessages();
                for i in 0..count {
                    let mut bytes = 0;
                    queue
                        .GetMessage(i, None, &mut bytes)
                        .map_err(|e| dx("GetMessage(size)", e))?;
                    // The header contains a pointer. Use pointer-aligned storage.
                    let mut storage = vec![0usize; bytes.div_ceil(size_of::<usize>())];
                    let ptr = storage.as_mut_ptr().cast::<D3D11_MESSAGE>();
                    queue
                        .GetMessage(i, Some(ptr), &mut bytes)
                        .map_err(|e| dx("GetMessage", e))?;
                    let message = &*ptr;
                    let raw = std::slice::from_raw_parts(
                        message.pDescription,
                        message.DescriptionByteLength,
                    );
                    messages.push(format!(
                        "{:?} #{}: {}",
                        message.Severity,
                        message.ID.0,
                        String::from_utf8_lossy(raw).trim_end_matches('\0')
                    ));
                    fatal |= matches!(
                        message.Severity,
                        D3D11_MESSAGE_SEVERITY_ERROR | D3D11_MESSAGE_SEVERITY_CORRUPTION
                    );
                }
                if count > 0 {
                    queue.ClearStoredMessages();
                }
            }
        }
        let mut err = match result {
            Err(e) if e.code() == DXGI_ERROR_DEVICE_REMOVED => {
                let mut err = dx(site, e);
                let reason = unsafe { self.device.GetDeviceRemovedReason() };
                let code = reason.map_or_else(|e| e.code(), |()| core::HRESULT(0));
                err.details = Some(Box::new(serde_json::json!({
                    "adapter":self.info.name,
                    "device_removed_reason":format!("0x{:08X}",code.0)
                })));
                err
            }
            Err(e) => dx(site, e),
            Ok(_) if fatal => Error::new("d3d_validation", site),
            Ok(v) => return Ok(v),
        };
        err.debug_messages = messages;
        err.message = format!("{} [{}]", err.message, self.info.name);
        Err(err)
    }
}
pub fn bytes(blob: &ID3DBlob) -> &[u8] {
    // D3DCompiler owns this allocation for the lifetime of the blob.
    unsafe { slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize()) }
}

pub fn compile(source: &[u8], name: PCSTR, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
    // DXBC source names, targets and entries are NUL-terminated literals.
    let module = unsafe { GetModuleHandleW(windows::core::w!("d3dcompiler_47.dll")) }
        .map_err(|e| dx("FXC module", e))?;
    let mut path = vec![0; 32768];
    let len = unsafe { GetModuleFileNameW(Some(module), &mut path) } as usize;
    if len == 0 || len == path.len() {
        return Err(Error::new("shader_compiler", "invalid FXC module path"));
    }
    let dll = PathBuf::from(OsString::from_wide(&path[..len]));
    let fields = [&name, &entry, &target].map(|s| unsafe { s.as_bytes() });
    let code = crate::shader_cache::get(
        &[
            include_bytes!("d3d.rs"),
            source,
            fields[0],
            fields[1],
            fields[2],
        ],
        &[&dll],
        || {
            let blob = compile_uncached(source, name, entry, target)?;
            Ok(bytes(&blob).to_vec())
        },
        |code| disassemble(code).map(drop),
    )?;
    // The newly allocated blob is uniquely owned and exactly code.len() bytes.
    unsafe {
        let blob = D3DCreateBlob(code.len()).map_err(|e| dx("D3DCreateBlob", e))?;
        std::ptr::copy_nonoverlapping(code.as_ptr(), blob.GetBufferPointer().cast(), code.len());
        Ok(blob)
    }
}
fn compile_uncached(source: &[u8], name: PCSTR, entry: PCSTR, target: PCSTR) -> Result<ID3DBlob> {
    let flags = D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_WARNINGS_ARE_ERRORS;
    let mut code = None;
    let mut diagnostics = None;
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            name,
            None,
            None,
            entry,
            target,
            flags,
            0,
            &mut code,
            Some(&mut diagnostics),
        )
    }
    .map_err(|e| {
        let [file, stage, profile] =
            [name, entry, target].map(|s| unsafe { s.to_string().expect("literal shader name") });
        let mut err = dx(&format!("D3DCompile({file}, {stage}, {profile})"), e);
        if let Some(blob) = diagnostics {
            err.message.push_str(&format!(
                "\n{}",
                String::from_utf8_lossy(bytes(&blob)).trim_end_matches('\0')
            ));
        }
        err
    })?;
    Ok(code.expect("compiled HLSL"))
}

pub type Kernel<'a> = (&'a [u8], &'static std::ffi::CStr, &'static std::ffi::CStr);

// Compile independent translation units concurrently. Never move the
// single-threaded D3D device, immediate context or debug queue to a worker.
// Ordered joins preserve the source-to-bytecode mapping on every schedule.
pub fn compile_group(jobs: &[Kernel<'_>]) -> Result<Vec<ID3DBlob>> {
    let workers = std::thread::available_parallelism()
        .map_err(|e| Error::new("compiler_workers", e.to_string()))?
        .get();
    let mut codes = Vec::with_capacity(jobs.len());
    for group in jobs.chunks(workers) {
        std::thread::scope(|scope| -> Result<()> {
            let tasks: Vec<_> = group
                .iter()
                .map(|&(source, name, entry)| {
                    scope.spawn(move || {
                        compile(
                            source,
                            PCSTR(name.as_ptr().cast()),
                            PCSTR(entry.as_ptr().cast()),
                            windows::core::s!("cs_5_0"),
                        )
                    })
                })
                .collect();
            for task in tasks {
                codes.push(task.join().expect("shader compiler worker")?);
            }
            Ok(())
        })?;
    }
    Ok(codes)
}

pub fn texture(gpu: &Gpu, site: &str, desc: D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut texture = None;
    gpu.check(site, unsafe {
        gpu.device.CreateTexture2D(&desc, None, Some(&mut texture))
    })?;
    Ok(texture.expect("D3D11 texture"))
}

pub const ONE_SAMPLE: DXGI_SAMPLE_DESC = DXGI_SAMPLE_DESC {
    Count: 1,
    Quality: 0,
};

pub fn image_desc(
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    bind: D3D11_BIND_FLAG,
) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        Format: format,
        MipLevels: 1,
        ArraySize: 1,
        SampleDesc: ONE_SAMPLE,
        BindFlags: bind.0 as u32,
        ..Default::default()
    }
}

impl Gpu {
    pub fn sky(
        &self,
        yaw: Option<crate::fixed::Q>,
        create: impl FnOnce() -> Result<ID3D11ShaderResourceView>,
    ) -> Result<ID3D11ShaderResourceView> {
        if let Some((_, srv)) = self.pool.borrow().sky.as_ref().filter(|(k, _)| *k == yaw) {
            return Ok(srv.clone());
        }
        let srv = create()?;
        self.pool.borrow_mut().sky = Some((yaw, srv.clone()));
        Ok(srv)
    }
    pub fn read_texture(&self, source: &ID3D11Texture2D) -> Result<Vec<u8>> {
        self.read_rows(source, |format| {
            Ok(match format {
                DXGI_FORMAT_R32_UINT | DXGI_FORMAT_R8G8B8A8_UINT | DXGI_FORMAT_R8G8B8A8_UNORM => 4,
                DXGI_FORMAT_R16G16B16A16_UNORM | DXGI_FORMAT_R16G16B16A16_UINT => 8,
                DXGI_FORMAT_R32G32B32A32_UINT => 16,
                other => return Err(Error::new("invalid_readback", format!("{other:?}"))),
            })
        })
    }
    pub(crate) fn read_rows(
        &self,
        source: &ID3D11Texture2D,
        width: impl FnOnce(DXGI_FORMAT) -> Result<usize>,
    ) -> Result<Vec<u8>> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { source.GetDesc(&mut desc) };
        let stride = desc.Width as usize * width(desc.Format)?;
        let _time = crate::perf::span("readback_ns");
        let mut pool = self.pool.borrow_mut();
        let staging = if let Some(index) = pool.staging.iter().position(|(d, _, _)| *d == desc) {
            let (_, t, _) = pool.staging.remove(index).unwrap();
            crate::perf::event("staging_hit", 1);
            t
        } else {
            texture(
                self,
                "CreateTexture2D(staging)",
                D3D11_TEXTURE2D_DESC {
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    ..desc
                },
            )?
        };
        let mut pixels = Vec::with_capacity(stride * desc.Height as usize);
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            // Do not log between submission and the blocking Map: doing so
            // would move part of the wait into the trace writer.
            let sync = crate::perf::span("readback_sync_ns");
            self.ctx.CopyResource(&staging, source);
            self.check("CopyResource(staging)", Ok(()))?;
            self.check(
                "Map(staging)",
                self.ctx
                    .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)),
            )?;
            drop(sync);
            let _rows = crate::perf::span("readback_rows_ns");
            assert!(
                stride <= mapped.RowPitch as usize,
                "readback row size exceeds mapped pitch"
            );
            for row in 0..desc.Height as usize {
                let src = mapped
                    .pData
                    .cast::<u8>()
                    .add(row * mapped.RowPitch as usize);
                pixels.extend_from_slice(slice::from_raw_parts(src, stride));
            }
            self.ctx.Unmap(&staging, 0);
            self.check("Unmap(staging)", self.device.GetDeviceRemovedReason())?;
        }
        let cost = (stride.next_multiple_of(256) * desc.Height as usize).next_multiple_of(65536);
        if cost <= 64 << 20 && desc.ArraySize == 1 && desc.MipLevels == 1 {
            let mut total = pool.staging.iter().map(|e| e.2).sum::<usize>() + cost;
            while total > 64 << 20 || pool.staging.len() >= 4 {
                total -= pool.staging.pop_front().expect("nonempty").2;
            }
            pool.staging.push_back((desc, staging, cost));
        }
        Ok(pixels)
    }

    pub fn srv(&self, tex: &ID3D11Texture2D) -> Result<ID3D11ShaderResourceView> {
        let mut srv = None;
        self.check("CreateShaderResourceView", unsafe {
            self.device
                .CreateShaderResourceView(tex, None, Some(&mut srv))
        })?;
        Ok(srv.expect("texture SRV"))
    }

    pub fn uav(&self, tex: &ID3D11Texture2D) -> Result<ID3D11UnorderedAccessView> {
        let mut uav = None;
        self.check("CreateUnorderedAccessView", unsafe {
            self.device
                .CreateUnorderedAccessView(tex, None, Some(&mut uav))
        })?;
        Ok(uav.expect("texture UAV"))
    }

    pub fn compute(&self, code: &ID3DBlob) -> Result<ID3D11ComputeShader> {
        let mut pool = self.pool.borrow_mut();
        if let Some((_, shader)) = pool.shaders.iter().find(|(k, _)| k == bytes(code)) {
            crate::perf::event("dxbc_pipeline_hit", 1);
            return Ok(shader.clone());
        }
        let mut shader = None;
        self.check("CreateComputeShader", unsafe {
            self.device
                .CreateComputeShader(bytes(code), None, Some(&mut shader))
        })?;
        let shader = shader.expect("compute shader");
        if bytes(code).len() <= 2 << 20 {
            if pool.shaders.len() == 16 {
                pool.shaders.pop_front();
            }
            pool.shaders
                .push_back((bytes(code).to_vec(), shader.clone()));
        }
        Ok(shader)
    }

    pub fn structured<T>(&self, name: &str, values: &[T]) -> Result<ID3D11ShaderResourceView> {
        let mut buffer = None;
        let mut srv = None;
        let desc = D3D11_BUFFER_DESC {
            ByteWidth: u32::try_from(size_of_val(values))
                .map_err(|_| Error::new("buffer_too_large", name))?,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
            StructureByteStride: size_of::<T>() as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: values.as_ptr().cast(),
            ..Default::default()
        };
        unsafe {
            self.check(
                name,
                self.device
                    .CreateBuffer(&desc, Some(&data), Some(&mut buffer)),
            )?;
            self.check(
                name,
                self.device.CreateShaderResourceView(
                    &buffer.expect("structured buffer"),
                    None,
                    Some(&mut srv),
                ),
            )?;
        }
        Ok(srv.expect("structured buffer SRV"))
    }
}

fn disassemble(code: &[u8]) -> Result<std::collections::BTreeSet<String>> {
    let asm = unsafe {
        D3DDisassemble(
            code.as_ptr().cast(),
            code.len(),
            D3D_DISASM_PRINT_HEX_LITERALS,
            PCSTR::null(),
        )
    }
    .map_err(|e| dx("D3DDisassemble", e))?;
    integer_listing(
        std::str::from_utf8(bytes(&asm))
            .map_err(|e| Error::new("unverified_shader_instruction", e.to_string()))?,
    )
}

pub fn integer_instructions(
    gpu: &Gpu,
    blob: &ID3DBlob,
) -> Result<std::collections::BTreeSet<String>> {
    let code = bytes(blob);
    let asm = gpu.check("D3DDisassemble", unsafe {
        D3DDisassemble(
            code.as_ptr().cast(),
            code.len(),
            D3D_DISASM_PRINT_HEX_LITERALS,
            PCSTR::null(),
        )
    })?;
    let listing = std::str::from_utf8(bytes(&asm))
        .map_err(|e| Error::new("unverified_shader_instruction", e.to_string()))?;
    integer_listing(listing)
}

// A DXBC immediate constant buffer is raw 32-bit words. Require complete
// four-word rows, only inside this declaration. No other text is data.
fn constant_row(row: &str) -> Option<bool> {
    let body = row.trim().strip_prefix('{')?;
    let (words, suffix) = body.split_once('}')?;
    let mut n = 0;
    for word in words.split(',') {
        let v = word.trim();
        if let Some(hex) = v.strip_prefix("0x") {
            if hex.is_empty() || hex.len() > 8 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
        } else if v.parse::<i32>().is_err() && v.parse::<u32>().is_err() {
            return None;
        }
        n += 1;
    }
    if n != 4 {
        return None;
    }
    match suffix.trim() {
        "," => Some(true),
        "}" => Some(false),
        _ => None,
    }
}

fn integer_listing(listing: &str) -> Result<std::collections::BTreeSet<String>> {
    let mut table = false;
    let mut ops = std::collections::BTreeSet::new();

    for line in listing.lines() {
        let Some(op) = line.trim_matches('\0').split_whitespace().next() else {
            continue;
        };
        if table || op == "dcl_immediateConstantBuffer" {
            let row = if table {
                line
            } else {
                line.split_once('{')
                    .ok_or_else(|| Error::new("unverified_shader_instruction", line))?
                    .1
            };
            table = constant_row(row)
                .ok_or_else(|| Error::new("unverified_shader_instruction", line))?;
            continue;
        }
        if op.starts_with("//") || op.starts_with("dcl_") || op == "cs_5_0" {
            continue;
        }
        if !matches!(
            op,
            "resinfo_indexable(texture2d)(uint,uint,uint,uint)_uint"
                | "ld_structured_indexable(structured_buffer,"
                | "ldms_indexable(texture2dms)(uint,uint,uint,uint)"
                | "ld_indexable(texture2d)(uint,uint,uint,uint)"
                | "resinfo_indexable(texture2dms)(uint,uint,uint,uint)_uint"
                | "bufinfo"
                | "ld_uav_typed_indexable(texture2d)(uint,uint,uint,uint)"
                | "atomic_umin"
                | "fcall"
                | "label"
                | "countbits"
                | "firstbit_hi"
                | "udiv"
                | "imin"
                | "imax"
                | "umin"
                | "umax"
                | "iaddc"
                | "uaddc"
                | "store_uav_typed"
                | "mov"
                | "movc"
                | "and"
                | "or"
                | "xor"
                | "not"
                | "ishl"
                | "ishr"
                | "ushr"
                | "imul"
                | "iadd"
                | "ineg"
                | "imad"
                | "umul"
                | "umad"
                | "ult"
                | "uge"
                | "ieq"
                | "ine"
                | "ilt"
                | "ige"
                | "ubfe"
                | "ibfe"
                | "bfi"
                | "if_nz"
                | "if_z"
                | "else"
                | "endif"
                | "loop"
                | "endloop"
                | "breakc_nz"
                | "breakc_z"
                | "continuec_nz"
                | "continuec_z"
                | "continue"
                | "retc_nz"
                | "retc_z"
                | "ret"
                | "break"
        ) {
            return Err(Error::new("unverified_shader_instruction", line));
        }
        ops.insert(op.to_owned());
    }
    if table {
        return Err(Error::new(
            "unverified_shader_instruction",
            "unterminated constant declaration",
        ));
    }
    if !ops.contains("store_uav_typed") {
        return Err(Error::new(
            "unverified_shader_instruction",
            "no typed store",
        ));
    }
    Ok(ops)
}

#[test]
fn instruction_audit_rejects_noninteger_operations_and_broken_tables() {
    let header = "cs_5_0\ndcl_immediateConstantBuffer { { 0x00000001, 0, 0, 0 },\n";
    let tail = "{ -1, 2, 3, 4 } }\niadd r0.x, r0.x, r1.x\nstore_uav_typed u0, r0, r1\nret";
    let good = format!("{header}{tail}");
    let ops = integer_listing(&good).unwrap();
    assert!(ops.contains("iadd"));
    for bad in [
        good.replace("iadd", "add"),
        good.replace("iadd", "fcall fp0[0][0]\nlabel fb0\nmul"),
        good.replace("iadd", "utof"),
        good.replace("iadd", "mul"),
        good.replace("0x00000001", "0x100000000"),
        good.replace("-1, 2, 3, 4", "1, 2, 3"),
        good.replace("} }", "} ,"),
        good.replace("} }", "} } mad r0, r1, r2, r3"),
        good.replace("store_uav_typed", "mov"),
        header.to_string(),
        tail.to_string(),
    ] {
        assert!(integer_listing(&bad).is_err(), "{bad}");
    }
}

#[cfg(test)]
fn compiler_kernels() -> [Kernel<'static>; 2] {
    let a:Kernel=(b"RWTexture2D<uint> dst; [numthreads(1,1,1)] void first(uint3 i:SV_DispatchThreadID){dst[i.xy]=i.x^i.y;}",c"bit.hlsl",c"first");
    let b:Kernel=(b"RWTexture2D<uint> dst; [numthreads(1,1,1)] void second(uint3 i:SV_DispatchThreadID){dst[i.xy]=countbits(i.x);}",c"bits.hlsl",c"second");
    [a, b]
}

#[test]
fn compiler_group_preserves_order_and_rejects_invalid_source() {
    let [a, b] = compiler_kernels();
    assert!(compile_group(&[]).unwrap().is_empty());
    for jobs in [[a, b, a], [b, a, b]] {
        let codes = compile_group(&jobs).unwrap();
        assert_eq!(codes.len(), jobs.len());
        for ((_, _, entry), code) in jobs.iter().zip(&codes) {
            let ops = disassemble(bytes(code)).unwrap();
            assert!(ops.contains(if *entry == c"first" {
                "xor"
            } else {
                "countbits"
            }));
        }
    }
    let err = compile_group(&[b, (b"invalid shader", c"invalid.hlsl", c"bad"), a]).unwrap_err();
    assert_eq!(err.code, "directx");
    assert!(err.message.contains("invalid.hlsl") && err.message.contains("bad"));
}

#[cfg(all(test, feature = "hardware-tests"))]
#[test]
fn hardware_compiler_group_creates_shaders() {
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    assert!(gpu.info.actual == Adapter::Hardware);
    let [a, b] = compiler_kernels();
    for jobs in [[a, b, a], [b, a, b]] {
        for code in compile_group(&jobs).unwrap() {
            gpu.compute(&code).unwrap();
        }
    }
}

#[cfg(all(test, feature = "hardware-tests"))]
#[test]
fn perf_parallel_compilers() {
    let gpu = Gpu::new(Adapter::Hardware).unwrap();
    assert!(gpu.info.actual == Adapter::Hardware);
    let kernel:Kernel=(b"RWTexture2D<uint> dst; [numthreads(1,1,1)] void test(uint3 i:SV_DispatchThreadID){dst[i.xy]=i.x^i.y;}",c"reuse.hlsl",c"test");
    let jobs = [kernel; 8];
    let blobs = compile_group(&jobs).unwrap();
    for blob in &blobs {
        assert_eq!(bytes(blob), bytes(&blobs[0]));
        assert!(integer_instructions(&gpu, blob).unwrap().contains("xor"));
        assert_eq!(gpu.compute(blob).unwrap(), gpu.compute(&blobs[0]).unwrap());
    }
}
