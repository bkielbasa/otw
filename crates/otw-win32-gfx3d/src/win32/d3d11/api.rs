//! Direct3D 11 and DXGI for 64-bit and 32-bit programs: the exported
//! functions (D3D11CreateDevice, D3D11CreateDeviceAndSwapChain,
//! CreateDXGIFactory*) and every method of the objects they hand out.
//! A 32-bit program's objects have vtables of 4-byte entries, its
//! methods pop their stack slots (stdcall, `com::arg_count`), and the
//! structures with pointers in them (D3D11_SUBRESOURCE_DATA,
//! D3D11_INPUT_ELEMENT_DESC, D3D11_MAPPED_SUBRESOURCE, DXGI_SWAP_CHAIN_DESC,
//! DXGI_ADAPTER_DESC, DXGI_OUTPUT_DESC, arrays of interface pointers) are
//! laid out with 4-byte pointers. The device is a
//! software one, as Windows' WARP: "Microsoft Basic Render Driver",
//! feature level 11_0. Structures are read from the program's memory into
//! the pipeline's (`pipeline`); Present draws the back buffer into the
//! window like any GDI picture.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, sync::Arc};

use super::bc;
use super::com::{self, guid_bytes, Kind};
use super::dxbc::Shader;
use super::format;
use super::pipeline::{
    self, BlendState, ConstantBuffer, Data, DepthStencilState, DrawCall, InputElement, Pipeline, RasterizerState, Resource, Sampler,
    SoEntry, StencilOps, StreamOutput, Texture, VertexBuffer, View,
};
use crate::kernel::pe::ImportName;
use crate::win32::{raster, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

mod compiler;
mod composition;
mod context;
mod device;
mod duplication;
mod dxgi;
mod reflection;
mod resource;
mod video;

use self::{compiler::*, resource::*, device::*, context::*, dxgi::*};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_FAIL: u64 = 0x8000_4005;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_OUTOFMEMORY: u64 = 0x8007_000E;
/// A stage's shader resource slots (constant buffers and samplers have
/// fewer, and are kept to them where they are set).
const SLOTS: u32 = 128;
/// Unordered access view slots (D3D11.1's 64).
const UAV_SLOTS: u32 = 64;
const DXGI_ERROR_NOT_FOUND: u64 = 0x887A_0002;
const DXGI_ERROR_UNSUPPORTED: u64 = 0x887A_0004;
const DXGI_ERROR_INVALID_CALL: u64 = 0x887A_0001;
const DXGI_ERROR_FRAME_STATISTICS_DISJOINT: u64 = 0x887A_000B;

/// The feature level the device offers.
pub const FEATURE_LEVEL: u32 = 0xB000;

/// D3D11_CREATE_DEVICE_VIDEO_SUPPORT.
const CREATE_VIDEO_SUPPORT: u32 = 0x800;

/// D3D_DRIVER_TYPE_WARP.
const DRIVER_TYPE_WARP: u32 = 5;

/// The user-mode driver's version, 10.0.19041.1 as four 16-bit parts (the
/// software adapter's, as Windows 10 2004 reports it).
const DRIVER_VERSION: u64 = (10 << 48) | (19041 << 16) | 1;

/// What a COM object is.
#[derive(Clone, Debug)]
enum Object {
    Factory,
    /// An adapter of `adapters`: 0 the display one, 1 the software one.
    Adapter(u32),
    Output,
    Device { context: u32, dxgi: u32, flags: u32, adapter: u32 },
    DxgiDevice { device: u32 },
    Context { device: u32 },
    SwapChain(SwapChain),
    /// A buffer or texture: its resource, its description as given.
    Resource { kind: Kind, id: u32, desc: Vec<u8> },
    View { kind: Kind, view: View, resource: u32, desc: Vec<u8> },
    InputLayout(Arc<Vec<InputElement>>),
    /// A shader, and a geometry shader's stream output.
    Shader(Kind, Option<Arc<Shader>>, Option<Arc<StreamOutput>>),
    Blend(BlendState, Vec<u8>),
    DepthStencil(DepthStencilState, Vec<u8>),
    Rasterizer(RasterizerState, Vec<u8>),
    Sampler(Sampler, Vec<u8>),
    Query(Vec<u8>),
    /// A class linkage: the shaders created with it (whose class
    /// instances GetClassInstance finds).
    ClassLinkage(Vec<Arc<Shader>>),
    ClassInstance(ClassInstance),
    /// An ID3DBlob's bytes, in the program's memory.
    Blob { data: u32, size: u32 },
    /// The IDXGIResource side of the buffer or texture object `resource`.
    DxgiResource { resource: u32 },
    /// The IDXGIKeyedMutex of the texture object `resource`.
    KeyedMutex { resource: u32 },
    /// The ID3D10Multithread of `device` (a device or an immediate
    /// context), and whether it is protected.
    Multithread { device: u32, protected: bool },
    /// A DirectComposition device, over the Direct3D device `rendering`
    /// (0: none) whose textures its surfaces hand out to draw in; the
    /// second as Windows 8's IDCompositionDevice (#3020).
    DcompDevice { rendering: u32 },
    DcompFirstDevice { rendering: u32 },
    /// A composition target: `hwnd`'s, made by the DirectComposition
    /// device `device`, showing the visual `root`.
    DcompTarget { device: u32, hwnd: u32, root: u32 },
    DcompVisual(super::dcomp::Visual),
    /// A rectangle clip: its edges and corner radii (#380).
    DcompClip(super::dcomp::RectClip),
    /// A transform object (#377).
    DcompTransform(super::dcomp::Transform),
    /// ID3D11ShaderReflection, and its parts (see `reflection`).
    ShaderReflection(Arc<reflection::Reflected>),
    ReflectionBuffer(Arc<reflection::BufferPart>),
    ReflectionVariable(Arc<reflection::VariablePart>),
    ReflectionType(Arc<reflection::TypePart>),
    /// An IDCompositionSurface or IDCompositionVirtualSurface (#235).
    DcompSurface(composition::Surface),
    /// An IDCompositionSurfaceFactory, over the Direct3D device
    /// `rendering` its surfaces' draw textures belong to (#379).
    DcompSurfaceFactory { rendering: u32 },
    /// A surface from a composition surface handle or a window (#379).
    DcompSource(composition::Source),
    /// IDXGIFactoryMedia: the factory's side for swap chains bound to a
    /// composition surface handle (#379).
    FactoryMedia,
    /// An effect group (#378).
    DcompEffectGroup(super::dcomp::EffectGroup),
    /// An animation function (#378).
    DcompAnimation(super::dcomp::Animation),
    /// ID3D11VideoDevice of `device` (#391).
    VideoDevice { device: u32 },
    /// ID3D11VideoContext of the immediate context `context`.
    VideoContext { context: u32 },
    /// A video processor enumerator: its content description.
    VideoEnumerator([u32; 10]),
    VideoProcessor(Box<video::Processor>),
    /// A video processor input or output view.
    VideoView(video::VideoView),
    /// IDXGIOutputDuplication: the desktop's frames (#2754).
    Duplication(duplication::Duplication),
}

/// An ID3D11ClassInstance: its linkage, its name (none when created by
/// CreateClassInstance) and index, its class type's name, and where its
/// data is: constant buffer, offset in it in registers, first texture
/// and first sampler (`this[]` in the shader).
#[derive(Clone, Debug)]
struct ClassInstance {
    linkage: u32,
    name: String,
    index: u32,
    type_name: String,
    data: [u32; 4],
    created: bool,
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Factory => Kind::Factory,
            Object::Adapter(_) => Kind::Adapter,
            Object::Output => Kind::Output,
            Object::Device { .. } => Kind::Device,
            Object::DxgiDevice { .. } => Kind::DxgiDevice,
            Object::Context { .. } => Kind::Context,
            Object::SwapChain(_) => Kind::SwapChain,
            Object::Resource { kind, .. } | Object::View { kind, .. } | Object::Shader(kind, ..) => *kind,
            Object::InputLayout(_) => Kind::InputLayout,
            Object::Blend(..) => Kind::BlendState,
            Object::DepthStencil(..) => Kind::DepthStencilState,
            Object::Rasterizer(..) => Kind::RasterizerState,
            Object::Sampler(..) => Kind::SamplerState,
            Object::Query(_) => Kind::Query,
            Object::ClassLinkage(_) => Kind::ClassLinkage,
            Object::ClassInstance(_) => Kind::ClassInstance,
            Object::Blob { .. } => Kind::Blob,
            Object::DxgiResource { .. } => Kind::DxgiResource,
            Object::KeyedMutex { .. } => Kind::KeyedMutex,
            Object::Multithread { .. } => Kind::Multithread,
            Object::DcompDevice { .. } => Kind::DcompDevice,
            Object::DcompFirstDevice { .. } => Kind::DcompFirstDevice,
            Object::DcompTarget { .. } => Kind::DcompTarget,
            Object::DcompVisual(_) => Kind::DcompVisual,
            Object::DcompClip(_) => Kind::DcompClip,
            Object::ShaderReflection(_) => Kind::ShaderReflection,
            Object::ReflectionBuffer(_) => Kind::ReflectionBuffer,
            Object::ReflectionVariable(_) => Kind::ReflectionVariable,
            Object::ReflectionType(_) => Kind::ReflectionType,
            Object::DcompSurface(s) => if s.virtual_ { Kind::DcompVirtualSurface } else { Kind::DcompSurface },
            Object::DcompSurfaceFactory { .. } => Kind::DcompSurfaceFactory,
            Object::DcompSource(_) => Kind::DcompSource,
            Object::FactoryMedia => Kind::FactoryMedia,
            Object::DcompEffectGroup(_) => Kind::DcompEffectGroup,
            Object::DcompAnimation(_) => Kind::DcompAnimation,
            Object::VideoDevice { .. } => Kind::VideoDevice,
            Object::VideoContext { .. } => Kind::VideoContext,
            Object::VideoEnumerator(_) => Kind::VideoProcessorEnumerator,
            Object::VideoProcessor(_) => Kind::VideoProcessor,
            Object::VideoView(v) => v.kind,
            Object::Duplication(_) => Kind::Duplication,
            Object::DcompTransform(t) => {
                use super::dcomp::Transform as T;
                match t {
                    T::Translate(_) => Kind::DcompTranslate,
                    T::Scale(_) => Kind::DcompScale,
                    T::Rotate(_) => Kind::DcompRotate,
                    T::Skew(_) => Kind::DcompSkew,
                    T::Matrix(_) => Kind::DcompMatrix,
                    T::Group(_) => Kind::DcompTransformGroup,
                    T::Translate3D(_) => Kind::DcompTranslate3D,
                    T::Scale3D(_) => Kind::DcompScale3D,
                    T::Rotate3D(_) => Kind::DcompRotate3D,
                    T::Matrix3D(_) => Kind::DcompMatrix3D,
                    T::Group3D(_) => Kind::DcompTransform3DGroup,
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct SwapChain {
    device: u32,
    hwnd: u32,
    /// The back buffer's texture object.
    buffer: u32,
    width: u32,
    height: u32,
    format: u32,
    count: u32,
    presents: u32,
    /// DXGI_ALPHA_MODE: 1 (premultiplied) blends in a composition.
    alpha: u32,
    /// The composition surface handle (its `surface_handles` id) it was
    /// made for with IDXGIFactoryMedia, 0 for none (#379).
    surface: u32,
    /// With DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT (#1965):
    /// the swap chain's own handle to its frame latency semaphore and
    /// its maximum frame latency; None without the flag.
    waitable: Option<Waitable>,
}

/// A swap chain's frame latency waitable object (#1965), as Windows
/// keeps it (`flw1965`): a semaphore at 1 to start, one more for each
/// Present, the rise for a higher maximum latency.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Waitable {
    /// The swap chain's handle to the semaphore, in the program's
    /// process; GetFrameLatencyWaitableObject gives out copies.
    semaphore: u32,
    latency: u32,
}

/// What a context has bound, as objects (for the Get* methods).
#[derive(Clone, Debug, Default)]
struct Bound {
    objects: HashMap<(&'static str, u32), u32>,
}

#[derive(Default)]
pub struct State {
    objects: HashMap<u32, (Object, u32)>,
    vtables: HashMap<Kind, u32>,
    pub resources: HashMap<u32, Resource>,
    next_resource: u32,
    pipelines: HashMap<u32, Pipeline>,
    bound: HashMap<u32, Bound>,
    /// Guest memory handed out by Map, per (resource, subresource).
    mapped: HashMap<(u32, u32), (u32, u32)>,
    /// NT handles IDXGIResource1::CreateSharedHandle gave out (kernel
    /// event objects, so CloseHandle works), and their resources' objects.
    nt_shared: HashMap<u32, u32>,
    /// DCompositionCreateSurfaceHandle's handles (kernel event objects,
    /// so CloseHandle works), each with an id of its own that the swap
    /// chain made for it and the surfaces made from it keep: a handle
    /// closed and its number given out again names a new surface (#379).
    surface_handles: HashMap<u32, u32>,
    next_surface_handle: u32,
    /// DirectComposition's animated properties (#378): (object,
    /// property) and the animation bound to it.
    animated: std::collections::BTreeMap<(u32, u32), super::dcomp::Bound>,
    /// DirectComposition targets a composition swap chain's Present
    /// left to compose, and since when (#391): the next Commit, vertical
    /// blank or call a frame later composes them, as DWM does after
    /// Present returns.
    pending: std::collections::BTreeMap<u32, f64>,
    /// The device each device child (resource, view, state, shader, back
    /// buffer) was made by, for GetDevice: a program with several devices
    /// checks a texture's is the one it uses (ANGLE's
    /// EGL_D3D_TEXTURE_ANGLE pbuffers, #192).
    owners: HashMap<u32, u32>,
    /// The device whose method is making objects now.
    making_for: Option<u32>,
    /// A thread draws without the process's lock, over the resources
    /// taken out of `resources` (`off_lock`).
    drawing: bool,
    factory: Option<u32>,
    adapters: [Option<u32>; 2],
    output: Option<u32>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "d3d11::State({} objects, {} resources)", self.objects.len(), self.resources.len())
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_D3D").is_some()
}

/// Direct3D can be turned off (the subsystem then reports no device, as
/// before it had one).
fn disabled() -> bool {
    std::env::var_os("OTW_NO_D3D11").is_some()
}

/// The DLLs and names served here.
pub fn handles(dll: &str, name: &str) -> bool {
    let dll = crate::win32::AsciiLower::new(dll.rsplit(['\\', '/']).next().unwrap_or(dll));
    let dll = dll.strip_suffix(".dll").unwrap_or(&dll);
    ((dll == "d3d11" || dll == "dxgi") && (com::EXPORTS.contains(&name) || name.starts_with("D3D_")))
        || (dll.starts_with("d3dcompiler_") && com::COMPILER_EXPORTS.contains(&name))
        || (dll == "dcomp" && com::DCOMP_EXPORTS.contains(&name))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "D3D11CreateDevice" => 10,
        "D3D11CreateDeviceAndSwapChain" => 12,
        "CreateDXGIFactory" | "CreateDXGIFactory1" => 2,
        "CreateDXGIFactory2" | "DXGIGetDebugInterface1" => 3,
        "DCompositionCreateDevice" | "DCompositionCreateDevice2" | "DCompositionCreateDevice3" | "DCompositionCreateSurfaceHandle" => 3,
        "D3DCompile" => 11,
        "D3DCompile2" => 14,
        "D3DPreprocess" => 7,
        "D3DDisassemble" | "D3DGetBlobPart" => 5,
        "D3DReflect" | "D3DStripShader" => 4,
        "D3DCreateBlob" => 2,
        _ if name.starts_with("D3D_") => 12,
        _ => return None,
    })
}

/// The stack slots a 32-bit program's call pops, `this` included.
pub fn arg_count32(name: &str) -> Option<usize> {
    Some(match name {
        "D3D11CreateDevice" => 10,
        "D3D11CreateDeviceAndSwapChain" => 12,
        "CreateDXGIFactory" | "CreateDXGIFactory1" => 2,
        "CreateDXGIFactory2" | "DXGIGetDebugInterface1" => 3,
        "DCompositionCreateDevice" | "DCompositionCreateDevice2" | "DCompositionCreateDevice3" | "DCompositionCreateSurfaceHandle" => 3,
        "D3DCompile" | "D3DCompile2" | "D3DPreprocess" | "D3DDisassemble" | "D3DGetBlobPart" | "D3DReflect" | "D3DStripShader"
        | "D3DCreateBlob" => arg_count(name)?,
        _ => {
            let (kind, method) = name.strip_prefix("D3D_")?.split_once('_')?;
            1 + com::arg_count(com::kind_named(kind)?, method)?
        }
    })
}


/// Direct3D 11, DXGI, DirectComposition and the D3D compiler's exports
/// (the shader compiler is `d3dcompiler`'s, its blobs this device's
/// objects) in the DLL registry (#401).
pub struct Direct3D11;

/// What `leaves` registers.
pub static DLL: Direct3D11 = Direct3D11;

impl crate::win32::dlls::Dll for Direct3D11 {
    fn name(&self) -> &'static str {
        "d3d11"
    }

    fn order(&self) -> u8 {
        50
    }

    fn wide32_arg_count(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count32(text))
    }

    // Its COM methods pop their own stack slots (#66).
    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        let wide: Vec<u64> = args.iter().map(|&a| u64::from(a)).collect();
        Some(call(ctx, memory, text, &wide))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(arg_count(text))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|text| handles(dll, text))?;
        Some(call(ctx, memory, text, args))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(com::entry_names().into_iter().map(|name| ("d3d11.dll".to_owned(), name)));
    }
}
/// The program's pointer size (8 for 64-bit programs, 4 for 32-bit ones).
fn ptr(memory: &dyn GuestMemory) -> u32 {
    memory.ptr_size()
}

