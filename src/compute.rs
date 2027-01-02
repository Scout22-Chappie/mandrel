//! The atlas and surface kernels share one direct queue with D3D11On12.
//! Textures stay on that device. Only immutable structured data and constant
//! words are uploaded. Completion transfers ownership back before 11 reads.
use crate::{
    adapter::Adapter,
    d3d::{self, Gpu, dx},
    error::{Error, Result},
};
use std::{
    cell::RefCell,
    fs,
    mem::ManuallyDrop as Md,
    path::PathBuf,
    process::Command,
    rc::Rc,
    sync::{Condvar, Mutex, OnceLock},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Graphics::{
            Direct3D::D3D_FEATURE_LEVEL_11_0,
            Direct3D11::*,
            Direct3D11on12::*,
            Direct3D12::*,
            Dxgi::{Common::*, *},
        },
        System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
    },
    core::{self, Interface},
};

fn api<T>(name: &str, v: core::Result<T>) -> Result<T> {
    v.map_err(|e| dx(name, e))
}
fn io(e: std::io::Error) -> Error {
    Error::new("shader_io", e.to_string())
}
fn compiler() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("MANDREL_DXC") {
        return PathBuf::from(path).canonicalize().map_err(io);
    }
    let kits =
        PathBuf::from(std::env::var_os("ProgramFiles(x86)").ok_or_else(|| {
            Error::new("missing_dxc", "set MANDREL_DXC to the Windows SDK dxc.exe")
        })?)
        .join("Windows Kits/10/bin");
    let mut paths = Vec::new();
    for entry in fs::read_dir(kits).map_err(io)? {
        let entry = entry.map_err(io)?;
        let exe = entry.path().join("x64/dxc.exe");
        if exe.is_file() {
            let version = entry
                .file_name()
                .to_string_lossy()
                .split('.')
                .map(str::parse::<u32>)
                .collect::<std::result::Result<Vec<_>, _>>()
                .map_err(|e| Error::new("sdk_version", e.to_string()))?;
            paths.push((version, exe));
        }
    }
    paths
        .into_iter()
        .max()
        .map(|(_, p)| p)
        .ok_or_else(|| Error::new("missing_dxc", "install the Windows SDK or set MANDREL_DXC"))
}
// Parse executable LLVM instructions, including helper bodies. Metadata can
// contain source names. A call is checked both here and in its definition.
fn audit(asm: &str) -> Result<()> {
    let mut inside = false;
    let mut store = false;
    for raw in asm.lines() {
        let line = raw.split(';').next().expect("first field").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("define ") {
            inside = true;
        }
        if !inside {
            continue;
        }
        if line == "}" {
            inside = false;
            continue;
        }
        let body = line.split_once(" = ").map_or(line, |(_, b)| b);
        let op = body.split_whitespace().next().expect("instruction");
        let banned = line
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|w| {
                matches!(
                    w,
                    "float" | "double" | "half" | "f16" | "f32" | "f64" | "f80" | "f128"
                )
            });
        if banned
            || !(matches!(
                op,
                "define"
                    | "call"
                    | "ret"
                    | "br"
                    | "switch"
                    | "phi"
                    | "select"
                    | "icmp"
                    | "add"
                    | "sub"
                    | "mul"
                    | "sdiv"
                    | "udiv"
                    | "srem"
                    | "urem"
                    | "and"
                    | "or"
                    | "xor"
                    | "lshr"
                    | "ashr"
                    | "shl"
                    | "alloca"
                    | "load"
                    | "store"
                    | "getelementptr"
                    | "extractvalue"
                    | "insertvalue"
                    | "bitcast"
                    | "sext"
                    | "zext"
                    | "trunc"
                    | "unreachable"
                    | "extractelement"
                    | "insertelement"
                    | "shufflevector"
                    | "i32"
                    | "]"
            ) || op.ends_with(':'))
        {
            return Err(Error::new("unverified_shader_instruction", line));
        }
        store |= op == "call" && line.contains("@dx.op.textureStore.i32(");
    }
    if inside || !store {
        return Err(Error::new(
            "unverified_shader_instruction",
            "missing complete integer texture store",
        ));
    }
    Ok(())
}
struct Workspace(PathBuf);
impl Drop for Workspace {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.0) {
            eprintln!("shader workspace cleanup {} {e}", self.0.display())
        }
    }
}
fn capacity(cores: usize, free: u64) -> usize {
    // Reserve one GiB for the driver and the host. Budget one GiB per
    // independent compiler child. The caller always makes forward progress.
    cores.min((free >> 30).saturating_sub(1) as usize).max(1)
}
struct Slot;
static ACTIVE: Mutex<usize> = Mutex::new(0);
static READY: Condvar = Condvar::new();
impl Slot {
    fn acquire() -> Result<Self> {
        static LIMIT: OnceLock<usize> = OnceLock::new();
        let mut count = ACTIVE.lock().expect("compiler slots");
        let limit = if let Some(n) = LIMIT.get() {
            *n
        } else {
            let mut status = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            api("compiler memory", unsafe {
                GlobalMemoryStatusEx(&mut status)
            })?;
            let n = capacity(
                std::thread::available_parallelism().map_err(io)?.get(),
                status.ullAvailPhys.min(status.ullAvailPageFile),
            );
            *LIMIT.get_or_init(|| n)
        };
        while *count >= limit {
            count = READY.wait(count).expect("compiler slots")
        }
        *count += 1;
        Ok(Self)
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        *ACTIVE.lock().expect("compiler slots") -= 1;
        READY.notify_one();
    }
}
pub fn compile(source: &[u8], entry: &str) -> Result<Vec<u8>> {
    let exe = compiler()?;
    let dll = exe.with_file_name("dxcompiler.dll");
    let validator = exe.with_file_name("dxil.dll");
    // A custom executable can resolve its DLLs elsewhere. Do not persist a
    // result if we cannot bind its key to the companion binaries.
    if !dll.try_exists().map_err(io)? || !validator.try_exists().map_err(io)? {
        crate::perf::event("shader_unpinned", 1);
        return compile_uncached(source, entry, &exe);
    }
    crate::shader_cache::get(
        &[include_bytes!("compute.rs"), source, entry.as_bytes()],
        &[&exe, &dll, &validator],
        || compile_uncached(source, entry, &exe),
        |bytes| {
            let _slot = Slot::acquire()?;
            let dir = workspace()?;
            fs::write(dir.0.join("program.dxil"), bytes).map_err(io)?;
            let out = Command::new(&exe)
                .current_dir(&dir.0)
                .args(["-dumpbin", "program.dxil"])
                .output()
                .map_err(io)?;
            if !out.status.success() {
                return Err(Error::new(
                    "shader_disassembly",
                    format!(
                        "DXC {} {}",
                        out.status,
                        String::from_utf8_lossy(&out.stderr)
                    ),
                ));
            }
            audit(
                std::str::from_utf8(&out.stdout)
                    .map_err(|e| Error::new("shader_disassembly", e.to_string()))?,
            )
        },
    )
}
fn workspace() -> Result<Workspace> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static ID: AtomicU64 = AtomicU64::new(0);
    let root = std::env::temp_dir().join(format!(
        "mandrel-dxc-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos(),
        ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&root).map_err(io)?;
    Ok(Workspace(root))
}
fn compile_uncached(source: &[u8], entry: &str, exe: &std::path::Path) -> Result<Vec<u8>> {
    let _slot = Slot::acquire()?;
    let dir = workspace()?;
    fs::write(dir.0.join("kernel.hlsl"), source).map_err(io)?;
    let result = Command::new(exe)
        .current_dir(&dir.0)
        .args([
            "-Ges",
            "-WX",
            "-HV",
            "2018",
            "-O2",
            "-T",
            "cs_6_0",
            "-E",
            entry,
            "-Fo",
            "program.dxil",
            "-Fc",
            "program.ll",
            "kernel.hlsl",
        ])
        .output()
        .map_err(io)?;
    if !result.status.success() {
        return Err(Error::new(
            "shader_compile",
            format!(
                "DXC {entry} {} {}{}",
                result.status,
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            ),
        ));
    }
    audit(&fs::read_to_string(dir.0.join("program.ll")).map_err(io)?)?;
    fs::read(dir.0.join("program.dxil")).map_err(io)
}
type Context = (Rc<Gpu>, Rc<Engine>);
thread_local! {
    static DEVICE: RefCell<Option<Context>>=const{RefCell::new(None)};
    static ACTIVE_SCOPE: std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
}
// Only the owner thread may submit to its immediate context. Explicit
// scope teardown is required before Windows takes the loader lock.
pub struct DeviceScope;
impl DeviceScope {
    pub fn enter() -> Self {
        assert!(!ACTIVE_SCOPE.replace(true));
        Self
    }
}
impl Drop for DeviceScope {
    fn drop(&mut self) {
        discard();
        crate::incremental::clear();
        crate::contact::clear_queries();
        ACTIVE_SCOPE.set(false);
    }
}
pub fn discard() {
    if let Some((gpu, _engine)) = DEVICE.with_borrow_mut(Option::take) {
        unsafe {
            gpu.ctx.ClearState();
            gpu.ctx.Flush();
        }
    }
}
struct Commands {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    heap: ID3D12DescriptorHeap,
    fence: ID3D12Fence,
    serial: u64,
}
pub struct Engine {
    pipelines: RefCell<std::collections::VecDeque<(Vec<u8>, Program)>>,
    commands: RefCell<Option<Commands>>,
    tables: RefCell<std::collections::BTreeMap<&'static str, (Vec<u32>, Buffer)>>,
    pub vertices: RefCell<Option<(Vec<crate::render::Vertex<crate::gpu_fixed::Wide>>, Buffer)>>,

    device: ID3D12Device,
    queue: ID3D12CommandQueue,
    bridge: ID3D11On12Device2,
    messages: Option<ID3D12InfoQueue>,
}
#[derive(Clone)]
pub struct Program {
    root: ID3D12RootSignature,
    state: ID3D12PipelineState,
}
#[derive(Clone)]
pub struct Buffer {
    resource: ID3D12Resource,
    stride: u32,
    count: u32,
}
pub struct Bindings<'a> {
    pub buffers: [Option<&'a Buffer>; 18],
    // Null SRVs must match the shader resource dimension and stride.
    pub optional_stride: [u32; 18],
    pub textures: [Option<&'a ID3D11ShaderResourceView>; 18],
    pub outputs: &'a [Option<ID3D11UnorderedAccessView>],
}
impl<'a> Bindings<'a> {
    pub fn new(outputs: &'a [Option<ID3D11UnorderedAccessView>]) -> Self {
        Self {
            buffers: [None; 18],
            textures: [None; 18],
            optional_stride: [0; 18],
            outputs,
        }
    }
}
impl Engine {
    pub fn acquire(requested: Adapter) -> Result<Context> {
        if let Some((gpu, engine)) = DEVICE.with_borrow(Clone::clone) {
            if gpu.info.requested == requested && unsafe { gpu.factory.IsCurrent() }.as_bool() {
                engine.check("resident device", unsafe {
                    engine.device.GetDeviceRemovedReason()
                })?;
                gpu.check("resident bridge", unsafe {
                    gpu.device.GetDeviceRemovedReason()
                })?;
                crate::perf::event("device_hit", 1);
                return Ok((gpu, engine));
            }
            discard();
        }
        let (gpu, engine) = Self::new(requested)?;
        let pair = (Rc::new(gpu), Rc::new(engine));
        if ACTIVE_SCOPE.get() {
            DEVICE.set(Some(pair.clone()));
        }
        Ok(pair)
    }
    pub fn table(&self, name: &'static str, data: &[u32]) -> Result<Buffer> {
        let mut tables = self.tables.borrow_mut();
        if let Some((k, b)) = tables.get(name)
            && k == data
        {
            return Ok(b.clone());
        }
        let buffer = self.upload(name, data)?;
        if data.len() <= 65536 && tables.len() < 4 {
            tables.insert(name, (data.to_vec(), buffer.clone()));
        }
        Ok(buffer)
    }
    pub fn new(requested: Adapter) -> Result<(Gpu, Self)> {
        d3d::ci_device(requested)?;
        let _time = crate::perf::span("device_init_ns");
        unsafe {
            if cfg!(debug_assertions) {
                static DEBUG: OnceLock<core::Result<()>> = OnceLock::new();
                api(
                    "D3D12GetDebugInterface",
                    DEBUG
                        .get_or_init(|| {
                            let mut debug: Option<ID3D12Debug> = None;
                            D3D12GetDebugInterface(&mut debug)?;
                            debug.expect("D3D12 debug").EnableDebugLayer();
                            Ok(())
                        })
                        .clone(),
                )?;
            }
            let factory: IDXGIFactory6 = api(
                "CreateDXGIFactory2",
                CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)),
            )?;
            let selected = if requested == Adapter::Warp {
                None
            } else {
                d3d::hardware(&factory)?
            };
            let (adapter, actual) = match selected {
                Some(a) => (a, Adapter::Hardware),
                None if requested == Adapter::Hardware => {
                    return Err(Error::new("no_hardware", "DXGI found no hardware adapter"));
                }
                None => (
                    api(
                        "EnumWarpAdapter",
                        factory.EnumWarpAdapter::<IDXGIAdapter1>(),
                    )?,
                    Adapter::Warp,
                ),
            };
            let mut device: Option<ID3D12Device> = None;
            api(
                "D3D12CreateDevice",
                D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_11_0, &mut device),
            )?;
            let device = device.expect("D3D12 device");
            let messages = if cfg!(debug_assertions) {
                Some(api("D3D12 debug queue", device.cast())?)
            } else {
                None
            };
            let queue: ID3D12CommandQueue = api(
                "direct queue",
                device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC::default()),
            )?;
            let mut d = None;
            let mut c = None;
            let flags = if cfg!(debug_assertions) {
                D3D11_CREATE_DEVICE_DEBUG.0
            } else {
                0
            };
            api(
                "D3D11On12CreateDevice",
                D3D11On12CreateDevice(
                    &device,
                    flags,
                    Some(&[D3D_FEATURE_LEVEL_11_0]),
                    Some(&[Some(api("queue IUnknown", queue.cast())?)]),
                    0,
                    Some(&mut d),
                    Some(&mut c),
                    None,
                ),
            )?;
            let gpu = Gpu::from_device(
                factory,
                requested,
                actual,
                d.expect("device"),
                c.expect("context"),
            )?;
            let bridge = api("ID3D11On12Device2", gpu.device.cast())?;
            let engine = Self {
                commands: Default::default(),
                pipelines: Default::default(),
                tables: Default::default(),
                vertices: Default::default(),
                device,
                queue,
                bridge,
                messages,
            };
            engine.check("D3D11On12 initialization", Ok(()))?;
            Ok((gpu, engine))
        }
    }
    fn check<T>(&self, site: &str, result: core::Result<T>) -> Result<T> {
        let mut messages = Vec::new();
        let mut fatal = false;
        if let Some(q) = &self.messages {
            unsafe {
                let count = q.GetNumStoredMessages();
                for i in 0..count {
                    let mut len = 0;
                    api("D3D12 message size", q.GetMessage(i, None, &mut len))?;
                    let mut data = vec![0usize; len.div_ceil(size_of::<usize>())];
                    let ptr = data.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    api("D3D12 message", q.GetMessage(i, Some(ptr), &mut len))?;
                    let msg = &*ptr;
                    fatal |= matches!(
                        msg.Severity,
                        D3D12_MESSAGE_SEVERITY_ERROR | D3D12_MESSAGE_SEVERITY_CORRUPTION
                    );
                    messages.push(format!(
                        "{:?} #{} {}",
                        msg.Severity,
                        msg.ID.0,
                        String::from_utf8_lossy(std::slice::from_raw_parts(
                            msg.pDescription,
                            msg.DescriptionByteLength
                        ))
                    ));
                }
                if count > 0 {
                    q.ClearStoredMessages()
                }
            }
        }
        let mut e = match result {
            Err(e) => dx(site, e),
            Ok(_) if fatal => Error::new("d3d_validation", site),
            Ok(v) => return Ok(v),
        };
        e.debug_messages = messages;
        Err(e)
    }
    pub fn program(&self, bytes: &[u8]) -> Result<Program> {
        let mut cache = self.pipelines.borrow_mut();
        if let Some((_, program)) = cache.iter().find(|(k, _)| k == bytes) {
            crate::perf::event("dxil_pipeline_hit", 1);
            return Ok(program.clone());
        }
        let _time = crate::perf::span("pipeline_ns");
        unsafe {
            let root: ID3D12RootSignature = self.check(
                "material root signature",
                self.device.CreateRootSignature(0, bytes),
            )?;
            let mut desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: Md::new(Some(root.clone())),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: bytes.as_ptr().cast(),
                    BytecodeLength: bytes.len(),
                },
                ..Default::default()
            };
            let result = self.device.CreateComputePipelineState(&desc);
            Md::drop(&mut desc.pRootSignature);
            let state = self.check("material pipeline state", result)?;
            let program = Program { root, state };
            if bytes.len() <= 8 << 20 {
                if cache.len() == 8 {
                    cache.pop_front();
                }
                cache.push_back((bytes.to_vec(), program.clone()));
            }
            Ok(program)
        }
    }
    pub fn upload<T>(&self, name: &str, values: &[T]) -> Result<Buffer> {
        let _time = crate::perf::span("upload_ns");
        let len = size_of_val(values);
        crate::perf::event("upload_bytes", len as u64);
        let count =
            u32::try_from(values.len()).map_err(|_| Error::new("buffer_too_large", name))?;
        let mut buffer: Option<ID3D12Resource> = None;
        unsafe {
            self.check(
                name,
                self.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_UPLOAD,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: len.next_multiple_of(256) as u64,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_GENERIC_READ,
                    None,
                    &mut buffer,
                ),
            )?;
            let resource = buffer.expect("upload heap");
            let mut dest = std::ptr::null_mut();
            self.check(
                name,
                resource.Map(0, Some(&D3D12_RANGE::default()), Some(&mut dest)),
            )?;
            std::ptr::copy_nonoverlapping(values.as_ptr().cast::<u8>(), dest.cast::<u8>(), len);
            resource.Unmap(0, None);
            Ok(Buffer {
                resource,
                stride: size_of::<T>() as u32,
                count,
            })
        }
    }

    pub fn run<T>(
        &self,
        gpu: &Gpu,
        program: &Program,
        bindings: &Bindings<'_>,
        constants: &T,
        groups: [u32; 3],
    ) -> Result<()> {
        let cb = self.upload("material parameters", std::slice::from_ref(constants))?;
        unsafe {
            let ty = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
            let Commands {
                allocator,
                list,
                heap,
                fence,
                serial,
            } = if let Some(c) = self.commands.take() {
                // Returned to the pool only after completion and interop handoff.
                self.check("reset allocator", c.allocator.Reset())?;
                self.check("reset list", c.list.Reset(&c.allocator, &program.state))?;
                crate::perf::event("commands_hit", 1);
                c
            } else {
                let allocator: ID3D12CommandAllocator = self.check(
                    "material allocator",
                    self.device
                        .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT),
                )?;
                let list: ID3D12GraphicsCommandList = self.check(
                    "material list",
                    self.device.CreateCommandList(
                        0,
                        D3D12_COMMAND_LIST_TYPE_DIRECT,
                        &allocator,
                        &program.state,
                    ),
                )?;

                let heap: ID3D12DescriptorHeap = self.check(
                    "material heap",
                    self.device
                        .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                            Type: ty,
                            NumDescriptors: 25,
                            Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                            NodeMask: 0,
                        }),
                )?;
                let fence = self.check(
                    "material fence",
                    self.device.CreateFence(0, D3D12_FENCE_FLAG_NONE),
                )?;
                Commands {
                    allocator,
                    list,
                    heap,
                    fence,
                    serial: 0,
                }
            };
            let serial = serial.checked_add(1).expect("fence exhausted");
            let start = heap.GetCPUDescriptorHandleForHeapStart().ptr;
            let step = self.device.GetDescriptorHandleIncrementSize(ty) as usize;
            let handle = |i: usize| D3D12_CPU_DESCRIPTOR_HANDLE {
                ptr: start + i * step,
            };
            let mut textures = Vec::new();
            for (slot, (buf, tex)) in bindings.buffers.iter().zip(bindings.textures).enumerate() {
                if buf.is_some() || bindings.optional_stride[slot] != 0 {
                    let desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        ViewDimension: D3D12_SRV_DIMENSION_BUFFER,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
                            Buffer: D3D12_BUFFER_SRV {
                                NumElements: buf.map_or(1, |b| b.count),
                                StructureByteStride: buf
                                    .map_or(bindings.optional_stride[slot], |b| b.stride),
                                ..Default::default()
                            },
                        },
                        ..Default::default()
                    };
                    self.device.CreateShaderResourceView(
                        buf.map(|b| &b.resource),
                        Some(&desc),
                        handle(slot),
                    );
                } else if let Some(srv) = tex {
                    let old = gpu.check("input texture", srv.GetResource())?;
                    let new: ID3D12Resource = self.check(
                        "checkout SRV",
                        self.bridge.UnwrapUnderlyingResource(&old, &self.queue),
                    )?;
                    self.device
                        .CreateShaderResourceView(&new, None, handle(slot));
                    textures.push((old, new, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE));
                } else {
                    let null = D3D12_SHADER_RESOURCE_VIEW_DESC {
                        Format: DXGI_FORMAT_R32_UINT,
                        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
                        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
                        ..Default::default()
                    };
                    self.device
                        .CreateShaderResourceView(None, Some(&null), handle(slot));
                }
            }
            for i in 0..7 {
                if let Some(Some(uav)) = bindings.outputs.get(i) {
                    let old = gpu.check("output texture", uav.GetResource())?;
                    let new: ID3D12Resource = self.check(
                        "checkout UAV",
                        self.bridge.UnwrapUnderlyingResource(&old, &self.queue),
                    )?;
                    self.device
                        .CreateUnorderedAccessView(&new, None, None, handle(18 + i));
                    textures.push((old, new, D3D12_RESOURCE_STATE_UNORDERED_ACCESS));
                } else {
                    let null = D3D12_UNORDERED_ACCESS_VIEW_DESC {
                        Format: DXGI_FORMAT_R32_UINT,
                        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
                        ..Default::default()
                    };
                    self.device
                        .CreateUnorderedAccessView(None, None, Some(&null), handle(18 + i));
                }
            }
            // Checkout may enqueue transitions in the translation layer.
            // Submit them before our own queue work and external fence wait.
            gpu.ctx.Flush();
            gpu.check(
                "submit texture checkout",
                gpu.device.GetDeviceRemovedReason(),
            )?;
            // The interop contract hands textures out in COMMON and requires
            // them back in COMMON. The descriptor heap lives until the fence.
            let transition = |reverse: bool| {
                for (_, texture, state) in &textures {
                    let (before, after) = if reverse {
                        (*state, D3D12_RESOURCE_STATE_COMMON)
                    } else {
                        (D3D12_RESOURCE_STATE_COMMON, *state)
                    };
                    let mut barrier = D3D12_RESOURCE_BARRIER {
                        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
                        Anonymous: D3D12_RESOURCE_BARRIER_0 {
                            Transition: Md::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                                pResource: Md::new(Some(texture.clone())),
                                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                                StateBefore: before,
                                StateAfter: after,
                            }),
                        },
                    };
                    list.ResourceBarrier(std::slice::from_ref(&barrier));
                    let mut transition = Md::take(&mut barrier.Anonymous.Transition);
                    Md::drop(&mut transition.pResource);
                }
            };
            transition(false);
            list.SetComputeRootSignature(&program.root);
            list.SetDescriptorHeaps(&[Some(heap.clone())]);
            list.SetComputeRootConstantBufferView(0, cb.resource.GetGPUVirtualAddress());
            list.SetComputeRootDescriptorTable(1, heap.GetGPUDescriptorHandleForHeapStart());
            let timer = if *crate::perf::ENABLED {
                Some(Timestamps::begin(self, &list)?)
            } else {
                None
            };
            list.Dispatch(groups[0], groups[1], groups[2]);
            if let Some(t) = &timer {
                t.end(&list);
            }
            transition(true);
            self.check("record material dispatch", list.Close())?;
            let submitted = crate::perf::span("submission_wait_ns");
            self.queue
                .ExecuteCommandLists(&[Some(api("command list", list.cast())?)]);
            // A validation error from ExecuteCommandLists must not drop the
            // descriptor heap while submitted work is still in flight.
            api("signal material fence", self.queue.Signal(&fence, serial))?;
            api(
                "wait for material",
                fence.SetEventOnCompletion(serial, HANDLE::default()),
            )?;
            drop(submitted);
            self.check("material device", self.device.GetDeviceRemovedReason())?;
            for (old, _, _) in textures {
                self.check(
                    "return texture",
                    self.bridge
                        .ReturnUnderlyingResource(&old, 1, &serial, &Some(fence.clone())),
                )?;
            }
            gpu.check("material interop", gpu.device.GetDeviceRemovedReason())?;
            if let Some(t) = timer {
                t.report(self)?;
            }
            self.commands.replace(Some(Commands {
                allocator,
                list,
                heap,
                fence,
                serial,
            }));
            Ok(())
        }
    }
}
// Diagnostics only. Record queue ticks bracketing dispatch, read exactly
// two u64 values after the submission fence, never during GPU execution.
struct Timestamps {
    heap: ID3D12QueryHeap,
    data: ID3D12Resource,
}
impl Timestamps {
    fn begin(engine: &Engine, list: &ID3D12GraphicsCommandList) -> Result<Self> {
        let mut heap = None;
        let mut data = None;
        unsafe {
            engine.check(
                "timestamp heap",
                engine.device.CreateQueryHeap(
                    &D3D12_QUERY_HEAP_DESC {
                        Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                        Count: 2,
                        NodeMask: 0,
                    },
                    &mut heap,
                ),
            )?;
            engine.check(
                "timestamp readback",
                engine.device.CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_READBACK,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                        Width: 16,
                        Height: 1,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut data,
                ),
            )?;
            let timer = Self {
                heap: heap.expect("query heap"),
                data: data.expect("timestamp readback"),
            };
            list.EndQuery(&timer.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0);
            Ok(timer)
        }
    }
    fn end(&self, list: &ID3D12GraphicsCommandList) {
        unsafe {
            list.EndQuery(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(&self.heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &self.data, 0);
        }
    }
    fn report(self, engine: &Engine) -> Result<()> {
        unsafe {
            let hz = engine.check("timestamp frequency", engine.queue.GetTimestampFrequency())?;
            let mut ptr = std::ptr::null_mut();
            engine.check("timestamp map", self.data.Map(0, None, Some(&mut ptr)))?;
            let [start, end] = ptr.cast::<[u64; 2]>().read_unaligned();
            self.data.Unmap(0, Some(&D3D12_RANGE::default()));
            crate::perf::event(
                "gpu_dispatch_ns",
                (u128::from(end - start) * 1_000_000_000 / u128::from(hz)) as u64,
            );
        }
        Ok(())
    }
}
#[test]
fn dxil_contract() {
    assert_eq!(capacity(12, 5 << 30), 4);
    assert_eq!(capacity(2, 16 << 30), 2);
    assert_eq!(capacity(1, 1), 1);
    let good = "define void @main() {\n call void @dx.op.textureStore.i32()\n ret void\n}";
    audit(good).unwrap();
    for bad in [
        "fadd",
        "fdiv",
        "fptoui",
        "sitofp",
        "call float @dx.op.unary.f32()",
        "bitcast i32 1 to float",
    ] {
        assert!(audit(&format!("{good}\ndefine void @other() {{\n{bad}\n}}")).is_err());
    }
    assert!(audit("define void @main() {\n ret void\n}").is_err());
    assert!(audit(&good.replace('}', "")).is_err());
}

#[cfg(all(test, feature = "hardware-tests"))]
#[test]
fn perf_hardware_scope() {
    let weak = {
        let _scope = DeviceScope::enter();
        let (gpu, engine) = Engine::acquire(Adapter::Hardware).unwrap();
        eprintln!("hardware {}", gpu.info.name);
        assert!(gpu.info.actual == Adapter::Hardware);
        let (again, second) = Engine::acquire(Adapter::Hardware).unwrap();
        assert!(Rc::ptr_eq(&gpu, &again) && Rc::ptr_eq(&engine, &second));
        (Rc::downgrade(&gpu), Rc::downgrade(&engine))
    };
    assert!(weak.0.upgrade().is_none() && weak.1.upgrade().is_none());
}