// ── Objects ─────────────────────────────────────────────────────────────

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = com::vtable_methods(kind).into_iter().map(|m| format!("{}{m}", com::prefix(kind))).collect();
    let size = ptr(memory);
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_ptr(table + size * index as u32, u64::from(ctx.builtin_proc(name)));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let table = vtable(ctx, memory, object.kind());
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, &[0; 16]);
    let _ = memory.write_ptr(va, u64::from(table));
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.objects.insert(va, (object, 1));
    state.owners.remove(&va);
    if let Some(device) = state.making_for {
        state.owners.insert(va, device);
    }
    va
}

/// The device that made the device child `va`: the one recorded when it
/// was made, or the process's first.
fn owner(ctx: &ApiContext, va: u32) -> Option<u32> {
    let shared = ctx.shared.borrow();
    let state = shared.ext.get::<State>();
    state
        .owners
        .get(&va)
        .copied()
        .filter(|device| matches!(state.objects.get(device), Some((Object::Device { .. }, _))))
        .or_else(|| state.objects.iter().find(|(_, (o, _))| matches!(o, Object::Device { .. })).map(|(va, _)| *va))
}

/// Run `f` with the objects it makes recorded as `device`'s.
fn making<R>(ctx: &ApiContext, device: Option<u32>, f: impl FnOnce() -> R) -> R {
    let before = std::mem::replace(&mut ctx.shared.borrow_mut().ext.get_mut::<State>().making_for, device);
    let result = f();
    ctx.shared.borrow_mut().ext.get_mut::<State>().making_for = before;
    result
}

fn object(ctx: &ApiContext, va: u32) -> Option<Object> {
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(o, _)| o.clone())
}

fn add_ref(ctx: &ApiContext, va: u32) {
    if let Some((_, refs)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        *refs += 1;
    }
}

// The u32-address helpers below are the tests' own now: the methods take
// a 64-bit program's pointers whole (#2028).
#[cfg(test)]
fn put_ptr(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    put_ptr_at(memory, u64::from(at), value);
}

/// A pointer-sized value written at a whole address: a 64-bit program's
/// out may be above 4 GiB (#2084).
fn put_ptr_at(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    if at != 0 {
        let _ = crate::win32::GuestMemoryAt::write_ptr_at(memory, at, u64::from(value));
    }
}

#[cfg(test)]
fn get_ptr(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_ptr(at).unwrap_or(0) as u32
}

/// Hand out an object (with a reference) through `out`, an out at a whole
/// address (#2084).
fn give_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u64, va: u32) {
    if va != 0 && out != 0 {
        add_ref(ctx, va);
    }
    put_ptr_at(memory, out, va);
}

fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if kind == Kind::Adapter {
        return adapter_object(ctx, memory, 0);
    }
    let existing = {
        let shared = ctx.shared.borrow();
        match kind {
            Kind::Factory => shared.ext.get::<State>().factory,
            Kind::Adapter => None,
            _ => shared.ext.get::<State>().output,
        }
    };
    if let Some(va) = existing {
        return va;
    }
    let object = match kind {
        Kind::Factory => Object::Factory,
        Kind::Adapter => Object::Adapter(0),
        _ => Object::Output,
    };
    let va = new_object(ctx, memory, object);
    let mut shared = ctx.shared.borrow_mut();
    match kind {
        Kind::Factory => shared.ext.get_mut::<State>().factory = Some(va),
        Kind::Adapter => {}
        _ => shared.ext.get_mut::<State>().output = Some(va),
    }
    va
}

/// The adapter object `index` (0 or 1), made when first asked for.
fn adapter_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, index: u32) -> u32 {
    let index = index.min(1);
    if let Some(va) = ctx.shared.borrow().ext.get::<State>().adapters[index as usize] {
        return va;
    }
    let va = new_object(ctx, memory, Object::Adapter(index));
    ctx.shared.borrow_mut().ext.get_mut::<State>().adapters[index as usize] = Some(va);
    va
}

/// The adapter D3D11CreateDevice makes a device on (measured on Windows
/// without a GPU, #1821): the one given, else the software one for WARP
/// and the display one for any other driver type.
/// The adapter whole: OTW's objects are below 4 GiB, so one above is none
/// of them (the default adapter, as for any other), though its low half
/// may be one of OTW's adapters (#2028).
fn device_adapter_for(ctx: &ApiContext, adapter: u64, driver_type: u32) -> u32 {
    if adapter != 0 {
        return u32::try_from(adapter).map_or(0, |va| adapter_index(ctx, va));
    }
    u32::from(driver_type == DRIVER_TYPE_WARP)
}

/// Which adapter an adapter object is (0 for anything else).
fn adapter_index(ctx: &ApiContext, va: u32) -> u32 {
    match object(ctx, va) {
        Some(Object::Adapter(index)) => index,
        _ => 0,
    }
}

/// The adapter a device was made on.
fn device_adapter(ctx: &ApiContext, device: u32) -> u32 {
    match object(ctx, device) {
        Some(Object::Device { adapter, .. }) => adapter,
        _ => 0,
    }
}

fn new_resource(ctx: &ApiContext, resource: Resource) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next_resource += 1;
    let id = state.next_resource;
    state.resources.insert(id, resource);
    id
}

/// The resource behind a buffer or texture object.
fn resource_id(ctx: &ApiContext, va: u32) -> Option<u32> {
    match object(ctx, va)? {
        Object::Resource { id, .. } => Some(id),
        _ => None,
    }
}

#[cfg(test)]
fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32) -> (u32, u32) {
    create_device_on(ctx, memory, flags, 0)
}

/// A device on adapter `adapter` (0 the display one, 1 the software one).
fn create_device_on(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32, adapter: u32) -> (u32, u32) {
    let device = new_object(ctx, memory, Object::Device { context: 0, dxgi: 0, flags, adapter });
    let context = new_object(ctx, memory, Object::Context { device });
    let dxgi = new_object(ctx, memory, Object::DxgiDevice { device });
    let mut shared = ctx.shared.borrow_mut();
    if let Some((Object::Device { context: c, dxgi: d, .. }, _)) = shared.ext.get_mut::<State>().objects.get_mut(&device) {
        *c = context;
        *d = dxgi;
    }
    shared.ext.get_mut::<State>().pipelines.insert(context, Pipeline { topology: 0, ..Pipeline::default() });
    (device, context)
}

/// The device an object belongs to (the device itself, its DXGI side or
/// its context).
fn device_of(ctx: &ApiContext, va: u32) -> Option<u32> {
    match object(ctx, va)? {
        Object::Device { .. } => Some(va),
        Object::DxgiDevice { device } | Object::Context { device } => Some(device),
        _ => None,
    }
}

fn context_of(ctx: &ApiContext, device: u32) -> u32 {
    match object(ctx, device) {
        Some(Object::Device { context, .. }) => context,
        _ => 0,
    }
}

// ── Reading structures ──────────────────────────────────────────────────

#[cfg(test)]
fn u32_at(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_u32(at).unwrap_or(0)
}

#[cfg(test)]
fn bytes(memory: &mut dyn GuestMemory, at: u32, size: usize) -> Vec<u8> {
    bytes_at(memory, u64::from(at), size)
}

/// [`bytes`] at a whole address (#2084).
fn bytes_at(memory: &mut dyn GuestMemory, at: u64, size: usize) -> Vec<u8> {
    // Unreadable: zeros for a description, nothing for a program's
    // buffer (its size may be 4 GiB of zeros, #351).
    let fallback = || if size <= 4096 { vec![0; size] } else { Vec::new() };
    if at == 0 {
        return fallback();
    }
    memory.read_bytes_at(at, size).unwrap_or_else(fallback)
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

fn cstr(memory: &mut dyn GuestMemory, at: u32) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
}

/// [`cstr`] at a whole address (a 64-bit program's, #2028).
fn cstr_at(memory: &mut dyn GuestMemory, at: u64) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr_at(memory, at)).into_owned()
}

/// D3D11_SUBRESOURCE_DATA entries: (pointer, row pitch, slice pitch);
/// 16 bytes each for a 64-bit program, 12 for a 32-bit one. The array
/// and the pointers in it whole (a 64-bit program's, #2028).
fn initial_data(memory: &mut dyn GuestMemory, at: u64, index: u32) -> Option<(u64, u32, u32)> {
    if at == 0 {
        return None;
    }
    let p = u64::from(ptr(memory));
    let entry = at + u64::from(index) * (p + 8);
    let word = |memory: &mut dyn GuestMemory, at: u64| memory.read_u32_at(at).unwrap_or(0);
    Some((memory.read_ptr_at(entry).unwrap_or(0), word(memory, entry + p), word(memory, entry + p + 4)))
}

/// Copy rows of a subresource from the program (rows `pitch` apart; of
/// a block-compressed texture, rows of blocks), at a whole address.
fn upload(memory: &mut dyn GuestMemory, texture: &mut Texture, subresource: usize, mip: u32, from: u64, pitch: u32, slice_pitch: u32) {
    let (w, h, d) = texture.mip_elements(mip);
    let row = w as usize * texture.element_size();
    let pitch = if pitch == 0 { row as u32 } else { pitch };
    let slice_pitch = if slice_pitch == 0 { pitch * h } else { slice_pitch };
    let Some(data) = texture.data.get_mut(subresource) else { return };
    for z in 0..d {
        for y in 0..h {
            let at = u64::from(z * slice_pitch + y * pitch);
            if let Some(src) = memory.read_bytes_at(from + at, row) {
                let to = (z as usize * h as usize + y as usize) * row;
                data[to..to + row].copy_from_slice(&src);
            }
        }
    }
}

// The state descriptions at whole addresses (a 64-bit program's, #2028).

fn read_blend(memory: &mut dyn GuestMemory, at: u64) -> (BlendState, Vec<u8>) {
    let desc = bytes_at(memory, at, 264);
    let mut state = BlendState { independent: le32(&desc, 4) != 0, ..BlendState::default() };
    for (i, target) in state.targets.iter_mut().enumerate() {
        let base = 8 + i * 32;
        let enabled = le32(&desc, base) != 0;
        *target = raster::Blend {
            enabled,
            src_rgb: pipeline::blend_factor(le32(&desc, base + 4)),
            dst_rgb: pipeline::blend_factor(le32(&desc, base + 8)),
            op_rgb: pipeline::blend_op(le32(&desc, base + 12)),
            src_alpha: pipeline::blend_factor(le32(&desc, base + 16)),
            dst_alpha: pipeline::blend_factor(le32(&desc, base + 20)),
            op_alpha: pipeline::blend_op(le32(&desc, base + 24)),
            write_mask: desc.get(base + 28).copied().unwrap_or(0xF) & 0xF,
        };
    }
    (state, desc)
}

fn read_depth_stencil(memory: &mut dyn GuestMemory, at: u64) -> (DepthStencilState, Vec<u8>) {
    let desc = bytes_at(memory, at, 52);
    let ops = |base: usize| StencilOps { fail: le32(&desc, base), depth_fail: le32(&desc, base + 4), pass: le32(&desc, base + 8), func: le32(&desc, base + 12) };
    let state = DepthStencilState {
        depth: le32(&desc, 0) != 0,
        depth_write: le32(&desc, 4) != 0,
        depth_func: le32(&desc, 8),
        stencil: le32(&desc, 12) != 0,
        read_mask: desc[16],
        write_mask: desc[17],
        front: ops(20),
        back: ops(36),
    };
    (state, desc)
}

fn read_rasterizer(memory: &mut dyn GuestMemory, at: u64) -> (RasterizerState, Vec<u8>) {
    let desc = bytes_at(memory, at, 40);
    let state = RasterizerState {
        wireframe: le32(&desc, 0) == 2,
        cull: le32(&desc, 4),
        front_ccw: le32(&desc, 8) != 0,
        depth_clip: le32(&desc, 24) != 0,
        scissor: le32(&desc, 28) != 0,
        depth_bias: le32(&desc, 12) as i32,
        bias_clamp: f32::from_bits(le32(&desc, 16)),
        slope_bias: f32::from_bits(le32(&desc, 20)),
    };
    (state, desc)
}

fn read_sampler(memory: &mut dyn GuestMemory, at: u64) -> (Sampler, Vec<u8>) {
    let desc = bytes_at(memory, at, 52);
    let f = |at: usize| f32::from_bits(le32(&desc, at));
    let sampler = Sampler {
        filter: le32(&desc, 0),
        address: [le32(&desc, 4), le32(&desc, 8), le32(&desc, 12)],
        mip_bias: f(16),
        compare: le32(&desc, 24),
        border: [f(28), f(32), f(36), f(40)],
        min_lod: f(44),
        max_lod: f(48),
        max_anisotropy: le32(&desc, 20).clamp(1, 16),
    };
    (sampler, desc)
}

// ── Entry ───────────────────────────────────────────────────────────────

/// Perform a call (`a`: x64 arguments, or a 32-bit caller's stack slots).
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let wide = ptr(memory) == 8;
    let count = if wide { arg_count(name)? } else { arg_count32(name)? };
    // Firefox's vsync thread waits for the vertical blank 60 times a
    // second: traced, those would be most of the trace.
    let trace = || trace() && !name.ends_with("_WaitForVBlank");
    let thread = memory.current_thread();
    // The exports (factories, devices, D3DCompile) read no resource; what
    // they make joins the resources when the draw's come back.
    if name.starts_with("D3D_") {
        wait_for_draw(ctx, thread, name);
    }
    composition::compose_due(ctx, memory, false);
    let started = std::time::Instant::now();
    let value = if let Some(method) = name.strip_prefix("D3D_") {
        let (kind, method) = method.split_once('_')?;
        let kind = com::kind_named(kind)?;
        if trace() {
            eprintln!("[d3d] {kind:?}.{method} {:x?}", &a[..a.len().min(6)]);
        }
        method_call(ctx, memory, kind, method, a)
    } else {
        if trace() {
            eprintln!("[d3d] {name} {:x?}", &a[..a.len().min(count)]);
        }
        export(ctx, memory, name, a)
    };
    if trace() {
        eprintln!("[d3d]   = {value:#x}");
    }
    let us = started.elapsed().as_micros() as u64;
    if super::stats::on() {
        super::stats::call(name, us);
    }
    let ms = us / 1000;
    if crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        let pid = ctx.shared.borrow().pid;
        eprintln!("[d3d] process {pid:#x} thread {thread}: {name} took {ms} ms");
    }
    Some(if wide { ApiOutcome::wide(value, count) } else { ApiOutcome::new(value as u32, count) })
}

fn export(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    // A pointer whole: a 64-bit program's may be above 4 GiB (#2084).
    let w = |i: usize| a.get(i).copied().unwrap_or(0);
    match name {
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "CreateDXGIFactory2" => {
            let (iid, out) = if name == "CreateDXGIFactory2" { (w(1), w(2)) } else { (w(0), w(1)) };
            if disabled() {
                put_ptr_at(memory, out, 0);
                return DXGI_ERROR_UNSUPPORTED;
            }
            let factory = singleton(ctx, memory, Kind::Factory);
            query_at(ctx, memory, factory, iid, out)
        }
        "DXGIGetDebugInterface1" => {
            put_ptr_at(memory, w(2), 0);
            E_NOINTERFACE
        }
        "D3D11CreateDevice" | "D3D11CreateDeviceAndSwapChain" => {
            // (adapter, driver type, software, flags, levels, level count,
            // SDK version, [swap chain desc, &swap chain,] &device,
            // &level, &context)
            let with_swap_chain = name == "D3D11CreateDeviceAndSwapChain";
            let (device_out, context_out) = if with_swap_chain { (w(9), w(11)) } else { (w(7), w(9)) };
            if disabled() {
                for out in [device_out, context_out] {
                    put_ptr_at(memory, out, 0);
                }
                if with_swap_chain {
                    put_ptr_at(memory, w(8), 0);
                }
                return DXGI_ERROR_UNSUPPORTED;
            }
            // Windows without a GPU driver cannot make a video device
            // (D3D11_CREATE_DEVICE_VIDEO_SUPPORT; measured, #1821).
            if p(3) & CREATE_VIDEO_SUPPORT != 0 {
                for out in [device_out, context_out] {
                    put_ptr_at(memory, out, 0);
                }
                if with_swap_chain {
                    put_ptr_at(memory, w(8), 0);
                }
                return DXGI_ERROR_UNSUPPORTED;
            }
            let adapter = device_adapter_for(ctx, w(0), p(1));
            let (levels, level_count) = (w(4), p(5));
            let level = if levels == 0 || level_count == 0 {
                FEATURE_LEVEL
            } else {
                let read = |memory: &mut dyn GuestMemory, i: u32| crate::win32::GuestMemoryAt::read_u32_at(memory, levels + u64::from(i) * 4).unwrap_or(0);
                match (0..level_count.min(16)).map(|i| read(memory, i)).find(|&l| l <= FEATURE_LEVEL) {
                    Some(level) => level,
                    None => return E_INVALIDARG,
                }
            };
            // The level's out at its whole address (#2028).
            let level_at = a.get(if with_swap_chain { 10 } else { 8 }).copied().unwrap_or(0);
            if level_at != 0 {
                let _ = crate::win32::GuestMemoryAt::write_u32_at(memory, level_at, level);
            }
            if device_out == 0 && context_out == 0 && !with_swap_chain {
                return S_FALSE;
            }
            let (device, context) = create_device_on(ctx, memory, p(3), adapter);
            if with_swap_chain && w(8) != 0 {
                let desc = dxgi::swap_chain_desc_at(memory, w(7));
                let hr = dxgi::create_swap_chain_at(ctx, memory, device, desc, w(8));
                let flags = dxgi::swap_chain_desc_flags_at(memory, w(7));
                let hr = dxgi::with_flags_at(ctx, memory, w(8), flags, hr);
                if hr != S_OK {
                    return hr;
                }
            }
            put_ptr_at(memory, device_out, device);
            if context_out != 0 {
                give_at(ctx, memory, context_out, context);
            }
            S_OK
        }
        _ if com::COMPILER_EXPORTS.contains(&name) => compiler_export(ctx, memory, name, a),
        "DCompositionCreateSurfaceHandle" => composition::create_surface_handle(ctx, memory, w(2)),
        _ if com::DCOMP_EXPORTS.contains(&name) => composition::create_device(ctx, memory, name == "DCompositionCreateDevice", p(0), w(1), w(2)),
        _ => E_NOTIMPL,
    }
}

/// QueryInterface: the object itself, or another side of it; the IID
/// and the out at their whole addresses (#2084).
fn query_at(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, iid_at: u64, out: u64) -> u64 {
    let iid = bytes_at(memory, iid_at, 16);
    let Some(object) = object(ctx, this) else {
        put_ptr_at(memory, out, 0);
        return E_INVALIDARG;
    };
    if out == 0 {
        return E_POINTER;
    }
    let kind = object.kind();
    let is = |g: &str| iid == guid_bytes(g);
    if is(com::IUNKNOWN) || com::interfaces(kind).iter().any(|g| is(g)) {
        give_at(ctx, memory, out, this);
        return S_OK;
    }
    match object {
        Object::Device { dxgi, .. } if [com::IDXGIDEVICE, com::IDXGIDEVICE1, com::IDXGIDEVICE2, com::IDXGIDEVICE3, com::IDXGIOBJECT].iter().any(|g| is(g)) => {
            give_at(ctx, memory, out, dxgi);
            return S_OK;
        }
        // The device's lock for calls from several threads (Firefox turns
        // it on for its compositor and decoder devices, #192): one object
        // per device, kept with it.
        // Its immediate context answers for one too, whose other sides are
        // the context's: Microsoft's documentation has programs ask the
        // context (MPC-HC's video renderer uses it unchecked, #2756).
        Object::Device { .. } | Object::Context { .. } if is(com::ID3D10MULTITHREAD) => {
            let found = ctx.shared.borrow().ext.get::<State>().objects.iter().find(|(_, (o, _))| matches!(o, Object::Multithread { device, .. } if *device == this)).map(|(va, _)| *va);
            let lock = match found {
                Some(lock) => {
                    add_ref(ctx, lock);
                    lock
                }
                None => new_object(ctx, memory, Object::Multithread { device: this, protected: false }),
            };
            put_ptr_at(memory, out, lock);
            return S_OK;
        }
        Object::Multithread { device, .. } => return query_at(ctx, memory, device, iid_at, out),
        // The device's and its immediate context's video sides (#391):
        // Firefox's DCLayerTree turns its video overlay on with them.
        Object::Device { .. } if is(com::ID3D11VIDEODEVICE) || is(com::ID3D11VIDEODEVICE1) => {
            let side = video::side(ctx, memory, this, true);
            put_ptr_at(memory, out, side);
            return S_OK;
        }
        Object::Context { .. } if [com::ID3D11VIDEOCONTEXT, com::ID3D11VIDEOCONTEXT1, com::ID3D11VIDEOCONTEXT2].iter().any(|g| is(g)) => {
            let side = video::side(ctx, memory, this, false);
            put_ptr_at(memory, out, side);
            return S_OK;
        }
        Object::VideoDevice { device } => return query_at(ctx, memory, device, iid_at, out),
        Object::VideoContext { context } => return query_at(ctx, memory, context, iid_at, out),
        Object::DxgiDevice { device } if is(com::ID3D11DEVICE) => {
            give_at(ctx, memory, out, device);
            return S_OK;
        }
        // A buffer's or texture's DXGI side (ANGLE asks its offscreen
        // texture for it, for the share handle): an object of its own,
        // which answers for the resource's other interfaces.
        Object::Resource { .. } if is(com::IDXGIRESOURCE) || is(com::IDXGIRESOURCE1) || is(com::IDXGIOBJECT) || is(com::IDXGIDEVICESUBOBJECT) => {
            add_ref(ctx, this);
            let side = new_object(ctx, memory, Object::DxgiResource { resource: this });
            put_ptr_at(memory, out, side);
            return S_OK;
        }
        // A texture made with D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX has a
        // lock (Firefox's compositor makes its shared textures so and
        // takes the lock without checking, #192).
        Object::Resource { kind, ref desc, .. } if is(com::IDXGIKEYEDMUTEX) && misc_flags(kind, desc) & MISC_SHARED_KEYEDMUTEX != 0 => {
            add_ref(ctx, this);
            let lock = new_object(ctx, memory, Object::KeyedMutex { resource: this });
            put_ptr_at(memory, out, lock);
            return S_OK;
        }
        Object::DxgiResource { resource } | Object::KeyedMutex { resource } => return query_at(ctx, memory, resource, iid_at, out),
        // The factory's media side (Firefox's DCSurfaceVideo asks the
        // adapter's parent for it, #379): an object of its own, which
        // answers for the factory's other interfaces.
        Object::Factory if is(com::IDXGIFACTORYMEDIA) => {
            let media = new_object(ctx, memory, Object::FactoryMedia);
            put_ptr_at(memory, out, media);
            return S_OK;
        }
        Object::FactoryMedia => {
            let factory = singleton(ctx, memory, Kind::Factory);
            return query_at(ctx, memory, factory, iid_at, out);
        }
        _ => {}
    }
    if trace() {
        eprintln!("[d3d] {kind:?}.QueryInterface: no {iid:02x?}");
    }
    put_ptr_at(memory, out, 0);
    E_NOINTERFACE
}

/// OpenSharedResource(1) on `device` of the shared buffer or texture
/// object `resource`: the object itself on the device that made it, and on
/// another device an object of that device's own over the same storage.
/// ANGLE refuses a texture whose GetDevice is not its device (the EGL
/// stream WebRender samples a WebGL frame through: "Texture not created
/// on ANGLE D3D device"), and Firefox's RenderDXGITextureHost drops one
/// as an "obsoleted device"'s, so a WebGL canvas drawn on ANGLE's own
/// device composited black (#218).
fn open_shared(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, resource: u32, iid_at: u64, out: u64) -> u64 {
    let Some(Object::Resource { kind, id, desc }) = object(ctx, resource) else {
        put_ptr_at(memory, out, 0);
        return E_INVALIDARG;
    };
    if owner(ctx, resource) == Some(device) {
        return query_at(ctx, memory, resource, iid_at, out);
    }
    let opened = making(ctx, Some(device), || new_object(ctx, memory, Object::Resource { kind, id, desc }));
    let hr = query_at(ctx, memory, opened, iid_at, out);
    // The program holds what the query gave it, or nothing.
    release(ctx, opened);
    hr
}

fn release(ctx: &ApiContext, this: u32) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    let Some((object, refs)) = state.objects.get_mut(&this) else { return 0 };
    *refs = refs.saturating_sub(1);
    let left = *refs;
    if left == 0 {
        // An animated composition object's animations go with it (#378).
        if matches!(object, Object::DcompVisual(_) | Object::DcompClip(_) | Object::DcompTransform(_) | Object::DcompEffectGroup(_)) {
            state.animated.retain(|(va, _), _| *va != this);
        }
        // Devices, their contexts and the DXGI singletons stay.
        match object {
            // The storage goes with the last object over it (a shared
            // resource opened on another device has one of its own).
            Object::Resource { id, .. } => {
                let id = *id;
                state.objects.remove(&this);
                if !state.objects.values().any(|(o, _)| matches!(o, Object::Resource { id: other, .. } if *other == id)) {
                    state.resources.remove(&id);
                }
            }
            // Once neither the device nor its immediate context is held,
            // what the context has bound is let go.
            Object::Device { context: partner, .. } | Object::Context { device: partner } => {
                let partner = *partner;
                let context = if matches!(object, Object::Context { .. }) { this } else { partner };
                if state.objects.get(&partner).map_or(0, |(_, r)| *r) == 0 {
                    drop(shared);
                    unbind_all(ctx, context);
                }
            }
            // A device's lock stays with its flag: Firefox protects its
            // compositor device, lets the lock go, and later refuses to
            // fill a video texture on a device whose fresh lock says it
            // is unprotected (#391).
            Object::DxgiDevice { .. } | Object::Factory | Object::Adapter(_) | Object::Output | Object::Multithread { .. } => {}
            Object::Blob { data, .. } => {
                let data = *data;
                state.objects.remove(&this);
                if data != 0 {
                    shared.heap.free(data);
                }
            }
            // A reflection takes its parts and their strings with it.
            Object::ShaderReflection(r) => {
                let (parts, owned) = reflection::leftovers(r);
                state.objects.remove(&this);
                for part in &parts {
                    state.objects.remove(part);
                }
                for va in parts.into_iter().chain(owned) {
                    shared.heap.free(va);
                }
            }
            // A view holds its resource (CreateXView took a reference),
            // as do a resource's DXGI side and keyed mutex.
            Object::DxgiResource { resource }
            | Object::KeyedMutex { resource }
            | Object::View { resource, .. }
            | Object::VideoView(video::VideoView { resource, .. }) => {
                let resource = *resource;
                state.objects.remove(&this);
                drop(shared);
                release(ctx, resource);
            }
            Object::DcompVisual(_)
            | Object::DcompTarget { .. }
            | Object::DcompSurface(_)
            | Object::DcompTransform(_)
            | Object::DcompEffectGroup(_) => {
                let held = composition::held(object);
                state.objects.remove(&this);
                drop(shared);
                for va in held {
                    release(ctx, va);
                }
            }
            // A swap chain holds its back buffer and its device.
            Object::SwapChain(chain) => {
                let (buffer, device, waitable) = (chain.buffer, chain.device, chain.waitable);
                state.objects.remove(&this);
                drop(shared);
                dxgi::drop_waitable(ctx, waitable);
                release(ctx, buffer);
                release(ctx, device);
            }
            Object::Duplication(duplication) => {
                let (held, memory) = duplication.leftovers();
                state.objects.remove(&this);
                if let Some(at) = memory {
                    shared.heap.free(at);
                }
                drop(shared);
                for va in held {
                    release(ctx, va);
                }
            }
            _ => {
                state.objects.remove(&this);
            }
        }
    }
    u64::from(left)
}

fn method_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, a: &[u64]) -> u64 {
    let this = a.first().copied().unwrap_or(0) as u32;
    match method {
        // (The IID and the out whole: a 64-bit program's above 4 GiB were
        // read and written at their low halves, and every interface was
        // E_NOINTERFACE, #2028.)
        "QueryInterface" => return query_at(ctx, memory, this, a.get(1).copied().unwrap_or(0), a.get(2).copied().unwrap_or(0)),
        "AddRef" => {
            add_ref(ctx, this);
            return ctx.shared.borrow().ext.get::<State>().objects.get(&this).map_or(0, |(_, r)| u64::from(*r));
        }
        "Release" => return release(ctx, this),
        "SetPrivateData" | "SetPrivateDataInterface" => return S_OK,
        "GetPrivateData" => {
            if a.get(2).copied().unwrap_or(0) != 0 {
                let _ = memory.write_u32_at(a[2], 0);
            }
            return DXGI_ERROR_NOT_FOUND;
        }
        _ => {}
    }
    match kind {
        Kind::Blob => match object(ctx, this) {
            Some(Object::Blob { data, size }) => u64::from(if method == "GetBufferPointer" { data } else { size }),
            _ => 0,
        },
        Kind::DxgiResource => dxgi_resource(ctx, memory, method, this, a),
        Kind::KeyedMutex => keyed_mutex(ctx, memory, method, a),
        Kind::Multithread => multithread(ctx, method, this, a),
        Kind::Factory | Kind::Adapter | Kind::Output | Kind::DxgiDevice | Kind::SwapChain => dxgi(ctx, memory, kind, method, this, a),
        Kind::Duplication => duplication::call(ctx, memory, method, this, a),
        Kind::Device => making(ctx, Some(this), || device(ctx, memory, method, this, a)),
        Kind::Context => context(ctx, memory, method, this, a),
        Kind::DcompDevice
        | Kind::DcompFirstDevice
        | Kind::DcompTarget
        | Kind::DcompVisual
        | Kind::DcompClip
        | Kind::DcompSurface
        | Kind::DcompVirtualSurface
        | Kind::DcompSurfaceFactory
        | Kind::DcompSource
        | Kind::FactoryMedia
        | Kind::DcompTranslate
        | Kind::DcompScale
        | Kind::DcompRotate
        | Kind::DcompSkew
        | Kind::DcompMatrix
        | Kind::DcompTransformGroup
        | Kind::DcompTranslate3D
        | Kind::DcompScale3D
        | Kind::DcompRotate3D
        | Kind::DcompMatrix3D
        | Kind::DcompTransform3DGroup
        | Kind::DcompEffectGroup
        | Kind::DcompAnimation => composition::call(ctx, memory, kind, method, this, a),
        Kind::ShaderReflection | Kind::ReflectionBuffer | Kind::ReflectionVariable | Kind::ReflectionType => {
            reflection::call(ctx, memory, kind, method, this, a)
        }
        Kind::VideoDevice
        | Kind::VideoContext
        | Kind::VideoProcessorEnumerator
        | Kind::VideoProcessor
        | Kind::VideoProcessorInputView
        | Kind::VideoProcessorOutputView => video::call(ctx, memory, kind, method, this, a),
        _ => child(ctx, memory, method, this, a),
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod context1_tests;
