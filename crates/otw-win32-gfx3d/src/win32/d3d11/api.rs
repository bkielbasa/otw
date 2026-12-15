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
use crate::win32::{raster, ApiContext, ApiOutcome, GuestMemory};

mod composition;
mod reflection;
mod video;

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

/// The user-mode driver's version, 10.0.19041.1 as four 16-bit parts (the
/// software adapter's, as Windows 10 2004 reports it).
const DRIVER_VERSION: u64 = (10 << 48) | (19041 << 16) | 1;

/// What a COM object is.
#[derive(Clone, Debug)]
enum Object {
    Factory,
    Adapter,
    Output,
    Device { context: u32, dxgi: u32, flags: u32 },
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
    /// The ID3D10Multithread of `device`, and whether it is protected.
    Multithread { device: u32, protected: bool },
    /// A DirectComposition device, over the Direct3D device `rendering`
    /// (0: none) whose textures its surfaces hand out to draw in.
    DcompDevice { rendering: u32 },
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
            Object::Adapter => Kind::Adapter,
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
    adapter: Option<u32>,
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
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "DXGIGetDebugInterface1" => 3,
        "CreateDXGIFactory2" => 3,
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

fn put_ptr(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    if at != 0 {
        let _ = memory.write_ptr(at, u64::from(value));
    }
}

fn get_ptr(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_ptr(at).unwrap_or(0) as u32
}

/// Hand out an object (with a reference) through `out`.
fn give(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, va: u32) {
    if va != 0 && out != 0 {
        add_ref(ctx, va);
    }
    put_ptr(memory, out, va);
}

fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    let existing = {
        let shared = ctx.shared.borrow();
        match kind {
            Kind::Factory => shared.ext.get::<State>().factory,
            Kind::Adapter => shared.ext.get::<State>().adapter,
            _ => shared.ext.get::<State>().output,
        }
    };
    if let Some(va) = existing {
        return va;
    }
    let object = match kind {
        Kind::Factory => Object::Factory,
        Kind::Adapter => Object::Adapter,
        _ => Object::Output,
    };
    let va = new_object(ctx, memory, object);
    let mut shared = ctx.shared.borrow_mut();
    match kind {
        Kind::Factory => shared.ext.get_mut::<State>().factory = Some(va),
        Kind::Adapter => shared.ext.get_mut::<State>().adapter = Some(va),
        _ => shared.ext.get_mut::<State>().output = Some(va),
    }
    va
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

fn create_device(ctx: &ApiContext, memory: &mut dyn GuestMemory, flags: u32) -> (u32, u32) {
    let device = new_object(ctx, memory, Object::Device { context: 0, dxgi: 0, flags });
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

fn u32_at(memory: &mut dyn GuestMemory, at: u32) -> u32 {
    memory.read_u32(at).unwrap_or(0)
}

fn f32_at(memory: &mut dyn GuestMemory, at: u32) -> f32 {
    f32::from_bits(u32_at(memory, at))
}

fn bytes(memory: &mut dyn GuestMemory, at: u32, size: usize) -> Vec<u8> {
    // Unreadable: zeros for a description, nothing for a program's
    // buffer (its size may be 4 GiB of zeros, #351).
    let fallback = || if size <= 4096 { vec![0; size] } else { Vec::new() };
    if at == 0 {
        return fallback();
    }
    memory.read_bytes(at, size).unwrap_or_else(fallback)
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

fn cstr(memory: &mut dyn GuestMemory, at: u32) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
}

/// D3D11_SUBRESOURCE_DATA entries: (pointer, row pitch, slice pitch);
/// 16 bytes each for a 64-bit program, 12 for a 32-bit one.
fn initial_data(memory: &mut dyn GuestMemory, at: u32, index: u32) -> Option<(u32, u32, u32)> {
    if at == 0 {
        return None;
    }
    let p = ptr(memory);
    let entry = at + index * (p + 8);
    Some((get_ptr(memory, entry), u32_at(memory, entry + p), u32_at(memory, entry + p + 4)))
}

/// Copy rows of a subresource from the program (rows `pitch` apart; of
/// a block-compressed texture, rows of blocks).
fn upload(memory: &mut dyn GuestMemory, texture: &mut Texture, subresource: usize, mip: u32, from: u32, pitch: u32, slice_pitch: u32) {
    let (w, h, d) = texture.mip_elements(mip);
    let row = w as usize * texture.element_size();
    let pitch = if pitch == 0 { row as u32 } else { pitch };
    let slice_pitch = if slice_pitch == 0 { pitch * h } else { slice_pitch };
    let Some(data) = texture.data.get_mut(subresource) else { return };
    for z in 0..d {
        for y in 0..h {
            let at = (z * slice_pitch + y * pitch) as u32;
            if let Some(src) = memory.read_bytes(from + at, row) {
                let to = (z as usize * h as usize + y as usize) * row;
                data[to..to + row].copy_from_slice(&src);
            }
        }
    }
}

fn read_blend(memory: &mut dyn GuestMemory, at: u32) -> (BlendState, Vec<u8>) {
    let desc = bytes(memory, at, 264);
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

fn read_depth_stencil(memory: &mut dyn GuestMemory, at: u32) -> (DepthStencilState, Vec<u8>) {
    let desc = bytes(memory, at, 52);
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

fn read_rasterizer(memory: &mut dyn GuestMemory, at: u32) -> (RasterizerState, Vec<u8>) {
    let desc = bytes(memory, at, 40);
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

fn read_sampler(memory: &mut dyn GuestMemory, at: u32) -> (Sampler, Vec<u8>) {
    let desc = bytes(memory, at, 52);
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
    match name {
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "CreateDXGIFactory2" => {
            let (iid, out) = if name == "CreateDXGIFactory2" { (p(1), p(2)) } else { (p(0), p(1)) };
            if disabled() {
                put_ptr(memory, out, 0);
                return DXGI_ERROR_UNSUPPORTED;
            }
            let factory = singleton(ctx, memory, Kind::Factory);
            query(ctx, memory, factory, iid, out)
        }
        "DXGIGetDebugInterface1" => {
            put_ptr(memory, p(2), 0);
            E_NOINTERFACE
        }
        "D3D11CreateDevice" | "D3D11CreateDeviceAndSwapChain" => {
            // (adapter, driver type, software, flags, levels, level count,
            // SDK version, [swap chain desc, &swap chain,] &device,
            // &level, &context)
            let with_swap_chain = name == "D3D11CreateDeviceAndSwapChain";
            let (device_out, level_out, context_out) = if with_swap_chain { (p(9), p(10), p(11)) } else { (p(7), p(8), p(9)) };
            if disabled() {
                for out in [device_out, context_out] {
                    put_ptr(memory, out, 0);
                }
                if with_swap_chain {
                    put_ptr(memory, p(8), 0);
                }
                return DXGI_ERROR_UNSUPPORTED;
            }
            let (levels, level_count) = (p(4), p(5));
            let level = if levels == 0 || level_count == 0 {
                FEATURE_LEVEL
            } else {
                match (0..level_count.min(16)).map(|i| u32_at(memory, levels + i * 4)).find(|&l| l <= FEATURE_LEVEL) {
                    Some(level) => level,
                    None => return E_INVALIDARG,
                }
            };
            if level_out != 0 {
                let _ = memory.write_u32(level_out, level);
            }
            if device_out == 0 && context_out == 0 && !with_swap_chain {
                return S_FALSE;
            }
            let (device, context) = create_device(ctx, memory, p(3));
            if with_swap_chain && p(8) != 0 {
                let desc = swap_chain_desc(memory, p(7));
                let hr = create_swap_chain(ctx, memory, device, desc, p(8));
                if hr != S_OK {
                    return hr;
                }
            }
            put_ptr(memory, device_out, device);
            if context_out != 0 {
                give(ctx, memory, context_out, context);
            }
            S_OK
        }
        _ if com::COMPILER_EXPORTS.contains(&name) => compiler_export(ctx, memory, name, a),
        "DCompositionCreateSurfaceHandle" => composition::create_surface_handle(ctx, memory, p(2)),
        _ if com::DCOMP_EXPORTS.contains(&name) => composition::create_device(ctx, memory, p(0), p(1), p(2)),
        _ => E_NOTIMPL,
    }
}

// ── d3dcompiler ─────────────────────────────────────────────────────────

/// A new ID3DBlob holding `bytes`.
fn new_blob(ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
    let data = ctx.shared.borrow_mut().heap.alloc((bytes.len() as u32).max(1)).unwrap_or(0);
    if data != 0 {
        let _ = memory.write_bytes(data, bytes);
    }
    new_object(ctx, memory, Object::Blob { data, size: bytes.len() as u32 })
}

/// A message as d3dcompiler's error blobs hold it: text and its zero.
fn message_blob(ctx: &ApiContext, memory: &mut dyn GuestMemory, out: u32, text: &str) {
    if out != 0 {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let blob = new_blob(ctx, memory, &bytes);
        put_ptr(memory, out, blob);
    }
}

/// D3D_SHADER_MACRO pairs up to the one whose name is null.
fn shader_macros(memory: &mut dyn GuestMemory, at: u32) -> Vec<(String, String)> {
    let mut defines = Vec::new();
    let p = ptr(memory);
    let mut entry = at;
    while at != 0 && defines.len() < 1024 {
        let name = get_ptr(memory, entry);
        if name == 0 {
            break;
        }
        let value = get_ptr(memory, entry + p);
        defines.push((cstr(memory, name), if value == 0 { String::new() } else { cstr(memory, value) }));
        entry += 2 * p;
    }
    defines
}

fn compiler_export(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> u64 {
    use crate::win32::d3dcompiler;
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match name {
        // (source, size, source name, defines, include, entry, target,
        // flags1, flags2, [secondary flags, secondary data, its size,]
        // &code, &errors)
        "D3DCompile" | "D3DCompile2" => {
            let (code_out, errors_out) = if name == "D3DCompile" { (p(9), p(10)) } else { (p(12), p(13)) };
            put_ptr(memory, code_out, 0);
            put_ptr(memory, errors_out, 0);
            let source = String::from_utf8_lossy(&bytes(memory, p(0), p(1) as usize)).into_owned();
            let defines = shader_macros(memory, p(3));
            let entry = cstr(memory, p(5));
            let target = cstr(memory, p(6));
            d3dcompiler::dump(&source, &defines, &entry, &target);
            match d3dcompiler::compile(&source, &defines, &entry, &target, p(7)) {
                Ok(code) => {
                    if code_out == 0 {
                        return E_INVALIDARG;
                    }
                    let blob = new_blob(ctx, memory, &code);
                    put_ptr(memory, code_out, blob);
                    S_OK
                }
                Err(message) => {
                    if trace() || d3dcompiler::tracing() {
                        eprintln!("[d3dcompiler] {target} {entry}: {message}");
                    }
                    message_blob(ctx, memory, errors_out, &message);
                    E_FAIL
                }
            }
        }
        // (source, size, source name, defines, include, &text, &errors)
        "D3DPreprocess" => {
            put_ptr(memory, p(5), 0);
            put_ptr(memory, p(6), 0);
            let source = String::from_utf8_lossy(&bytes(memory, p(0), p(1) as usize)).into_owned();
            let defines = shader_macros(memory, p(3));
            match d3dcompiler::preprocess(&source, &defines) {
                Ok(text) => {
                    message_blob(ctx, memory, p(5), &text);
                    S_OK
                }
                Err(message) => {
                    message_blob(ctx, memory, p(6), &message);
                    E_FAIL
                }
            }
        }
        // (code, size, flags, comments, &text)
        "D3DDisassemble" => {
            let code = bytes(memory, p(0), p(1) as usize);
            let comments = if p(3) != 0 { Some(cstr(memory, p(3))) } else { None };
            match d3dcompiler::disassemble(&code, p(2), comments.as_deref()) {
                Ok(text) => {
                    message_blob(ctx, memory, p(4), &text);
                    S_OK
                }
                Err(_) => {
                    put_ptr(memory, p(4), 0);
                    E_FAIL
                }
            }
        }
        // (code, size, iid, &reflection)
        "D3DReflect" => reflection::d3d_reflect(ctx, memory, p(0), p(1), p(2), p(3)),
        "D3DCreateBlob" => {
            // (size, &blob): made in the program's heap and zeroed there,
            // not first as a buffer of its size (#351).
            let size = p(0);
            let data = ctx.shared.borrow_mut().heap.alloc(size.max(1)).unwrap_or(0);
            if data == 0 || memory.fill_bytes(data, 0, size as usize).is_none() {
                if data != 0 {
                    ctx.shared.borrow_mut().heap.free(data);
                }
                put_ptr(memory, p(1), 0);
                return E_OUTOFMEMORY;
            }
            let blob = new_object(ctx, memory, Object::Blob { data, size });
            put_ptr(memory, p(1), blob);
            S_OK
        }
        // (code, size, part, flags, &blob) and (code, size, flags, &blob):
        // the container as it is.
        "D3DGetBlobPart" | "D3DStripShader" => {
            let out = if name == "D3DGetBlobPart" { p(4) } else { p(3) };
            let code = bytes(memory, p(0), p(1) as usize);
            let blob = new_blob(ctx, memory, &code);
            put_ptr(memory, out, blob);
            S_OK
        }
        _ => {
            put_ptr(memory, p(3), 0);
            E_NOTIMPL
        }
    }
}

/// QueryInterface: the object itself, or another side of it.
fn query(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32, iid_at: u32, out: u32) -> u64 {
    let iid = bytes(memory, iid_at, 16);
    let Some(object) = object(ctx, this) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    if out == 0 {
        return E_POINTER;
    }
    let kind = object.kind();
    let is = |g: &str| iid == guid_bytes(g);
    if is(com::IUNKNOWN) || com::interfaces(kind).iter().any(|g| is(g)) {
        give(ctx, memory, out, this);
        return S_OK;
    }
    match object {
        Object::Device { dxgi, .. } if [com::IDXGIDEVICE, com::IDXGIDEVICE1, com::IDXGIDEVICE2, com::IDXGIDEVICE3, com::IDXGIOBJECT].iter().any(|g| is(g)) => {
            give(ctx, memory, out, dxgi);
            return S_OK;
        }
        // The device's lock for calls from several threads (Firefox turns
        // it on for its compositor and decoder devices, #192): one object
        // per device, kept with it.
        Object::Device { .. } if is(com::ID3D10MULTITHREAD) => {
            let found = ctx.shared.borrow().ext.get::<State>().objects.iter().find(|(_, (o, _))| matches!(o, Object::Multithread { device, .. } if *device == this)).map(|(va, _)| *va);
            let lock = match found {
                Some(lock) => {
                    add_ref(ctx, lock);
                    lock
                }
                None => new_object(ctx, memory, Object::Multithread { device: this, protected: false }),
            };
            put_ptr(memory, out, lock);
            return S_OK;
        }
        Object::Multithread { device, .. } => return query(ctx, memory, device, iid_at, out),
        // The device's and its immediate context's video sides (#391):
        // Firefox's DCLayerTree turns its video overlay on with them.
        Object::Device { .. } if is(com::ID3D11VIDEODEVICE) || is(com::ID3D11VIDEODEVICE1) => {
            let side = video::side(ctx, memory, this, true);
            put_ptr(memory, out, side);
            return S_OK;
        }
        Object::Context { .. } if [com::ID3D11VIDEOCONTEXT, com::ID3D11VIDEOCONTEXT1, com::ID3D11VIDEOCONTEXT2].iter().any(|g| is(g)) => {
            let side = video::side(ctx, memory, this, false);
            put_ptr(memory, out, side);
            return S_OK;
        }
        Object::VideoDevice { device } => return query(ctx, memory, device, iid_at, out),
        Object::VideoContext { context } => return query(ctx, memory, context, iid_at, out),
        Object::DxgiDevice { device } if is(com::ID3D11DEVICE) => {
            give(ctx, memory, out, device);
            return S_OK;
        }
        // A buffer's or texture's DXGI side (ANGLE asks its offscreen
        // texture for it, for the share handle): an object of its own,
        // which answers for the resource's other interfaces.
        Object::Resource { .. } if is(com::IDXGIRESOURCE) || is(com::IDXGIRESOURCE1) || is(com::IDXGIOBJECT) || is(com::IDXGIDEVICESUBOBJECT) => {
            add_ref(ctx, this);
            let side = new_object(ctx, memory, Object::DxgiResource { resource: this });
            put_ptr(memory, out, side);
            return S_OK;
        }
        // A texture made with D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX has a
        // lock (Firefox's compositor makes its shared textures so and
        // takes the lock without checking, #192).
        Object::Resource { kind, ref desc, .. } if is(com::IDXGIKEYEDMUTEX) && misc_flags(kind, desc) & MISC_SHARED_KEYEDMUTEX != 0 => {
            add_ref(ctx, this);
            let lock = new_object(ctx, memory, Object::KeyedMutex { resource: this });
            put_ptr(memory, out, lock);
            return S_OK;
        }
        Object::DxgiResource { resource } | Object::KeyedMutex { resource } => return query(ctx, memory, resource, iid_at, out),
        // The factory's media side (Firefox's DCSurfaceVideo asks the
        // adapter's parent for it, #379): an object of its own, which
        // answers for the factory's other interfaces.
        Object::Factory if is(com::IDXGIFACTORYMEDIA) => {
            let media = new_object(ctx, memory, Object::FactoryMedia);
            put_ptr(memory, out, media);
            return S_OK;
        }
        Object::FactoryMedia => {
            let factory = singleton(ctx, memory, Kind::Factory);
            return query(ctx, memory, factory, iid_at, out);
        }
        _ => {}
    }
    if trace() {
        eprintln!("[d3d] {kind:?}.QueryInterface: no {iid:02x?}");
    }
    put_ptr(memory, out, 0);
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
fn open_shared(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, resource: u32, iid_at: u32, out: u32) -> u64 {
    let Some(Object::Resource { kind, id, desc }) = object(ctx, resource) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    if owner(ctx, resource) == Some(device) {
        return query(ctx, memory, resource, iid_at, out);
    }
    let opened = making(ctx, Some(device), || new_object(ctx, memory, Object::Resource { kind, id, desc }));
    let hr = query(ctx, memory, opened, iid_at, out);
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
            Object::DxgiDevice { .. } | Object::Factory | Object::Adapter | Object::Output | Object::Multithread { .. } => {}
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
                let (buffer, device) = (chain.buffer, chain.device);
                state.objects.remove(&this);
                drop(shared);
                release(ctx, buffer);
                release(ctx, device);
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
        "QueryInterface" => return query(ctx, memory, this, a[1] as u32, a[2] as u32),
        "AddRef" => {
            add_ref(ctx, this);
            return ctx.shared.borrow().ext.get::<State>().objects.get(&this).map_or(0, |(_, r)| u64::from(*r));
        }
        "Release" => return release(ctx, this),
        "SetPrivateData" | "SetPrivateDataInterface" => return S_OK,
        "GetPrivateData" => {
            if a.get(2).copied().unwrap_or(0) != 0 {
                let _ = memory.write_u32(a[2] as u32, 0);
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
        Kind::Device => making(ctx, Some(this), || device(ctx, memory, method, this, a)),
        Kind::Context => context(ctx, memory, method, this, a),
        Kind::DcompDevice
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

/// D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX
const MISC_SHARED_KEYEDMUTEX: u32 = 0x100;

/// A buffer's or texture's MiscFlags, from its description as given.
fn misc_flags(kind: Kind, desc: &[u8]) -> u32 {
    let at = match kind {
        Kind::Buffer => 16,
        Kind::Texture1D => 28,
        Kind::Texture2D => 40,
        Kind::Texture3D => 32,
        _ => return 0,
    };
    if desc.len() < at + 4 {
        return 0;
    }
    le32(desc, at)
}

/// IDXGIKeyedMutex's methods. Every device draws at once, on the thread
/// that calls it, and one process's devices share their resources, so the
/// lock is always free: AcquireSync gets it whatever key it is given.
fn keyed_mutex(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match method {
        // (iid, &object): the device, as IDXGIDevice or ID3D11Device.
        "GetDevice" | "GetParent" => {
            let resource = match object(ctx, p(0)) { Some(Object::KeyedMutex { resource }) => resource, _ => 0 };
            let device = owner(ctx, resource);
            match device {
                Some(device) => query(ctx, memory, device, p(1), p(2)),
                None => {
                    put_ptr(memory, p(2), 0);
                    E_NOINTERFACE
                }
            }
        }
        "AcquireSync" | "ReleaseSync" => S_OK,
        _ => E_NOTIMPL,
    }
}

/// ID3D10Multithread's methods. A device's calls run one at a time
/// already (the subsystem takes one call at a time), so Enter and Leave
/// have nothing to do; the flag is kept for what it is asked.
fn multithread(ctx: &ApiContext, method: &str, this: u32, a: &[u64]) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let Some((Object::Multithread { protected, .. }, _)) = shared.ext.get_mut::<State>().objects.get_mut(&this) else { return 0 };
    match method {
        // (BOOL): the flag as it was.
        "SetMultithreadProtected" => {
            let was = *protected;
            *protected = a.get(1).copied().unwrap_or(0) as u32 != 0;
            u64::from(was)
        }
        "GetMultithreadProtected" => u64::from(*protected),
        _ => 0,
    }
}

/// IDXGIResource's methods, on a buffer's or texture's DXGI side.
fn dxgi_resource(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(Object::DxgiResource { resource }) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        // (iid, &object): the device, as IDXGIDevice or ID3D11Device.
        "GetDevice" | "GetParent" => {
            let device = owner(ctx, resource);
            match device {
                Some(device) => query(ctx, memory, device, p(1), p(2)),
                None => {
                    put_ptr(memory, p(2), 0);
                    E_NOINTERFACE
                }
            }
        }
        // There is one process and one device, so the handle that opens
        // the resource elsewhere is the resource's own object.
        "GetSharedHandle" => {
            put_ptr(memory, p(1), resource);
            S_OK
        }
        // DXGI_USAGE_RENDER_TARGET_OUTPUT | DXGI_USAGE_SHADER_INPUT
        "GetUsage" => {
            let _ = memory.write_u32(p(1), 0x30);
            S_OK
        }
        "SetEvictionPriority" => S_OK,
        "GetEvictionPriority" => {
            let _ = memory.write_u32(p(1), 0x5000_0000);
            S_OK
        }
        // (security attributes, access, name, &handle): an NT handle the
        // program closes with CloseHandle; OpenSharedResource1 takes it.
        "CreateSharedHandle" => {
            if p(4) == 0 {
                return E_INVALIDARG;
            }
            let pid = ctx.shared.borrow().pid;
            let handle = crate::win32::kobj::with(|k| k.create(pid, crate::win32::kobj::Object::Event { manual: true, signaled: false }));
            ctx.shared.borrow_mut().ext.get_mut::<State>().nt_shared.insert(handle, resource);
            put_ptr(memory, p(4), handle);
            S_OK
        }
        _ => E_NOTIMPL,
    }
}

/// Methods of device children: resources, views, states, shaders.
fn child(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(object) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        "GetDevice" => {
            // The device that made it.
            let device = owner(ctx, this);
            give(ctx, memory, p(1), device.unwrap_or(0));
            0
        }
        "GetType" => {
            let dimension = match object.kind() {
                Kind::Buffer => 1,
                Kind::Texture1D => 2,
                Kind::Texture2D => 3,
                _ => 4,
            };
            let _ = memory.write_u32(p(1), dimension);
            0
        }
        "SetEvictionPriority" => 0,
        "GetEvictionPriority" => 0,
        "GetResource" => {
            if let Object::View { resource, .. } = object {
                give(ctx, memory, p(1), resource);
            }
            0
        }
        // D3D11_CLASS_INSTANCE_DESC: instance ID and index, type ID,
        // constant buffer, offset, texture, sampler, created.
        "GetDesc" if matches!(object, Object::ClassInstance(_)) => {
            let Object::ClassInstance(i) = &object else { return 0 };
            if p(1) == 0 {
                return 0;
            }
            let fields = [0, i.index, 0, i.data[0], i.data[1], i.data[2], i.data[3], u32::from(i.created)];
            for (k, value) in fields.iter().enumerate() {
                let _ = memory.write_u32(p(1) + 4 * k as u32, *value);
            }
            0
        }
        "GetDesc" => {
            let desc = match &object {
                Object::Resource { desc, .. }
                | Object::View { desc, .. }
                | Object::Blend(_, desc)
                | Object::DepthStencil(_, desc)
                | Object::Rasterizer(_, desc)
                | Object::Sampler(_, desc)
                | Object::Query(desc) => desc.clone(),
                _ => Vec::new(),
            };
            if p(1) != 0 {
                let _ = memory.write_bytes(p(1), &desc);
            }
            0
        }
        "GetDataSize" => match &object {
            Object::Query(desc) => match le32(desc, 0) {
                0 | 2 | 7 | 8 => 4,
                1 | 3 => 8,
                4 => 16,
                5 => 88,
                _ => 16,
            },
            _ => 0,
        },
        // A class instance a shader created with the linkage declares
        // (name, index), or a new one of a class type with its data where
        // the program says.
        "GetClassInstance" | "CreateClassInstance" => {
            let out = p(if method == "GetClassInstance" { 3 } else { 6 });
            let Object::ClassLinkage(shaders) = &object else { return E_INVALIDARG };
            let name = cstr(memory, p(1));
            let instance = if method == "CreateClassInstance" {
                Some(ClassInstance { linkage: this, name: String::new(), index: 0, type_name: name, data: [p(2), p(3), p(4), p(5)], created: true })
            } else {
                shaders.iter().find_map(|shader| {
                    let c = &shader.classes;
                    let declared = c.instances.iter().find(|i| i.name == name)?;
                    let type_name = c.types.get(declared.type_id as usize).map(|t| t.0.clone()).unwrap_or_default();
                    Some(ClassInstance { linkage: this, name: name.clone(), index: p(2), type_name, data: declared.data, created: false })
                })
            };
            match instance {
                Some(instance) => {
                    let va = new_object(ctx, memory, Object::ClassInstance(instance));
                    put_ptr(memory, out, va);
                    S_OK
                }
                None => {
                    put_ptr(memory, out, 0);
                    E_INVALIDARG
                }
            }
        }
        "GetClassLinkage" => {
            if let Object::ClassInstance(instance) = &object {
                give(ctx, memory, p(1), instance.linkage);
            }
            0
        }
        // The name into a buffer of *length (a SIZE_T) bytes (none: the
        // length needed).
        "GetInstanceName" | "GetTypeName" => {
            let Object::ClassInstance(instance) = &object else { return 0 };
            if p(2) == 0 {
                return 0;
            }
            let name = if method == "GetTypeName" { &instance.type_name } else { &instance.name };
            let mut bytes = name.as_bytes().to_vec();
            bytes.push(0);
            if p(1) != 0 {
                let room = get_ptr(memory, p(2)) as usize;
                if room > 0 {
                    let n = bytes.len().min(room);
                    let mut shown = bytes[..n].to_vec();
                    shown[n - 1] = 0;
                    let _ = memory.write_bytes(p(1), &shown);
                }
            }
            put_ptr(memory, p(2), bytes.len() as u32);
            0
        }
        _ => {
            if trace() {
                eprintln!("[d3d] {method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

// ── The device ──────────────────────────────────────────────────────────

/// D3D11_FORMAT_SUPPORT bits OTW gives a format.
fn format_support(format: u32) -> u32 {
    // The YUV formats: 2D textures the CPU fills and the video processor
    // reads and writes (#391); no decoder writes them, no shader samples
    // them.
    if super::video::is_yuv(format) {
        return 0x20 | 0x20000 | 0x1000_0000 | 0x2000_0000;
    }
    if !format::is_known(format) {
        return 0;
    }
    if bc::is_compressed(format) {
        // TEXTURE2D, 3D, CUBE, SHADER_LOAD, SHADER_SAMPLE, MIP,
        // CPU_LOCKABLE: sampled, never rendered to.
        return 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000 | 0x20000;
    }
    let depth = matches!(format, format::D32_FLOAT | format::D24_UNORM_S8_UINT | format::D16_UNORM);
    if depth {
        return 0x20 | 0x10000; // TEXTURE2D, DEPTH_STENCIL
    }
    let mut bits = 0x1 | 0x2 | 0x10 | 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x1000 | 0x2000 | 0x4000 | 0x20000;
    if !format::is_integer(format) {
        bits |= 0x8000 | 0x400; // BLENDABLE, SAMPLE_COMPARISON
    }
    if matches!(format, format::R16_UINT | format::R32_UINT) {
        bits |= 0x4; // IA_INDEX_BUFFER
    }
    if matches!(format, format::R8G8B8A8_UNORM | format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM_SRGB | format::B8G8R8A8_UNORM_SRGB | format::R10G10B10A2_UNORM | format::R16G16B16A16_FLOAT) {
        bits |= 0x80000; // DISPLAY
    }
    if super::video::supported(format) {
        bits |= 0x1000_0000 | 0x2000_0000; // VIDEO_PROCESSOR_OUTPUT, _INPUT
    }
    bits
}

fn create_texture(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, desc_at: u32, init: u32, out: u32) -> u64 {
    // TEXTURE1D_DESC 28 bytes, TEXTURE2D_DESC 44, TEXTURE3D_DESC 36.
    let size = match kind {
        Kind::Texture1D => 28,
        Kind::Texture2D => 44,
        _ => 36,
    };
    let mut desc = bytes(memory, desc_at, size);
    let (width, height, depth, mips, array, format, rest) = match kind {
        Kind::Texture1D => (le32(&desc, 0), 1, 1, le32(&desc, 4), le32(&desc, 8), le32(&desc, 12), 16),
        Kind::Texture2D => (le32(&desc, 0), le32(&desc, 4), 1, le32(&desc, 8), le32(&desc, 12), le32(&desc, 16), 28),
        _ => (le32(&desc, 0), le32(&desc, 4), le32(&desc, 8), le32(&desc, 12), 1, le32(&desc, 16), 20),
    };
    // (3D textures are 2048 a side in D3D11.)
    let largest = if kind == Kind::Texture3D { 2048 } else { 16384 };
    // The YUV formats are 2D, one level, with even sides (#391).
    let yuv = super::video::is_yuv(format);
    let yuv_ok = !yuv || (kind == Kind::Texture2D && super::video::fits(format, width, height));
    let mips = if yuv { 1 } else { mips };
    if !(format::is_known(format) || yuv) || !yuv_ok || width == 0 || width > largest || height > largest || depth > 2048 || array > 2048 {
        if trace() {
            eprintln!("[d3d] Create{kind:?}: format {format}, {width}x{height}x{depth} [{array}]: refused");
        }
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    }
    if Texture::bytes_of(format, width, height, depth, array, mips) > pipeline::TEXTURE_LARGEST {
        put_ptr(memory, out, 0);
        return E_OUTOFMEMORY;
    }
    if out == 0 {
        return S_FALSE;
    }
    let mut texture = Texture::new(format, width, height, depth, array, mips);
    // The description handed back has the mip count filled in.
    let mips_at = match kind {
        Kind::Texture1D => 4,
        Kind::Texture2D => 8,
        _ => 12,
    };
    desc[mips_at..mips_at + 4].copy_from_slice(&texture.mips.to_le_bytes());
    if init != 0 {
        for slice in 0..texture.array {
            for mip in 0..texture.mips {
                let index = texture.subresource(mip, slice);
                if let Some((from, pitch, slice_pitch)) = initial_data(memory, init, index as u32) {
                    if from != 0 {
                        upload(memory, &mut texture, index, mip, from, pitch, slice_pitch);
                    }
                }
            }
        }
    }
    let samples = if kind == Kind::Texture2D { le32(&desc, 20).max(1) } else { 1 };
    let resource = Resource {
        data: Data::Texture(texture),
        dimension: match kind {
            Kind::Texture1D => 2,
            Kind::Texture2D => 3,
            _ => 4,
        },
        usage: le32(&desc, rest),
        bind: le32(&desc, rest + 4),
        cpu_access: le32(&desc, rest + 8),
        misc: le32(&desc, rest + 12),
        stride: 0,
        samples,
        filled: 0,
        counter: 0,
    };
    let id = new_resource(ctx, resource);
    let va = new_object(ctx, memory, Object::Resource { kind, id, desc });
    put_ptr(memory, out, va);
    S_OK
}

/// A view description, or the whole resource's.
/// A view description's size, as GetDesc writes it back: Format,
/// ViewDimension (a DSV's Flags) and the largest member of the union
/// after them. An RTV's and a UAV's are 20 bytes; writing 24 overran
/// ANGLE's D3D11_RENDER_TARGET_VIEW_DESC on the stack, and its stack
/// cookie check ended Firefox (#192).
fn view_desc_size(kind: Kind) -> usize {
    match kind {
        // Flags and a three-UINT union (Texture2DArray).
        Kind::DepthStencilView => 24,
        // A four-UINT union (TextureCubeArray).
        Kind::ShaderResourceView => 24,
        // A three-UINT union (Texture2DArray, Texture3D, Buffer).
        _ => 20,
    }
}

fn create_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, resource_va: u32, desc_at: u32, out: u32) -> u64 {
    let Some(Object::Resource { id, kind: resource_kind, .. }) = object(ctx, resource_va) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    let (texture_format, array, mips, buffer_len) = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Texture(t)) => (t.format, t.array, t.mips, 0),
            Some(Data::Buffer(b)) => (0, 1, 1, b.len() as u32),
            None => return E_INVALIDARG,
        }
    };
    let size = view_desc_size(kind);
    let mut desc = bytes(memory, desc_at, size);
    let mut view = View { resource: id, ..View::default() };
    if desc_at == 0 {
        // The whole resource, in its own format.
        let dimension = match (kind, resource_kind) {
            (_, Kind::Buffer) => 1,
            (Kind::ShaderResourceView, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (Kind::ShaderResourceView, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            (Kind::ShaderResourceView, _) => 8,
            // DSV's numbering has no buffer (1D is 1); RTV's and UAV's
            // follow SRV's.
            (Kind::DepthStencilView, Kind::Texture1D) => if array > 1 { 2 } else { 1 },
            (Kind::DepthStencilView, _) => if array > 1 { 4 } else { 3 },
            (_, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (_, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            _ => 8,
        };
        view = View { resource: id, format: texture_format, dimension, first_mip: 0, mips: if kind == Kind::ShaderResourceView { mips } else { 1 }, first_slice: 0, slices: array, ..view };
        desc[0..4].copy_from_slice(&texture_format.to_le_bytes());
        desc[4..8].copy_from_slice(&dimension.to_le_bytes());
    } else {
        view.format = le32(&desc, 0);
        view.dimension = le32(&desc, 4);
        // The union after Format, ViewDimension (and a DSV's Flags).
        let u = if kind == Kind::DepthStencilView {
            view.flags = le32(&desc, 8);
            12
        } else {
            8
        };
        let field = |i: usize| le32(&desc, u + i * 4);
        match (kind, view.dimension) {
            (Kind::ShaderResourceView, 1) => {
                view.first_element = field(0);
                view.elements = field(1);
            }
            (Kind::ShaderResourceView, 11) => {
                // BUFFEREX: first element, count, flags (1 raw).
                view.first_element = field(0);
                view.elements = field(1);
                view.flags = field(2);
                view.dimension = 1;
            }
            (Kind::ShaderResourceView, 2 | 4 | 8 | 9) => {
                view.first_mip = field(0);
                view.mips = field(1);
                view.slices = 1;
            }
            (Kind::ShaderResourceView, 3 | 5 | 10) => {
                view.first_mip = field(0);
                view.mips = field(1);
                view.first_slice = field(2);
                view.slices = field(3);
                if view.dimension == 10 {
                    view.first_slice = field(2) * 6;
                    view.slices = field(3) * 6;
                }
            }
            (Kind::ShaderResourceView, 6) => view.slices = 1,
            (Kind::ShaderResourceView, 7) => {
                view.first_slice = field(0);
                view.slices = field(1);
            }
            // RTV/DSV/UAV: 1 buffer (RTV), Texture1D, 1D array, 2D, 2D
            // array, 2DMS, 2DMS array, 3D.
            (_, d) => {
                let (texture1d, texture1d_array, texture2d, texture2d_array, ms, ms_array, texture3d) = match kind {
                    Kind::DepthStencilView => (1, 2, 3, 4, 5, 6, 99),
                    Kind::UnorderedAccessView => (2, 3, 4, 5, 98, 97, 8),
                    _ => (2, 3, 4, 5, 6, 7, 8),
                };
                if d == texture1d || d == texture2d {
                    view.first_mip = field(0);
                    view.slices = 1;
                } else if d == texture1d_array || d == texture2d_array {
                    view.first_mip = field(0);
                    view.first_slice = field(1);
                    view.slices = field(2);
                } else if d == ms {
                    view.slices = 1;
                } else if d == ms_array {
                    view.first_slice = field(0);
                    view.slices = field(1);
                } else if d == texture3d {
                    view.first_mip = field(0);
                    // A UAV's first W slice and count.
                    view.first_slice = if kind == Kind::UnorderedAccessView { field(1) } else { 0 };
                    view.slices = 1;
                } else {
                    view.first_element = field(0);
                    view.elements = field(1);
                    // A buffer UAV's flags: 1 raw, 2 append, 4 counter.
                    if kind == Kind::UnorderedAccessView {
                        view.flags = field(2);
                    }
                }
                view.mips = 1;
            }
        }
        if view.format == 0 {
            view.format = texture_format;
        }
    }
    // Dimensions in the pipeline's numbering (SRV's): RTV/DSV texture 2D
    // views sample like SRV TEXTURE2D; a UAV keeps its kind (buffer, 1D,
    // 1D array, 2D, 2D array, 3D).
    if kind == Kind::UnorderedAccessView {
        view.dimension = match (desc_at, view.dimension, resource_kind) {
            (0, _, Kind::Buffer) => 1,
            (0, _, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (0, _, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            (0, _, _) => 8,
            (_, 1, _) => 1,
            (_, 2, _) => 2,
            (_, 3, _) => 3,
            (_, 5, _) => 5,
            (_, 8, _) => 8,
            _ => 4,
        };
        if view.dimension == 1 && view.elements == 0 {
            // The whole buffer, in elements of its stride or format.
            let stride = {
                let shared = ctx.shared.borrow();
                shared.ext.get::<State>().resources.get(&id).map_or(0, |r| r.stride)
            };
            let size = if stride != 0 { stride } else { format::size(view.format).unwrap_or(4) };
            view.elements = buffer_len / size.max(1);
        }
    } else if kind != Kind::ShaderResourceView {
        view.dimension = 4;
    }
    if out == 0 {
        return S_FALSE;
    }
    add_ref(ctx, resource_va);
    let va = new_object(ctx, memory, Object::View { kind, view, resource: resource_va, desc });
    put_ptr(memory, out, va);
    S_OK
}

fn create_shader(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, code: u32, length: u32, linkage: u32, out: u32) -> u64 {
    create_shader_with(ctx, memory, kind, code, length, linkage, out, None)
}

/// A shader object; a shader created with a class linkage is added to it
/// (for GetClassInstance).
#[allow(clippy::too_many_arguments)]
fn create_shader_with(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    kind: Kind,
    code: u32,
    length: u32,
    linkage: u32,
    out: u32,
    stream_output: Option<Arc<StreamOutput>>,
) -> u64 {
    // Stream output without a geometry shader: the vertex shader's
    // outputs are written as they are.
    let shader = if code == 0 && stream_output.is_some() {
        None
    } else {
        let bytecode = bytes(memory, code, length.min(16 << 20) as usize);
        match Shader::parse(&bytecode) {
            Ok(shader) => Some(Arc::new(shader)),
            Err(error) => {
                eprintln!("[d3d] Create{kind:?}: {error}");
                put_ptr(memory, out, 0);
                return E_INVALIDARG;
            }
        }
    };
    if out == 0 {
        return S_FALSE;
    }
    if let (Some(s), Some((Object::ClassLinkage(shaders), _))) = (&shader, ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&linkage)) {
        shaders.push(s.clone());
    }
    let va = new_object(ctx, memory, Object::Shader(kind, shader, stream_output));
    put_ptr(memory, out, va);
    S_OK
}

/// A stream output declaration (D3D11_SO_DECLARATION_ENTRY: the stream,
/// the semantic's name (a pointer), its index, then the first component,
/// the count and the buffer as bytes), the buffers' strides and the
/// rasterized stream.
fn read_stream_output(memory: &mut dyn GuestMemory, entries: u32, count: u32, strides: u32, stride_count: u32, rasterized: u32) -> StreamOutput {
    let size = ptr(memory);
    let entry_size = 8 + 2 * size;
    let mut so = StreamOutput { rasterized, ..StreamOutput::default() };
    for i in 0..count.min(64) {
        let at = entries + i * entry_size;
        let name_at = get_ptr(memory, at + size);
        let name = (name_at != 0).then(|| cstr(memory, name_at)).filter(|n| !n.eq_ignore_ascii_case("$SKIP") && !n.starts_with('$'));
        let packed = bytes(memory, at + 2 * size + 4, 3);
        so.entries.push(SoEntry {
            stream: u32_at(memory, at),
            name,
            index: u32_at(memory, at + 2 * size),
            start: u32::from(packed[0]),
            count: u32::from(packed[1]),
            slot: u32::from(packed[2]),
        });
    }
    for i in 0..stride_count.min(4) {
        so.strides[i as usize] = u32_at(memory, strides + 4 * i);
    }
    so
}

fn device(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match method {
        "CreateBuffer" => {
            // D3D11_BUFFER_DESC: size, usage, bind, CPU access, misc, stride.
            let desc = bytes(memory, p(1), 24);
            let size = le32(&desc, 0);
            if size == 0 || size > 1 << 30 {
                put_ptr(memory, p(3), 0);
                return E_INVALIDARG;
            }
            // (As a texture: no more than OTW's heap can give, #351.)
            if u64::from(size) > pipeline::TEXTURE_LARGEST {
                put_ptr(memory, p(3), 0);
                return E_OUTOFMEMORY;
            }
            if p(3) == 0 {
                return S_FALSE;
            }
            let mut data = vec![0u8; size as usize];
            if let Some((from, _, _)) = initial_data(memory, p(2), 0) {
                if let Some(initial) = memory.read_bytes(from, size as usize) {
                    data.copy_from_slice(&initial);
                }
            }
            let resource = Resource {
                data: Data::Buffer(data),
                dimension: 1,
                usage: le32(&desc, 4),
                bind: le32(&desc, 8),
                cpu_access: le32(&desc, 12),
                misc: le32(&desc, 16),
                stride: le32(&desc, 20),
                samples: 1,
                filled: 0,
                counter: 0,
            };
            let id = new_resource(ctx, resource);
            let va = new_object(ctx, memory, Object::Resource { kind: Kind::Buffer, id, desc });
            put_ptr(memory, p(3), va);
            S_OK
        }
        "CreateTexture1D" => create_texture(ctx, memory, Kind::Texture1D, p(1), p(2), p(3)),
        "CreateTexture2D" => create_texture(ctx, memory, Kind::Texture2D, p(1), p(2), p(3)),
        "CreateTexture3D" => create_texture(ctx, memory, Kind::Texture3D, p(1), p(2), p(3)),
        "CreateShaderResourceView" => create_view(ctx, memory, Kind::ShaderResourceView, p(1), p(2), p(3)),
        "CreateRenderTargetView" => create_view(ctx, memory, Kind::RenderTargetView, p(1), p(2), p(3)),
        "CreateDepthStencilView" => create_view(ctx, memory, Kind::DepthStencilView, p(1), p(2), p(3)),
        "CreateUnorderedAccessView" => create_view(ctx, memory, Kind::UnorderedAccessView, p(1), p(2), p(3)),
        "CreateInputLayout" => {
            // (descs, count, VS bytecode, length, &layout);
            // D3D11_INPUT_ELEMENT_DESC is the semantic's name (a pointer)
            // and six UINTs: 32 bytes for a 64-bit program, 28 for a
            // 32-bit one.
            let (descs, count, out) = (p(1), p(2), p(5));
            let mut elements: Vec<InputElement> = Vec::new();
            let mut next_offset: HashMap<u32, u32> = HashMap::new();
            let size = ptr(memory);
            for i in 0..count.min(32) {
                let at = descs + i * (size + 24);
                let name_at = get_ptr(memory, at);
                let name = cstr(memory, name_at);
                let field = |memory: &mut dyn GuestMemory, n: u32| u32_at(memory, at + size + 4 * n);
                let (index, format, slot, offset, class, step) =
                    (field(memory, 0), field(memory, 1), field(memory, 2), field(memory, 3), field(memory, 4), field(memory, 5));
                let offset = if offset == u32::MAX { next_offset.get(&slot).copied().unwrap_or(0) } else { offset };
                next_offset.insert(slot, offset + format::size(format).unwrap_or(4));
                elements.push(InputElement { name, index, format, slot, offset, per_instance: class == 1, step_rate: step });
            }
            if out == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, Object::InputLayout(Arc::new(elements)));
            put_ptr(memory, out, va);
            S_OK
        }
        "CreateVertexShader" => create_shader(ctx, memory, Kind::VertexShader, p(1), p(2), p(3), p(4)),
        "CreatePixelShader" => create_shader(ctx, memory, Kind::PixelShader, p(1), p(2), p(3), p(4)),
        "CreateGeometryShader" => create_shader(ctx, memory, Kind::GeometryShader, p(1), p(2), p(3), p(4)),
        "CreateGeometryShaderWithStreamOutput" => {
            // (bytecode, length, declaration, entries, strides, count,
            // rasterized stream, class linkage, &shader)
            let so = read_stream_output(memory, p(3), p(4), p(5), p(6), p(7));
            create_shader_with(ctx, memory, Kind::GeometryShader, p(1), p(2), p(8), p(9), Some(Arc::new(so)))
        }
        "CreateHullShader" => create_shader(ctx, memory, Kind::HullShader, p(1), p(2), p(3), p(4)),
        "CreateDomainShader" => create_shader(ctx, memory, Kind::DomainShader, p(1), p(2), p(3), p(4)),
        "CreateComputeShader" => create_shader(ctx, memory, Kind::ComputeShader, p(1), p(2), p(3), p(4)),
        "CreateClassLinkage" => {
            let va = new_object(ctx, memory, Object::ClassLinkage(Vec::new()));
            put_ptr(memory, p(1), va);
            S_OK
        }
        "CreateBlendState" | "CreateDepthStencilState" | "CreateRasterizerState" | "CreateSamplerState" => {
            if p(1) == 0 {
                return E_INVALIDARG;
            }
            let object = match method {
                "CreateBlendState" => {
                    let (s, d) = read_blend(memory, p(1));
                    Object::Blend(s, d)
                }
                "CreateDepthStencilState" => {
                    let (s, d) = read_depth_stencil(memory, p(1));
                    Object::DepthStencil(s, d)
                }
                "CreateRasterizerState" => {
                    let (s, d) = read_rasterizer(memory, p(1));
                    Object::Rasterizer(s, d)
                }
                _ => {
                    let (s, d) = read_sampler(memory, p(1));
                    Object::Sampler(s, d)
                }
            };
            if p(2) == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, object);
            put_ptr(memory, p(2), va);
            S_OK
        }
        "CreateQuery" | "CreatePredicate" => {
            let desc = bytes(memory, p(1), 8);
            if p(2) == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, Object::Query(desc));
            put_ptr(memory, p(2), va);
            S_OK
        }
        // (handle, iid, &resource): a handle from GetSharedHandle is the
        // resource's object.
        "OpenSharedResource" if matches!(object(ctx, p(1)), Some(Object::Resource { .. })) => open_shared(ctx, memory, this, p(1), p(2), p(3)),
        // (NT handle, iid, &resource): a handle from CreateSharedHandle
        // names the resource's object (Firefox's texture sharing check
        // opens its test texture so, #192).
        "OpenSharedResource1" => {
            let resource = ctx.shared.borrow().ext.get::<State>().nt_shared.get(&p(1)).copied();
            match resource {
                Some(resource) if object(ctx, resource).is_some() => open_shared(ctx, memory, this, resource, p(2), p(3)),
                _ => {
                    put_ptr(memory, p(3), 0);
                    E_INVALIDARG
                }
            }
        }
        // ID3D11DeviceContext1 and the newer states are not there.
        "GetImmediateContext1" => {
            put_ptr(memory, p(1), 0);
            S_OK
        }
        "CreateDeferredContext1" | "CreateBlendState1" | "CreateRasterizerState1" => {
            put_ptr(memory, p(2), 0);
            E_NOTIMPL
        }
        "CreateDeviceContextState" | "OpenSharedResourceByName" => {
            put_ptr(memory, p(if method == "OpenSharedResourceByName" { 4 } else { 6 }), 0);
            E_NOTIMPL
        }
        "CreateCounter" | "CreateDeferredContext" | "OpenSharedResource" => {
            let out = match method {
                "CreateCounter" | "CreateDeferredContext" => p(2),
                _ => p(3),
            };
            put_ptr(memory, out, 0);
            if method == "CreateDeferredContext" { DXGI_ERROR_INVALID_CALL } else { E_INVALIDARG }
        }
        "CheckFormatSupport" => {
            let support = format_support(p(1));
            let _ = memory.write_u32(p(2), support);
            if support == 0 { E_FAIL } else { S_OK }
        }
        "CheckMultisampleQualityLevels" => {
            let levels = u32::from(p(2) == 1 && format::is_known(p(1)));
            let _ = memory.write_u32(p(3), levels);
            S_OK
        }
        "CheckCounterInfo" => {
            let _ = memory.write_bytes(p(1), &[0; 12]);
            S_OK
        }
        "CheckCounter" => E_INVALIDARG,
        "CheckFeatureSupport" => {
            // (feature, data, size): every optional feature off.
            let (feature, data, size) = (p(1), p(2), p(3));
            if data == 0 || size > 4096 {
                return E_INVALIDARG;
            }
            let mut out = vec![0u8; size as usize];
            if feature == 2 {
                // D3D11_FEATURE_FORMAT_SUPPORT: { format, support }
                let format = u32_at(memory, data);
                out[0..4].copy_from_slice(&format.to_le_bytes());
                if size >= 8 {
                    out[4..8].copy_from_slice(&format_support(format).to_le_bytes());
                }
            }
            let _ = memory.write_bytes(data, &out);
            S_OK
        }
        "GetFeatureLevel" => u64::from(FEATURE_LEVEL),
        "GetCreationFlags" => match object(ctx, this) {
            Some(Object::Device { flags, .. }) => u64::from(flags),
            _ => 0,
        },
        "GetDeviceRemovedReason" | "SetExceptionMode" => S_OK,
        "GetExceptionMode" => 0,
        "GetImmediateContext" => {
            let context = context_of(ctx, this);
            give(ctx, memory, p(1), context);
            0
        }
        _ => {
            if trace() {
                eprintln!("[d3d] Device.{method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

// ── The context ─────────────────────────────────────────────────────────

fn with_pipeline<R>(ctx: &ApiContext, context: u32, f: impl FnOnce(&mut Pipeline) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().pipelines.get_mut(&context).map(f)
}

/// Bind `va` in a slot of the context. As in Direct3D 11, the context
/// holds a reference on what is bound (a program may Release its own
/// pointer right after binding and Get the object back later) and lets
/// go of what the slot held before.
fn remember(ctx: &ApiContext, context: u32, slot: &'static str, index: u32, va: u32) {
    let old = {
        let mut shared = ctx.shared.borrow_mut();
        let bound = shared.ext.get_mut::<State>().bound.entry(context).or_default();
        if va == 0 {
            bound.objects.remove(&(slot, index))
        } else {
            bound.objects.insert((slot, index), va)
        }
    };
    rebind(ctx, old.into_iter(), (va != 0).then_some(va).into_iter());
}

/// The references of a binding change: the new objects gain one before
/// the old ones lose theirs (an object bound again in its own slot stays).
fn rebind(ctx: &ApiContext, old: impl Iterator<Item = u32>, new: impl Iterator<Item = u32>) {
    for va in new.filter(|&va| va != 0) {
        add_ref(ctx, va);
    }
    for va in old.filter(|&va| va != 0) {
        release(ctx, va);
    }
}

/// Everything the context has bound is unbound (ClearState, the device
/// going away): its references released.
fn unbind_all(ctx: &ApiContext, context: u32) {
    let objects = ctx.shared.borrow_mut().ext.get_mut::<State>().bound.remove(&context).map(|b| b.objects).unwrap_or_default();
    let instances: Vec<u32> = with_pipeline(ctx, context, |pl| {
        [&mut pl.vs, &mut pl.hs, &mut pl.ds, &mut pl.gs, &mut pl.ps, &mut pl.cs].into_iter().flat_map(|s| std::mem::take(&mut s.instances)).collect()
    })
    .unwrap_or_default();
    rebind(ctx, objects.into_values().chain(instances), std::iter::empty());
}

fn recalled(ctx: &ApiContext, context: u32, slot: &'static str, index: u32) -> u32 {
    ctx.shared.borrow().ext.get::<State>().bound.get(&context).and_then(|b| b.objects.get(&(slot, index)).copied()).unwrap_or(0)
}

/// Pointers in an array (ppViews...).
fn pointers(memory: &mut dyn GuestMemory, at: u32, count: u32) -> Vec<u32> {
    let size = ptr(memory);
    (0..count.min(128)).map(|i| if at == 0 { 0 } else { get_ptr(memory, at + i * size) }).collect()
}

fn view_of(ctx: &ApiContext, va: u32) -> Option<View> {
    match object(ctx, va)? {
        Object::View { view, .. } => Some(view),
        _ => None,
    }
}

/// The Get* methods: what was set, with references.
fn get_bound(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, slot: &'static str, start: u32, count: u32, out: u32) {
    let size = ptr(memory);
    for i in 0..count.min(128) {
        let va = recalled(ctx, context, slot, start + i);
        give(ctx, memory, out + i * size, va);
    }
}

fn set_stage(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, method: &str, a: &[u64]) {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let stage_name = &method[..2];
    let what = &method[5..];
    // The vertex, geometry and pixel stages draw; the others are
    // remembered.
    let (start, count, at) = (p(1), p(2), p(3));
    // Past a stage's 128 slots the call is ignored, as D3D11 does: the
    // slots were made up to the program's StartSlot (#351).
    if start.checked_add(count).is_none_or(|end| end > SLOTS) {
        return;
    }
    let slot = bound_slot(method);
    let items = pointers(memory, at, count);
    for (i, &va) in items.iter().enumerate() {
        remember(ctx, context, slot, start + i as u32, va);
    }
    let resolved: Vec<Option<(Option<ConstantBuffer>, Option<View>, Option<Sampler>)>> = items
        .iter()
        .map(|&va| {
            let object = object(ctx, va)?;
            Some(match object {
                Object::Resource { id, .. } => (Some(ConstantBuffer { resource: id, first: 0 }), None, None),
                Object::View { view, .. } => (None, Some(view), None),
                Object::Sampler(s, _) => (None, None, Some(s)),
                _ => (None, None, None),
            })
        })
        .collect();
    with_pipeline(ctx, context, |pl| {
        let stage = stage_mut(pl, stage_name);
        for (i, item) in resolved.into_iter().enumerate() {
            let index = start as usize + i;
            let (cb, view, sampler) = item.unwrap_or((None, None, None));
            match what {
                "ConstantBuffers" => {
                    if let Some(slot) = stage.constants.get_mut(index) {
                        *slot = cb;
                    }
                }
                "ShaderResources" => {
                    if stage.resources.len() <= index {
                        stage.resources.resize(index + 1, None);
                    }
                    stage.resources[index] = view;
                }
                "Samplers" => {
                    if let Some(slot) = stage.samplers.get_mut(index) {
                        *slot = sampler;
                    }
                }
                _ => {}
            }
        }
    });
}

/// Where the Get* methods find what a Set* method bound: the method's
/// stage and what it binds ("VSSetSamplers" and "VSGetSamplers":
/// "VSSamplers").
fn bound_slot(method: &str) -> &'static str {
    const SLOTS: [&str; 18] = [
        "VSConstantBuffers", "VSShaderResources", "VSSamplers", "HSConstantBuffers", "HSShaderResources", "HSSamplers",
        "DSConstantBuffers", "DSShaderResources", "DSSamplers", "GSConstantBuffers", "GSShaderResources", "GSSamplers",
        "PSConstantBuffers", "PSShaderResources", "PSSamplers", "CSConstantBuffers", "CSShaderResources", "CSSamplers",
    ];
    let (stage, what) = (method.get(..2).unwrap_or(""), method.get(5..).unwrap_or(""));
    SLOTS.iter().copied().find(|s| s.starts_with(stage) && &s[2..] == what).unwrap_or("CSSamplers")
}

/// A pipeline stage by its two letters.
fn stage_mut<'a>(pipeline: &'a mut Pipeline, stage: &str) -> &'a mut pipeline::Stage {
    match stage {
        "VS" => &mut pipeline.vs,
        "HS" => &mut pipeline.hs,
        "DS" => &mut pipeline.ds,
        "GS" => &mut pipeline.gs,
        "PS" => &mut pipeline.ps,
        _ => &mut pipeline.cs,
    }
}

/// UAVs bound from `start` (CSSetUnorderedAccessViews, the pixel stage's
/// of OMSetRenderTargetsAndUnorderedAccessViews), their counters set
/// from `counts` (-1: kept) for append and counter UAVs.
#[allow(clippy::too_many_arguments)]
fn set_uavs(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, slot: &'static str, start: u32, count: u32, at: u32, counts: u32) -> Vec<(usize, Option<View>)> {
    if start.checked_add(count.min(UAV_SLOTS)).is_none_or(|end| end > UAV_SLOTS) {
        return Vec::new();
    }
    let items = pointers(memory, at, count.min(UAV_SLOTS));
    let mut views = Vec::new();
    for (i, &va) in items.iter().enumerate() {
        let index = start + i as u32;
        remember(ctx, context, slot, index, va);
        let view = view_of(ctx, va);
        if let Some(view) = view {
            let initial = if counts != 0 { u32_at(memory, counts + 4 * i as u32) } else { u32::MAX };
            if initial != u32::MAX && view.flags & 6 != 0 {
                if let Some(resource) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&view.resource) {
                    resource.counter = initial;
                }
            }
        }
        views.push((index as usize, view));
    }
    views
}

fn bind_uavs(list: &mut Vec<Option<View>>, views: Vec<(usize, Option<View>)>) {
    for (index, view) in views {
        if list.len() <= index {
            list.resize(index + 1, None);
        }
        list[index] = view;
    }
}

/// Draw and report a failure (a shader the interpreter can't run).
fn run_draw(ctx: &ApiContext, context: u32, call: DrawCall) {
    let trace = std::env::var_os("OTW_TRACE_D3D_DRAWS").is_some();
    let started = std::time::Instant::now();
    let done = off_lock(ctx, context, |resources, pipeline| {
        let before = if trace { target_pixels(resources, pipeline) } else { None };
        let result = pipeline::draw(resources, pipeline, call);
        if trace {
            trace_draw(resources, pipeline, call, before, started);
        }
        result
    });
    if let Some(Err(error)) = done {
        eprintln!("[d3d] draw: {error}");
    }
}

/// Run `work`, a draw or a dispatch on `context`'s pipeline, over the
/// device's resources taken out of the process's state, without the
/// process's lock (#233). A frame of Firefox's WebRender on the VM had a
/// single DrawIndexedInstanced of ten seconds, and with the lock held all
/// that time the GPU process's other threads waited for it: its main
/// thread could not answer the browser's synchronous message within the
/// 10 s the browser gives it, and the browser killed the GPU process.
/// Meanwhile the process's other Direct3D calls wait for the resources to
/// come back (`wait_for_draw`); its other calls go on.
fn off_lock<R>(ctx: &ApiContext, context: u32, work: impl FnOnce(&mut HashMap<u32, Resource>, &Pipeline) -> R) -> Option<R> {
    let (pipeline, resources) = {
        let mut shared = ctx.shared.borrow_mut();
        let state = shared.ext.get_mut::<State>();
        let pipeline = state.pipelines.get(&context).cloned()?;
        state.drawing = true;
        (pipeline, std::mem::take(&mut state.resources))
    };
    /// Puts the resources back however the work ends.
    struct Back<'a> {
        ctx: &'a ApiContext,
        resources: HashMap<u32, Resource>,
    }
    impl Drop for Back<'_> {
        fn drop(&mut self) {
            let mut shared = self.ctx.shared.borrow_mut();
            let state = shared.ext.get_mut::<State>();
            // What the exports made meanwhile (a swap chain's buffers):
            // methods waited, so nothing else changed.
            let made = std::mem::take(&mut state.resources);
            state.resources = std::mem::take(&mut self.resources);
            state.resources.extend(made);
            state.drawing = false;
        }
    }
    let mut back = Back { ctx, resources };
    let since = std::time::Instant::now();
    let result = crate::win32::slow::rendering(ctx, || work(&mut back.resources, &pipeline));
    drop(back);
    let ms = since.elapsed().as_millis() as u64;
    if crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        let target = pipeline.render_targets[0].and_then(|v| ctx.shared.borrow().ext.get::<State>().resources.get(&v.resource).and_then(|r| r.texture()).map(|t| (t.width, t.height)));
        let pid = ctx.shared.borrow().pid;
        eprintln!("[d3d] process {pid:#x}: a draw took {ms} ms, into {target:?}, viewport {:?}, scissor {:?}", pipeline.viewports.first(), pipeline.rasterizer.scissor.then(|| pipeline.scissors.first()).flatten());
    }
    Some(result)
}

/// Before a Direct3D method call: while another thread of the process draws
/// without the lock (`off_lock`), the device's resources are out of the
/// process's state, so the call waits for them, without the lock.
/// With OTW_TRACE_LONG_WAITS=ms, a wait at least that long is logged.
fn wait_for_draw(ctx: &ApiContext, thread: u32, name: &str) {
    if !ctx.shared.borrow().ext.get::<State>().drawing {
        return;
    }
    let since = std::time::Instant::now();
    let threshold = crate::kernel::lock::long_wait_threshold();
    let mut told = false;
    while ctx.shared.borrow().ext.get::<State>().drawing {
        crate::kernel::lock::unlocked(|| std::thread::sleep(std::time::Duration::from_millis(1)));
        if !told && threshold.is_some_and(|t| since.elapsed().as_millis() as u64 >= t) {
            told = true;
            let pid = ctx.shared.borrow().pid;
            eprintln!("[d3d] process {pid:#x} thread {thread} still waits for another thread's draw before {name}");
        }
    }
    let ms = since.elapsed().as_millis() as u64;
    if crate::kernel::lock::long_wait_threshold().is_some_and(|t| ms >= t) {
        let pid = ctx.shared.borrow().pid;
        eprintln!("[d3d] process {pid:#x} thread {thread} waited {ms} ms for another thread's draw before {name}");
    }
}

/// OTW_TRACE_D3D_DRAWS: render target 0's pixels before a draw.
fn target_pixels(resources: &HashMap<u32, Resource>, pipeline: &Pipeline) -> Option<Vec<u8>> {
    let v = pipeline.render_targets[0]?;
    resources.get(&v.resource)?.texture().map(|t| t.data[0].clone())
}

/// OTW_TRACE_D3D_DRAWS: what a draw read and how many pixels it changed.
fn trace_draw(resources: &HashMap<u32, Resource>, pipeline: &Pipeline, call: DrawCall, before: Option<Vec<u8>>, started: std::time::Instant) {
    let after = target_pixels(resources, pipeline);
    let changed = match (&before, &after) {
        (Some(b), Some(a)) => b.chunks(4).zip(a.chunks(4)).filter(|(x, y)| x != y).count(),
        _ => usize::MAX,
    };
    let srvs: Vec<String> = pipeline
        .ps
        .resources
        .iter()
        .map(|v| match v.and_then(|v| resources.get(&v.resource).map(|r| (v, r))) {
            Some((v, r)) => match r.texture() {
                Some(t) => format!(
                    "r{}:f{}/{} {}x{}x{} nz{}",
                    v.resource,
                    v.format_of(t),
                    t.format,
                    t.width,
                    t.height,
                    t.array,
                    if matches!(t.format, 60 | 61 | 62 | 65) { t.data.iter().map(|d| d.iter().filter(|&&b| b != 0).count()).sum::<usize>() } else { 0 }
                ),
                None => format!("r{}:buf", v.resource),
            },
            None => "-".into(),
        })
        .collect();
    let rt = pipeline.render_targets[0].and_then(|v| resources.get(&v.resource).and_then(|r| r.texture()).map(|t| format!("r{} f{} {}x{}", v.resource, t.format, t.width, t.height)));
    let b = pipeline.blend.targets[0];
    eprintln!(
        "[d3d-draw] {call:?} rt {rt:?} changed {changed} ms {} srvs {srvs:?} blend {} {:?}/{:?} {:?}/{:?} mask {:x} vp {:?} sc {:?} {} ps {:?}",
        started.elapsed().as_millis(),
        b.enabled,
        b.src_rgb,
        b.dst_rgb,
        b.src_alpha,
        b.dst_alpha,
        b.write_mask,
        pipeline.viewports.first(),
        pipeline.scissors.first(),
        pipeline.rasterizer.scissor,
        pipeline.ps.shader.as_ref().map(|s| s.inputs.len())
    );
}

/// Map: the subresource's contents in the program's memory.
fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32, out: u32) -> u64 {
    let Some(id) = resource_id(ctx, resource_va) else { return E_INVALIDARG };
    let (contents, row, depth) = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => (b.clone(), b.len() as u32, b.len() as u32),
            Some(Data::Texture(t)) => {
                let (mip, _) = t.split(subresource);
                let row = t.row_pitch(mip) as u32;
                let (_, h, _) = t.mip_elements(mip);
                (t.data.get(subresource as usize).cloned().unwrap_or_default(), row, row * h)
            }
            None => return E_INVALIDARG,
        }
    };
    let size = contents.len().max(1) as u32;
    let existing = ctx.shared.borrow().ext.get::<State>().mapped.get(&(id, subresource)).copied();
    let va = match existing {
        Some((va, capacity)) if capacity >= size => va,
        _ => {
            let va = memory.map_region(crate::kernel::memory::POOL_BASE, size).unwrap_or(0);
            if va == 0 {
                return 0x8007_000E; // E_OUTOFMEMORY
            }
            ctx.shared.borrow_mut().ext.get_mut::<State>().mapped.insert((id, subresource), (va, size));
            va
        }
    };
    let _ = memory.write_bytes(va, &contents);
    if out != 0 {
        // D3D11_MAPPED_SUBRESOURCE: pData, RowPitch, DepthPitch.
        let p = ptr(memory);
        let _ = memory.write_ptr(out, u64::from(va));
        let _ = memory.write_u32(out + p, row);
        let _ = memory.write_u32(out + p + 4, depth);
    }
    S_OK
}

fn unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32) {
    let Some(id) = resource_id(ctx, resource_va) else { return };
    let Some((va, _)) = ctx.shared.borrow().ext.get::<State>().mapped.get(&(id, subresource)).copied() else { return };
    let len = {
        let shared = ctx.shared.borrow();
        match shared.ext.get::<State>().resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => b.len(),
            Some(Data::Texture(t)) => t.data.get(subresource as usize).map_or(0, Vec::len),
            None => 0,
        }
    };
    let Some(contents) = memory.read_bytes(va, len) else { return };
    let mut shared = ctx.shared.borrow_mut();
    match shared.ext.get_mut::<State>().resources.get_mut(&id).map(|r| &mut r.data) {
        Some(Data::Buffer(b)) => b.copy_from_slice(&contents),
        Some(Data::Texture(t)) => {
            if let Some(data) = t.data.get_mut(subresource as usize) {
                data.copy_from_slice(&contents);
            }
        }
        None => {}
    }
}

/// UpdateSubresource: (dst, subresource, box, data, row pitch, depth pitch).
fn update_subresource(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(id) = resource_id(ctx, p(1)) else { return };
    let (subresource, region, from, pitch, depth_pitch) = (p(2), p(3), p(4), p(5), p(6));
    let region = (region != 0).then(|| [0, 4, 8, 12, 16, 20].map(|o| u32_at(memory, region + o)));
    let mut shared = ctx.shared.borrow_mut();
    let Some(resource) = shared.ext.get_mut::<State>().resources.get_mut(&id) else { return };
    match &mut resource.data {
        Data::Buffer(buffer) => {
            let (left, right) = region.map_or((0, buffer.len() as u32), |b| (b[0], b[3]));
            let len = right.saturating_sub(left) as usize;
            if let Some(src) = memory.read_bytes(from, len) {
                if let Some(dst) = buffer.get_mut(left as usize..left as usize + len) {
                    dst.copy_from_slice(&src);
                }
            }
        }
        Data::Texture(texture) => {
            let (mip, _) = texture.split(subresource);
            // In elements: a block-compressed texture's box is in texels,
            // its rows are rows of blocks.
            let (w, h, d) = texture.mip_elements(mip);
            let b = texture.block();
            let [left, top, front, right, bottom, back] =
                region.map_or([0, 0, 0, w, h, d], |r| [r[0] / b, r[1] / b, r[2], r[3].div_ceil(b), r[4].div_ceil(b), r[5]]);
            let size = texture.element_size();
            let row = (right.saturating_sub(left)) as usize * size;
            let pitch = if pitch == 0 { row as u32 } else { pitch };
            for z in front..back.min(d) {
                for y in top..bottom.min(h) {
                    let src_at = from + (z - front) * depth_pitch + (y - top) * pitch;
                    let Some(src) = memory.read_bytes(src_at, row) else { continue };
                    let at = texture.offset(mip, left, y, z);
                    if let Some(dst) = texture.data.get_mut(subresource as usize).and_then(|data| data.get_mut(at..at + row)) {
                        dst.copy_from_slice(&src);
                    }
                }
            }
        }
    }
}

/// CopySubresourceRegion / CopyResource / ResolveSubresource.
fn copy_region(ctx: &ApiContext, dst: u32, dst_sub: u32, at: [u32; 3], src: u32, src_sub: u32, region: Option<[u32; 6]>) {
    let (Some(dst), Some(src)) = (resource_id(ctx, dst), resource_id(ctx, src)) else { return };
    let mut shared = ctx.shared.borrow_mut();
    pipeline::copy_region(&mut shared.ext.get_mut::<State>().resources, dst, dst_sub, at, src, src_sub, region);
}

/// GenerateMips: each level the average of the one above (2D).
fn generate_mips(ctx: &ApiContext, view: &View) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(texture) = shared.ext.get_mut::<State>().resources.get_mut(&view.resource).and_then(Resource::texture_mut).filter(|t| !t.is_compressed()) else {
        return;
    };
    let format = view.format_of(texture);
    let size = texture.element_size();
    for slice in 0..texture.array {
        for mip in 1..texture.mips {
            let (w, h, _) = texture.mip_size(mip);
            let (pw, ph, _) = texture.mip_size(mip - 1);
            let parent = texture.data[texture.subresource(mip - 1, slice)].clone();
            let index = texture.subresource(mip, slice);
            for y in 0..h {
                for x in 0..w {
                    let mut sum = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (sx, sy) = ((2 * x + dx).min(pw - 1), (2 * y + dy).min(ph - 1));
                        let at = (sy * pw + sx) as usize * size;
                        let c = format::read_f32(format, &parent[at..at + size]);
                        for i in 0..4 {
                            sum[i] += c[i] / 4.0;
                        }
                    }
                    let at = (y * w + x) as usize * size;
                    format::write_f32(format, sum, &mut texture.data[index][at..at + size]);
                }
            }
        }
    }
}

fn context(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let c = this;
    match method {
        "GetDevice" => {
            let device = device_of(ctx, this).unwrap_or(0);
            give(ctx, memory, p(1), device);
            0
        }
        "VSSetConstantBuffers" | "PSSetConstantBuffers" | "GSSetConstantBuffers" | "HSSetConstantBuffers" | "DSSetConstantBuffers"
        | "CSSetConstantBuffers" | "VSSetShaderResources" | "PSSetShaderResources" | "GSSetShaderResources"
        | "HSSetShaderResources" | "DSSetShaderResources" | "CSSetShaderResources" | "VSSetSamplers" | "PSSetSamplers"
        | "GSSetSamplers" | "HSSetSamplers" | "DSSetSamplers" | "CSSetSamplers" => {
            set_stage(ctx, memory, c, method, a);
            0
        }
        "VSSetShader" | "PSSetShader" | "GSSetShader" | "HSSetShader" | "DSSetShader" | "CSSetShader" => {
            let va = p(1);
            let slot: &'static str = match &method[..2] {
                "VS" => "VSShader",
                "PS" => "PSShader",
                "GS" => "GSShader",
                "HS" => "HSShader",
                "DS" => "DSShader",
                _ => "CSShader",
            };
            remember(ctx, c, slot, 0, va);
            let (shader, stream_output) = match object(ctx, va) {
                Some(Object::Shader(_, shader, so)) => (shader, so),
                _ => (None, None),
            };
            // The class instances, one per interface slot: the function
            // table each one's class has there (u32::MAX: none, so its
            // calls do nothing) and its data.
            let size = ptr(memory);
            let instances: Vec<u32> = (0..p(3).min(256)).map(|slot| if p(2) == 0 { 0 } else { get_ptr(memory, p(2) + slot * size) }).collect();
            let interfaces: Vec<(u32, [u32; 4])> = instances
                .iter()
                .enumerate()
                .map(|(slot, &va)| match object(ctx, va) {
                    Some(Object::ClassInstance(i)) => {
                        let table = shader.as_ref().and_then(|s| s.classes.table(slot as u32, &i.type_name)).unwrap_or(u32::MAX);
                        (table, i.data)
                    }
                    _ => (u32::MAX, [0; 4]),
                })
                .collect();
            let held = instances.clone();
            let old = with_pipeline(ctx, c, |pl| {
                if &method[..2] == "GS" {
                    pl.stream_output = stream_output;
                }
                let stage = stage_mut(pl, &method[..2]);
                stage.shader = shader;
                stage.interfaces = interfaces;
                std::mem::replace(&mut stage.instances, instances)
            })
            .unwrap_or_default();
            rebind(ctx, old.into_iter(), held.into_iter());
            0
        }
        "Draw" => {
            run_draw(ctx, c, DrawCall::Vertices(p(1), p(2), 1, 0));
            0
        }
        "DrawIndexed" => {
            run_draw(ctx, c, DrawCall::Indexed(p(1), p(2), p(3) as i32, 1, 0));
            0
        }
        "DrawInstanced" => {
            run_draw(ctx, c, DrawCall::Vertices(p(1), p(3), p(2), p(4)));
            0
        }
        "DrawIndexedInstanced" => {
            run_draw(ctx, c, DrawCall::Indexed(p(1), p(3), p(4) as i32, p(2), p(5)));
            0
        }
        "DrawInstancedIndirect" | "DrawIndexedInstancedIndirect" => {
            // Arguments from a buffer.
            let Some(id) = resource_id(ctx, p(1)) else { return 0 };
            let args: Vec<u32> = {
                let shared = ctx.shared.borrow();
                let Some(buffer) = shared.ext.get::<State>().resources.get(&id).and_then(Resource::buffer) else { return 0 };
                (0..5).map(|i| le32(buffer, p(2) as usize + i * 4)).collect()
            };
            let call = if method == "DrawInstancedIndirect" {
                DrawCall::Vertices(args[0], args[2], args[1], args[3])
            } else {
                DrawCall::Indexed(args[0], args[2], args[3] as i32, args[1], args[4])
            };
            run_draw(ctx, c, call);
            0
        }
        "DrawAuto" => {
            // As many vertices as stream output wrote into the buffer
            // bound as vertex buffer 0.
            let count = with_pipeline(ctx, c, |pl| pl.vertex_buffers[0]).flatten().map(|vb| {
                let filled = ctx.shared.borrow().ext.get::<State>().resources.get(&vb.resource).map_or(0, |r| r.filled);
                filled.saturating_sub(vb.offset) / vb.stride.max(1)
            });
            if let Some(count) = count {
                run_draw(ctx, c, DrawCall::Vertices(count, 0, 1, 0));
            }
            0
        }
        "Dispatch" | "DispatchIndirect" => {
            let groups = if method == "Dispatch" {
                [p(1), p(2), p(3)]
            } else {
                let shared = ctx.shared.borrow();
                let Some(buffer) = resource_id(ctx, p(1)).and_then(|id| shared.ext.get::<State>().resources.get(&id)).and_then(Resource::buffer) else { return 0 };
                [0, 4, 8].map(|o| le32(buffer, p(2) as usize + o))
            };
            if let Some(Err(error)) = off_lock(ctx, c, |resources, pipeline| pipeline::dispatch(resources, pipeline, groups)) {
                eprintln!("[d3d] {method}: {error}");
            }
            0
        }
        "CSSetUnorderedAccessViews" => {
            // (start, count, views, initial counts)
            let views = set_uavs(ctx, memory, c, "CSUnorderedAccessViews", p(1), p(2), p(3), p(4));
            with_pipeline(ctx, c, |pl| bind_uavs(&mut pl.cs_uavs, views));
            0
        }
        "SOSetTargets" => {
            // (count, buffers, offsets): an offset of -1 appends after
            // what the buffer holds.
            let (count, at, offsets) = (p(1).min(4), p(2), p(3));
            let buffers = pointers(memory, at, count);
            let mut targets = [None; 4];
            for i in 0..4u32 {
                let va = buffers.get(i as usize).copied().unwrap_or(0);
                remember(ctx, c, "SOTargets", i, va);
                let id = resource_id(ctx, va);
                if let Some(id) = id {
                    let offset = if offsets != 0 { u32_at(memory, offsets + 4 * i) } else { 0 };
                    if offset != u32::MAX {
                        if let Some(resource) = ctx.shared.borrow_mut().ext.get_mut::<State>().resources.get_mut(&id) {
                            resource.filled = offset;
                        }
                    }
                }
                targets[i as usize] = id;
            }
            with_pipeline(ctx, c, |pl| pl.so_targets = targets);
            0
        }
        "SOGetTargets" => {
            let size = ptr(memory);
            for i in 0..p(1).min(4) {
                let va = recalled(ctx, c, "SOTargets", i);
                give(ctx, memory, p(2) + i * size, va);
            }
            0
        }
        "ClearUnorderedAccessViewUint" | "ClearUnorderedAccessViewFloat" => {
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let values = [0, 4, 8, 12].map(|o| u32_at(memory, p(2) + o));
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_uav(&mut shared.ext.get_mut::<State>().resources, &view, values, method.ends_with("Float"));
            0
        }
        "CopyStructureCount" => {
            // (buffer, offset, UAV): the UAV's hidden counter.
            let (Some(dst), Some(view)) = (resource_id(ctx, p(1)), view_of(ctx, p(3))) else { return 0 };
            let mut shared = ctx.shared.borrow_mut();
            let counter = shared.ext.get_mut::<State>().resources.get(&view.resource).map_or(0, |r| r.counter);
            if let Some(Data::Buffer(bytes)) = shared.ext.get_mut::<State>().resources.get_mut(&dst).map(|r| &mut r.data) {
                if let Some(b) = bytes.get_mut(p(2) as usize..p(2) as usize + 4) {
                    b.copy_from_slice(&counter.to_le_bytes());
                }
            }
            0
        }
        "Map" => map(ctx, memory, p(1), p(2), p(5)),
        "Unmap" => {
            unmap(ctx, memory, p(1), p(2));
            0
        }
        "IASetInputLayout" => {
            remember(ctx, c, "InputLayout", 0, p(1));
            let layout = match object(ctx, p(1)) {
                Some(Object::InputLayout(layout)) => Some(layout),
                _ => None,
            };
            with_pipeline(ctx, c, |pl| pl.layout = layout);
            0
        }
        "IASetVertexBuffers" => {
            let (start, count) = (p(1), p(2).min(16));
            let buffers = pointers(memory, p(3), count);
            let strides: Vec<u32> = (0..count).map(|i| u32_at(memory, p(4) + i * 4)).collect();
            let offsets: Vec<u32> = (0..count).map(|i| u32_at(memory, p(5) + i * 4)).collect();
            let mut bound = Vec::new();
            for (i, &va) in buffers.iter().enumerate() {
                remember(ctx, c, "VertexBuffers", start + i as u32, va);
                bound.push(resource_id(ctx, va).map(|resource| VertexBuffer { resource, stride: strides[i], offset: offsets[i] }));
            }
            with_pipeline(ctx, c, |pl| {
                for (i, vb) in bound.into_iter().enumerate() {
                    if let Some(slot) = pl.vertex_buffers.get_mut(start as usize + i) {
                        *slot = vb;
                    }
                }
            });
            0
        }
        "IASetIndexBuffer" => {
            remember(ctx, c, "IndexBuffer", 0, p(1));
            let buffer = resource_id(ctx, p(1)).map(|id| (id, p(2), p(3)));
            with_pipeline(ctx, c, |pl| pl.index_buffer = buffer);
            0
        }
        "IASetPrimitiveTopology" => {
            with_pipeline(ctx, c, |pl| pl.topology = p(1));
            0
        }
        "Begin" | "End" | "SetPredication" | "ExecuteCommandList" | "Flush" | "SetResourceMinLOD" => 0,
        "GetData" => {
            // Every query is done at once: events signalled, nothing
            // counted (an occlusion query: all samples passed).
            let (data, size) = (p(2), p(3));
            if data != 0 && size > 0 {
                let mut out = vec![0u8; size.min(256) as usize];
                if let Some(Object::Query(desc)) = object(ctx, p(1)) {
                    match le32(&desc, 0) {
                        0 | 7 => out[0] = 1,
                        1 => {
                            let n = out.len().min(8);
                            out[..n].copy_from_slice(&u64::MAX.to_le_bytes()[..n]);
                        }
                        _ => {}
                    }
                }
                let _ = memory.write_bytes(data, &out);
            }
            S_OK
        }
        "OMSetRenderTargets" | "OMSetRenderTargetsAndUnorderedAccessViews" => {
            let count = p(1);
            // (count, views, depth, UAV start, UAV count, UAVs, initial
            // counts): the pixel shader's u# are the slots from start.
            if method == "OMSetRenderTargetsAndUnorderedAccessViews" && p(5) != u32::MAX {
                let views = set_uavs(ctx, memory, c, "PSUnorderedAccessViews", p(4), p(5), p(6), p(7));
                with_pipeline(ctx, c, |pl| {
                    pl.ps_uavs.clear();
                    bind_uavs(&mut pl.ps_uavs, views);
                });
            }
            if count != u32::MAX {
                let views = pointers(memory, p(2), count.min(8));
                let dsv = p(3);
                let mut targets: [Option<View>; 8] = [None; 8];
                for i in 0..8u32 {
                    let va = views.get(i as usize).copied().unwrap_or(0);
                    remember(ctx, c, "RenderTargets", i, va);
                    targets[i as usize] = view_of(ctx, va);
                }
                remember(ctx, c, "DepthStencil", 0, dsv);
                let depth = view_of(ctx, dsv);
                with_pipeline(ctx, c, |pl| {
                    pl.render_targets = targets;
                    pl.depth_stencil = depth;
                });
            }
            0
        }
        "OMSetBlendState" => {
            remember(ctx, c, "Blend", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::Blend(s, _)) => s,
                _ => BlendState::default(),
            };
            let factor = if p(2) != 0 { [0, 4, 8, 12].map(|o| f32_at(memory, p(2) + o)) } else { [1.0; 4] };
            with_pipeline(ctx, c, |pl| {
                pl.blend = state;
                pl.blend_factor = factor;
            });
            0
        }
        "OMSetDepthStencilState" => {
            remember(ctx, c, "DepthStencilState", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::DepthStencil(s, _)) => s,
                _ => DepthStencilState::default(),
            };
            let reference = p(2);
            with_pipeline(ctx, c, |pl| {
                pl.depth_state = state;
                pl.stencil_ref = reference;
            });
            0
        }
        "RSSetState" => {
            remember(ctx, c, "Rasterizer", 0, p(1));
            let state = match object(ctx, p(1)) {
                Some(Object::Rasterizer(s, _)) => s,
                _ => RasterizerState::default(),
            };
            with_pipeline(ctx, c, |pl| pl.rasterizer = state);
            0
        }
        "RSSetViewports" => {
            let viewports: Vec<[f32; 6]> = (0..p(1).min(16)).map(|i| [0, 4, 8, 12, 16, 20].map(|o| f32_at(memory, p(2) + i * 24 + o))).collect();
            with_pipeline(ctx, c, |pl| pl.viewports = viewports);
            0
        }
        "RSSetScissorRects" => {
            let rects: Vec<[i32; 4]> = (0..p(1).min(16)).map(|i| [0, 4, 8, 12].map(|o| u32_at(memory, p(2) + i * 16 + o) as i32)).collect();
            with_pipeline(ctx, c, |pl| pl.scissors = rects);
            0
        }
        "CopySubresourceRegion" => {
            // (dst, dst sub, x, y, z, src, src sub, box)
            let region = (p(8) != 0).then(|| [0, 4, 8, 12, 16, 20].map(|o| u32_at(memory, p(8) + o)));
            copy_region(ctx, p(1), p(2), [p(3), p(4), p(5)], p(6), p(7), region);
            0
        }
        "CopyResource" => {
            let subresources = {
                let shared = ctx.shared.borrow();
                resource_id(ctx, p(2))
                    .and_then(|id| shared.ext.get::<State>().resources.get(&id).map(|r| match &r.data {
                        Data::Texture(t) => t.data.len() as u32,
                        Data::Buffer(_) => 1,
                    }))
                    .unwrap_or(0)
            };
            for sub in 0..subresources {
                copy_region(ctx, p(1), sub, [0; 3], p(2), sub, None);
            }
            0
        }
        "ResolveSubresource" => {
            copy_region(ctx, p(1), p(2), [0; 3], p(3), p(4), None);
            0
        }
        "UpdateSubresource" => {
            update_subresource(ctx, memory, a);
            0
        }
        "ClearRenderTargetView" => {
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let color = [0, 4, 8, 12].map(|o| f32_at(memory, p(2) + o));
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_render_target(&mut shared.ext.get_mut::<State>().resources, &view, color);
            0
        }
        "ClearDepthStencilView" => {
            // (this, view, flags, depth (XMM3 on x64, S0 on ARM64, a
            // stack slot for a 32-bit program), stencil)
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let arm64 = memory.is_arm64();
            let (depth, stencil) = if ptr(memory) == 4 {
                (f32::from_bits(p(3)), p(4) as u8)
            } else {
                (f32::from_bits(memory.xmm(if arm64 { 0 } else { 3 }) as u32), p(if arm64 { 3 } else { 4 }) as u8)
            };
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_depth_stencil(&mut shared.ext.get_mut::<State>().resources, &view, p(2), depth, stencil);
            0
        }
        "GenerateMips" => {
            if let Some(view) = view_of(ctx, p(1)) {
                generate_mips(ctx, &view);
            }
            0
        }
        "GetResourceMinLOD" => 0,
        // What was set.
        "VSGetShader" | "PSGetShader" | "GSGetShader" | "HSGetShader" | "DSGetShader" | "CSGetShader" => {
            let slot: &'static str = match &method[..2] {
                "VS" => "VSShader",
                "PS" => "PSShader",
                "GS" => "GSShader",
                "HS" => "HSShader",
                "DS" => "DSShader",
                _ => "CSShader",
            };
            let va = recalled(ctx, c, slot, 0);
            give(ctx, memory, p(1), va);
            // The class instances: *pNumClassInstances in is how many
            // ppClassInstances has room for, out how many were set (all
            // of them when there is no array to fill).
            let instances = with_pipeline(ctx, c, |pl| stage_mut(pl, &method[..2]).instances.clone()).unwrap_or_default();
            if p(3) != 0 {
                if p(2) != 0 {
                    let room = memory.read_u32(p(3)).unwrap_or(0);
                    let size = ptr(memory);
                    for (i, &va) in instances.iter().take(room as usize).enumerate() {
                        give(ctx, memory, p(2) + i as u32 * size, va);
                    }
                }
                let _ = memory.write_u32(p(3), instances.len() as u32);
            }
            0
        }
        "VSGetConstantBuffers" | "PSGetConstantBuffers" | "GSGetConstantBuffers" | "VSGetShaderResources" | "PSGetShaderResources"
        | "GSGetShaderResources" | "VSGetSamplers" | "PSGetSamplers" | "GSGetSamplers" | "HSGetConstantBuffers"
        | "DSGetConstantBuffers" | "CSGetConstantBuffers" | "HSGetShaderResources" | "DSGetShaderResources"
        | "CSGetShaderResources" | "HSGetSamplers" | "DSGetSamplers" | "CSGetSamplers" => {
            get_bound(ctx, memory, c, bound_slot(method), p(1), p(2), p(3));
            0
        }
        "CSGetUnorderedAccessViews" => {
            get_bound(ctx, memory, c, "CSUnorderedAccessViews", p(1), p(2), p(3));
            0
        }
        "IAGetInputLayout" => {
            let va = recalled(ctx, c, "InputLayout", 0);
            give(ctx, memory, p(1), va);
            0
        }
        "IAGetVertexBuffers" => {
            let (start, count) = (p(1), p(2).min(16));
            let bound = with_pipeline(ctx, c, |pl| pl.vertex_buffers).unwrap_or_default();
            for i in 0..count {
                let va = recalled(ctx, c, "VertexBuffers", start + i);
                let size = ptr(memory);
                give(ctx, memory, p(3) + i * size, va);
                let vb = bound.get((start + i) as usize).copied().flatten().unwrap_or_default();
                if p(4) != 0 {
                    let _ = memory.write_u32(p(4) + i * 4, vb.stride);
                }
                if p(5) != 0 {
                    let _ = memory.write_u32(p(5) + i * 4, vb.offset);
                }
            }
            0
        }
        "IAGetIndexBuffer" => {
            let va = recalled(ctx, c, "IndexBuffer", 0);
            give(ctx, memory, p(1), va);
            let (format, offset) = with_pipeline(ctx, c, |pl| pl.index_buffer.map_or((0, 0), |b| (b.1, b.2))).unwrap_or((0, 0));
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), format);
            }
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), offset);
            }
            0
        }
        "IAGetPrimitiveTopology" => {
            let topology = with_pipeline(ctx, c, |pl| pl.topology).unwrap_or(0);
            let _ = memory.write_u32(p(1), topology);
            0
        }
        "OMGetRenderTargets" | "OMGetRenderTargetsAndUnorderedAccessViews" => {
            let size = ptr(memory);
            for i in 0..p(1).min(8) {
                let va = recalled(ctx, c, "RenderTargets", i);
                give(ctx, memory, p(2) + i * size, va);
            }
            let dsv = recalled(ctx, c, "DepthStencil", 0);
            give(ctx, memory, p(3), dsv);
            0
        }
        "OMGetBlendState" => {
            give(ctx, memory, p(1), recalled(ctx, c, "Blend", 0));
            let (factor, _) = with_pipeline(ctx, c, |pl| (pl.blend_factor, 0)).unwrap_or(([1.0; 4], 0));
            if p(2) != 0 {
                for (i, v) in factor.iter().enumerate() {
                    let _ = memory.write_u32(p(2) + i as u32 * 4, v.to_bits());
                }
            }
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), u32::MAX);
            }
            0
        }
        "OMGetDepthStencilState" => {
            give(ctx, memory, p(1), recalled(ctx, c, "DepthStencilState", 0));
            let reference = with_pipeline(ctx, c, |pl| pl.stencil_ref).unwrap_or(0);
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), reference);
            }
            0
        }
        "RSGetState" => {
            give(ctx, memory, p(1), recalled(ctx, c, "Rasterizer", 0));
            0
        }
        "RSGetViewports" | "RSGetScissorRects" => {
            let (count_at, out) = (p(1), p(2));
            let items: Vec<Vec<u8>> = with_pipeline(ctx, c, |pl| {
                if method == "RSGetViewports" {
                    pl.viewports.iter().map(|v| v.iter().flat_map(|f| f.to_le_bytes()).collect()).collect()
                } else {
                    pl.scissors.iter().map(|r| r.iter().flat_map(|v| v.to_le_bytes()).collect()).collect()
                }
            })
            .unwrap_or_default();
            let capacity = u32_at(memory, count_at);
            if out != 0 {
                let size = if method == "RSGetViewports" { 24 } else { 16 };
                for (i, item) in items.iter().take(capacity as usize).enumerate() {
                    let _ = memory.write_bytes(out + i as u32 * size, item);
                }
            } else {
                let _ = memory.write_u32(count_at, items.len() as u32);
            }
            0
        }
        "GetPredication" => {
            put_ptr(memory, p(1), 0);
            0
        }
        "ClearState" => {
            unbind_all(ctx, c);
            with_pipeline(ctx, c, |pl| *pl = Pipeline::default());
            0
        }
        "GetType" | "GetContextFlags" => 0,
        "FinishCommandList" => {
            put_ptr(memory, p(2), 0);
            DXGI_ERROR_INVALID_CALL
        }
        _ => {
            if trace() {
                eprintln!("[d3d] Context.{method}: not implemented");
            }
            0
        }
    }
}

// ── DXGI ────────────────────────────────────────────────────────────────

fn write_wide(memory: &mut dyn GuestMemory, at: u32, text: &str, capacity: usize) {
    let mut units: Vec<u16> = text.encode_utf16().take(capacity - 1).collect();
    units.resize(capacity, 0);
    let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes(at, &bytes);
}

/// DXGI_ADAPTER_DESC(1/2) of the software adapter: its three memory
/// sizes are SIZE_Ts (8 bytes for a 64-bit program, 4 for a 32-bit one).
fn adapter_desc(memory: &mut dyn GuestMemory, at: u32, version: u32) {
    let p = ptr(memory);
    // After the description, the IDs (16 bytes), the sizes and the LUID.
    let sizes = 272;
    let luid = sizes + 3 * p;
    let flags = luid + 8;
    let size = match version {
        0 => flags,
        1 => flags + 4,
        _ => flags + 12,
    };
    let size = size.next_multiple_of(p);
    let _ = memory.write_bytes(at, &vec![0u8; size as usize]);
    // The adapter the device manager lists too (`gpu`).
    write_wide(memory, at, crate::win32::gpu::DESCRIPTION, 128);
    let _ = memory.write_u32(at + 256, crate::win32::gpu::VENDOR); // Microsoft
    let _ = memory.write_u32(at + 260, crate::win32::gpu::DEVICE); // Basic Render Driver
    let _ = memory.write_ptr(at + sizes + 2 * p, 256 << 20); // shared system memory
    let _ = memory.write_u32(at + luid, 0x4F54_57); // LUID
    if version >= 1 {
        let _ = memory.write_u32(at + flags, 2); // DXGI_ADAPTER_FLAG_SOFTWARE
    }
}

/// Milliseconds from `now` (ms) to the next vertical blank of a 60 Hz
/// display: 1 to 16, never 0.
pub fn vblank_wait(now: u64) -> u32 {
    let period = 16;
    (period - now % period).clamp(1, period) as u32
}

fn screen(ctx: &ApiContext) -> (u32, u32) {
    let (w, h) = ctx.shared.borrow().gui.screen;
    (w.max(1) as u32, h.max(1) as u32)
}

fn client_size(ctx: &ApiContext, hwnd: u32) -> (u32, u32) {
    if crate::win32::xmsg::other_process(ctx, hwnd).is_some() {
        let (w, h) = crate::win32::embed::geometry_of(hwnd).map_or((1, 1), |g| g.client);
        return (w.max(1) as u32, h.max(1) as u32);
    }
    let shared = ctx.shared.borrow();
    shared.gui.window(hwnd).map(crate::win32::user::client_size).map_or((1, 1), |(w, h)| (w.max(1) as u32, h.max(1) as u32))
}

/// The back buffer of a swap chain: a render-target texture.
fn back_buffer(ctx: &ApiContext, memory: &mut dyn GuestMemory, width: u32, height: u32, format: u32) -> u32 {
    let texture = Texture::new(format, width, height, 1, 1, 1);
    let resource = Resource {
        data: Data::Texture(texture),
        dimension: 3,
        usage: 0,
        bind: 0x20 | 0x8, // RENDER_TARGET | SHADER_RESOURCE
        cpu_access: 0,
        misc: 0,
        stride: 0,
        samples: 1,
        filled: 0,
        counter: 0,
    };
    let id = new_resource(ctx, resource);
    let mut desc = vec![0u8; 44];
    for (i, v) in [width, height, 1, 1, format, 1, 0, 0, 0x28, 0, 0].iter().enumerate() {
        desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    new_object(ctx, memory, Object::Resource { kind: Kind::Texture2D, id, desc })
}

/// DXGI_SWAP_CHAIN_DESC: width, height, format, buffer count and window
/// (BufferDesc 28 bytes, SampleDesc 8, BufferUsage, BufferCount at 40,
/// then OutputWindow: at 48 for a 64-bit program, 44 for a 32-bit one).
fn swap_chain_desc(memory: &mut dyn GuestMemory, at: u32) -> (u32, u32, u32, u32, u32) {
    let desc = bytes(memory, at, 72);
    let hwnd = if ptr(memory) == 8 { le32(&desc, 48) } else { le32(&desc, 44) };
    (le32(&desc, 0), le32(&desc, 4), le32(&desc, 16), le32(&desc, 40), hwnd)
}

/// A swap chain for a window: (width, height, format, buffer count, window).
/// Whether a swap chain's buffers may be `width` by `height`: D3D11's
/// 16384 a side (#351; they were any u32, made at once).
fn swap_chain_fits(width: u32, height: u32) -> bool {
    width <= 16384 && height <= 16384
}

fn create_swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc: (u32, u32, u32, u32, u32), out: u32) -> u64 {
    let (width, height, format, count, hwnd) = desc;
    let format = if format::is_known(format) { format } else { format::B8G8R8A8_UNORM };
    let (cw, ch) = client_size(ctx, hwnd);
    let (width, height) = (if width == 0 { cw } else { width }, if height == 0 { ch } else { height });
    if !swap_chain_fits(width, height) {
        put_ptr(memory, out, 0);
        return DXGI_ERROR_INVALID_CALL;
    }
    let buffer = making(ctx, device_of(ctx, device), || back_buffer(ctx, memory, width, height, format));
    // The chain's reference on its device, given back with the chain.
    add_ref(ctx, device);
    let chain = SwapChain { device, hwnd, buffer, width, height, format, count, presents: 0, alpha: 0, surface: 0 };
    let va = new_object(ctx, memory, Object::SwapChain(chain));
    put_ptr(memory, out, va);
    S_OK
}

/// A swap chain no window shows, only DirectComposition (#206): for
/// the device (or its DXGI side) `device`, as the DXGI_SWAP_CHAIN_DESC1
/// at `desc_at` asks, into `out`.
fn composition_swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc_at: u32, out: u32) -> u64 {
    let Some(device) = device_of(ctx, device) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    let desc = bytes(memory, desc_at, 48);
    let (width, height) = (le32(&desc, 0), le32(&desc, 4));
    if width == 0 || height == 0 {
        put_ptr(memory, out, 0);
        return DXGI_ERROR_INVALID_CALL;
    }
    let hr = create_swap_chain(ctx, memory, device, (width, height, le32(&desc, 8), le32(&desc, 28), 0), out);
    let chain = get_ptr(memory, out);
    if let Some((Object::SwapChain(c), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&chain) {
        c.alpha = le32(&desc, 40);
    }
    hr
}

/// Show the back buffer in the window.
fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) -> u64 {
    let Some(Object::SwapChain(chain)) = object(ctx, this) else { return E_INVALIDARG };
    let Some(id) = resource_id(ctx, chain.buffer) else { return E_FAIL };
    if chain.hwnd == 0 {
        // A composition swap chain: its visuals' targets show it.
        if let Some((Object::SwapChain(chain), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
            chain.presents += 1;
        }
        composition::presented(ctx, this);
        return S_OK;
    }
    let picture = {
        let shared = ctx.shared.borrow();
        let Some(texture) = shared.ext.get::<State>().resources.get(&id).and_then(Resource::texture) else { return E_FAIL };
        pipeline::picture(texture)
    };
    show(ctx, memory, chain.hwnd, chain.width as i32, chain.height as i32, &picture, false);
    if let Some((Object::SwapChain(chain), _)) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&this) {
        chain.presents += 1;
    }
    S_OK
}

/// Draw a picture (0RGB; with `alpha`, premultiplied 0xAARRGGBB: a
/// DirectComposition target's, #288) into `hwnd`'s client area: through
/// a DC on it, or, for a window that shows in another process's (or is
/// one), as a frame for that process (`embed`, #206).
fn show(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32, width: i32, height: i32, picture: &[u32], alpha: bool) {
    if let Some((pid, target, x, y)) = crate::win32::embed::route(ctx, hwnd) {
        let frame = crate::win32::embed::Frame { target, source: hwnd, x, y, width, height, pixels: picture.to_vec(), alpha };
        crate::win32::embed::post(pid, frame);
        return;
    }
    let user = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let hdc = user(memory, "GetDC", &[hwnd]);
    if hdc != 0 {
        crate::win32::gdi::draw_frame_alpha(ctx, memory, hdc, width, height, picture, alpha);
        user(memory, "ReleaseDC", &[hwnd, hdc]);
    }
}

fn dxgi(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    match (kind, method) {
        (_, "GetParent") => {
            // (iid, &parent): the factory above an adapter, the adapter
            // above a device or output.
            let parent = match kind {
                Kind::Adapter | Kind::SwapChain => singleton(ctx, memory, Kind::Factory),
                Kind::DxgiDevice | Kind::Output => singleton(ctx, memory, Kind::Adapter),
                _ => {
                    put_ptr(memory, p(2), 0);
                    return E_NOINTERFACE;
                }
            };
            query(ctx, memory, parent, p(1), p(2))
        }
        (Kind::Factory, "EnumAdapters" | "EnumAdapters1") => {
            if p(1) != 0 {
                put_ptr(memory, p(2), 0);
                return DXGI_ERROR_NOT_FOUND;
            }
            let adapter = singleton(ctx, memory, Kind::Adapter);
            give(ctx, memory, p(2), adapter);
            S_OK
        }
        (Kind::Factory, "MakeWindowAssociation" | "RegisterOcclusionStatusWindow" | "RegisterStereoStatusWindow") => S_OK,
        (Kind::Factory, "GetWindowAssociation") => {
            put_ptr(memory, p(1), 0);
            S_OK
        }
        (Kind::Factory, "CreateSwapChain") => {
            // (device, desc, &swap chain)
            let Some(device) = device_of(ctx, p(1)) else { return E_INVALIDARG };
            let desc = swap_chain_desc(memory, p(2));
            create_swap_chain(ctx, memory, device, desc, p(3))
        }
        (Kind::Factory, "CreateSwapChainForHwnd") => {
            // (device, hwnd, desc1, fullscreen desc, output, &swap chain)
            let Some(device) = device_of(ctx, p(1)) else { return E_INVALIDARG };
            // DXGI_SWAP_CHAIN_DESC1: width, height, format, stereo,
            // samples (2), usage, buffer count, ...
            let desc = bytes(memory, p(3), 48);
            create_swap_chain(ctx, memory, device, (le32(&desc, 0), le32(&desc, 4), le32(&desc, 8), le32(&desc, 28), p(2)), p(6))
        }
        (Kind::Factory, "IsCurrent") => 1,
        (Kind::Factory, "IsWindowedStereoEnabled") => 0,
        (Kind::Factory, "CreateSoftwareAdapter") => {
            put_ptr(memory, p(2), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        // (device, desc1, output, &swap chain): a swap chain no window
        // shows, only a DirectComposition visual (#206).
        (Kind::Factory, "CreateSwapChainForComposition") => composition_swap_chain(ctx, memory, p(1), p(2), p(4)),
        (Kind::Factory, "CreateSwapChainForCoreWindow") => {
            put_ptr(memory, p(5), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        (Kind::Adapter, "EnumOutputs") => {
            if p(1) != 0 {
                put_ptr(memory, p(2), 0);
                return DXGI_ERROR_NOT_FOUND;
            }
            let output = singleton(ctx, memory, Kind::Output);
            give(ctx, memory, p(2), output);
            S_OK
        }
        (Kind::Adapter, "GetDesc" | "GetDesc1" | "GetDesc2") => {
            let version = match method {
                "GetDesc" => 0,
                "GetDesc1" => 1,
                _ => 2,
            };
            adapter_desc(memory, p(1), version);
            S_OK
        }
        // (iid, &user-mode driver version): Windows answers for the DXGI
        // and Direct3D 10 device interfaces (ANGLE asks with IDXGIDevice
        // and logs an error without it) and not for Direct3D 11's.
        (Kind::Adapter, "CheckInterfaceSupport") => {
            let iid = bytes(memory, p(1), 16);
            let known = [com::IDXGIDEVICE, "9b7e4c0f-342c-4106-a19f-4f2704f689f0"];
            if !known.iter().any(|g| iid == com::guid_bytes(g)) {
                return DXGI_ERROR_UNSUPPORTED;
            }
            if p(2) != 0 {
                let _ = memory.write_u64(p(2), DRIVER_VERSION);
            }
            S_OK
        }
        (Kind::Output, "GetDesc") => {
            let (w, h) = screen(ctx);
            // DXGI_OUTPUT_DESC: name, desktop rectangle, attached,
            // rotation, then the HMONITOR (a pointer).
            let _ = memory.write_bytes(p(1), &vec![0u8; 88 + ptr(memory) as usize]);
            write_wide(memory, p(1), "\\\\.\\DISPLAY1", 32);
            for (i, v) in [0, 0, w, h, 1, 1].iter().enumerate() {
                let _ = memory.write_u32(p(1) + 64 + i as u32 * 4, *v);
            }
            let _ = memory.write_ptr(p(1) + 88, 0x0001_0001);
            S_OK
        }
        (Kind::Output, "GetDisplayModeList") => {
            // (format, flags, &count, modes): the screen's mode.
            let (count_at, modes) = (p(3), p(4));
            if modes == 0 {
                let _ = memory.write_u32(count_at, 1);
            } else if u32_at(memory, count_at) >= 1 {
                let (w, h) = screen(ctx);
                for (i, v) in [w, h, 60, 1, p(1), 0, 0].iter().enumerate() {
                    let _ = memory.write_u32(modes + i as u32 * 4, *v);
                }
                let _ = memory.write_u32(count_at, 1);
            }
            S_OK
        }
        (Kind::Output, "FindClosestMatchingMode") => {
            let (w, h) = screen(ctx);
            let format = u32_at(memory, p(1) + 16);
            for (i, v) in [w, h, 60, 1, if format == 0 { format::B8G8R8A8_UNORM } else { format }, 0, 0].iter().enumerate() {
                let _ = memory.write_u32(p(2) + i as u32 * 4, *v);
            }
            S_OK
        }
        (Kind::Output, "WaitForVBlank") => {
            // Firefox's vertical-blank thread calls this in a loop as its
            // clock: it must wait for the (60 Hz) blank, as DwmFlush does,
            // or the thread spins a processor.
            // The blank is when DWM shows what was presented.
            composition::compose_due(ctx, memory, true);
            let now = ctx.shared.borrow().ticks();
            let wait = vblank_wait(now);
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("Sleep".into()), &[wait], 0);
            S_OK
        }
        (Kind::Output, "ReleaseOwnership") => S_OK,
        // IDXGIOutput1: DXGI_MODE_DESC1 has a Stereo BOOL after
        // DXGI_MODE_DESC's seven UINTs.
        (Kind::Output, "GetDisplayModeList1") => {
            let (count_at, modes) = (p(3), p(4));
            if modes == 0 {
                let _ = memory.write_u32(count_at, 1);
            } else if u32_at(memory, count_at) >= 1 {
                let (w, h) = screen(ctx);
                for (i, v) in [w, h, 60, 1, p(1), 0, 0, 0].iter().enumerate() {
                    let _ = memory.write_u32(modes + i as u32 * 4, *v);
                }
                let _ = memory.write_u32(count_at, 1);
            }
            S_OK
        }
        (Kind::Output, "FindClosestMatchingMode1") => {
            let (w, h) = screen(ctx);
            let format = u32_at(memory, p(1) + 16);
            for (i, v) in [w, h, 60, 1, if format == 0 { format::B8G8R8A8_UNORM } else { format }, 0, 0, 0].iter().enumerate() {
                let _ = memory.write_u32(p(2) + i as u32 * 4, *v);
            }
            S_OK
        }
        (Kind::Output, "DuplicateOutput" | "DuplicateOutput1") => {
            put_ptr(memory, if method == "DuplicateOutput" { p(2) } else { p(5) }, 0);
            DXGI_ERROR_UNSUPPORTED
        }
        // IDXGIOutput2, 3, 4 (#391): DirectComposition shows swap chains
        // as overlays of RGB formats; there are no YUV overlay planes, so
        // Firefox's video swap chains are BGRA.
        (Kind::Output, "SupportsOverlays") => 1,
        (Kind::Output, "CheckOverlaySupport") => {
            // (format, device, &DXGI_OVERLAY_SUPPORT_FLAG): DIRECT, SCALING.
            let flags = if matches!(p(1), format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM) { 1 | 2 } else { 0 };
            let _ = memory.write_u32(p(3), flags);
            S_OK
        }
        (Kind::Output, "CheckOverlayColorSpaceSupport") => {
            // (format, colour space, device, &flags): sRGB (G22 P709) BGRA.
            let flags = u32::from(matches!(p(1), format::B8G8R8A8_UNORM | format::R8G8B8A8_UNORM) && p(2) == 0);
            let _ = memory.write_u32(p(4), flags);
            S_OK
        }
        // IDXGIOutput6: DXGI_OUTPUT_DESC1 is DXGI_OUTPUT_DESC, then bits
        // per colour, colour space, the primaries, white point and
        // luminances: an 8-bit sRGB monitor.
        (Kind::Output, "GetDesc1") => {
            let (w, h) = screen(ctx);
            let at = p(1);
            // DXGI_OUTPUT_DESC1: DXGI_OUTPUT_DESC (its HMONITOR a
            // pointer), then BitsPerColor, ColorSpace and eleven floats:
            // 144 bytes for a 32-bit program, which has it on its stack
            // with a /GS cookie right after (#391).
            let after = 88 + ptr(memory);
            let _ = memory.write_bytes(at, &vec![0u8; after as usize + 52]);
            write_wide(memory, at, "\\\\.\\DISPLAY1", 32);
            for (i, v) in [0, 0, w, h, 1, 1].iter().enumerate() {
                let _ = memory.write_u32(at + 64 + i as u32 * 4, *v);
            }
            let _ = memory.write_ptr(at + 88, 0x0001_0001);
            let _ = memory.write_u32(at + after, 8);
            let _ = memory.write_u32(at + after + 4, 0);
            for (i, v) in [0.64f32, 0.33, 0.30, 0.60, 0.15, 0.06, 0.3127, 0.3290, 0.5, 270.0, 270.0].iter().enumerate() {
                let _ = memory.write_u32(at + after + 8 + i as u32 * 4, v.to_bits());
            }
            S_OK
        }
        // (&DXGI_HARDWARE_COMPOSITION_SUPPORT_FLAGS): composition scales
        // in full screen and windowed.
        (Kind::Output, "CheckHardwareCompositionSupport") => {
            let _ = memory.write_u32(p(1), 1 | 2);
            S_OK
        }
        (Kind::Output, _) => E_NOTIMPL,
        (Kind::DxgiDevice, "GetAdapter") => {
            let adapter = singleton(ctx, memory, Kind::Adapter);
            give(ctx, memory, p(1), adapter);
            S_OK
        }
        (Kind::DxgiDevice, "CreateSurface") => E_NOTIMPL,
        (Kind::DxgiDevice, "QueryResourceResidency" | "SetGPUThreadPriority" | "SetMaximumFrameLatency") => S_OK,
        (Kind::DxgiDevice, "GetGPUThreadPriority") => {
            let _ = memory.write_u32(p(1), 0);
            S_OK
        }
        (Kind::DxgiDevice, "GetMaximumFrameLatency") => {
            let _ = memory.write_u32(p(1), 3);
            S_OK
        }
        // Memory is never taken back from an offered resource.
        (Kind::DxgiDevice, "OfferResources" | "Trim") => S_OK,
        // (count, resources, &discarded[count]): none was discarded.
        (Kind::DxgiDevice, "ReclaimResources") => {
            if p(3) != 0 {
                for i in 0..p(1).min(4096) {
                    let _ = memory.write_u32(p(3) + 4 * i, 0);
                }
            }
            S_OK
        }
        // (event): set once the work queued so far is done. Every draw has
        // run by the time its call returns, so now. Firefox's GPU process
        // waits for it (INFINITE) after each frame, and called it on the
        // null pointer the refused QueryInterface left (#206).
        (Kind::DxgiDevice, "EnqueueSetEvent") => {
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("SetEvent".into()), &[p(1)], 0);
            S_OK
        }
        (Kind::SwapChain, _) => swap_chain(ctx, memory, method, this, a),
        _ => {
            if trace() {
                eprintln!("[d3d] {kind:?}.{method}: not implemented");
            }
            E_NOTIMPL
        }
    }
}

fn swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(Object::SwapChain(chain)) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        "GetDevice" => query(ctx, memory, chain.device, p(1), p(2)),
        "Present" | "Present1" => present(ctx, memory, this),
        "GetBuffer" => {
            if p(1) != 0 {
                put_ptr(memory, p(3), 0);
                return DXGI_ERROR_INVALID_CALL;
            }
            query(ctx, memory, chain.buffer, p(2), p(3))
        }
        "SetFullscreenState" => {
            if p(1) != 0 {
                0x887A_0022 // DXGI_ERROR_NOT_CURRENTLY_AVAILABLE
            } else {
                S_OK
            }
        }
        "GetFullscreenState" => {
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), 0);
            }
            put_ptr(memory, p(2), 0);
            S_OK
        }
        "GetDesc" => {
            // The window (and what follows it) at 48 for a 64-bit
            // program, at 44 for a 32-bit one.
            let wide = ptr(memory) == 8;
            let mut desc = vec![0u8; if wide { 72 } else { 60 }];
            for (i, v) in [chain.width, chain.height, 60, 1, chain.format, 0, 0, 1, 0, 0x20, chain.count.max(1)].iter().enumerate() {
                desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let window = if wide { 48 } else { 44 };
            desc[window..window + 4].copy_from_slice(&chain.hwnd.to_le_bytes());
            let windowed = window + ptr(memory) as usize;
            desc[windowed..windowed + 4].copy_from_slice(&1u32.to_le_bytes());
            let _ = memory.write_bytes(p(1), &desc);
            S_OK
        }
        "GetDesc1" => {
            let mut desc = vec![0u8; 48];
            for (i, v) in [chain.width, chain.height, chain.format, 0, 1, 0, 0x20, chain.count.max(1)].iter().enumerate() {
                desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            let _ = memory.write_bytes(p(1), &desc);
            S_OK
        }
        "GetHwnd" => {
            put_ptr(memory, p(1), chain.hwnd);
            S_OK
        }
        "ResizeBuffers" => {
            // (count, width, height, format, flags): 0 keeps (or, for the
            // size, follows the window).
            let (cw, ch) = client_size(ctx, chain.hwnd);
            let width = if p(2) == 0 { cw } else { p(2) };
            let height = if p(3) == 0 { ch } else { p(3) };
            let format = if p(4) == 0 || !format::is_known(p(4)) { chain.format } else { p(4) };
            if !swap_chain_fits(width, height) {
                return DXGI_ERROR_INVALID_CALL;
            }
            if let Some(id) = resource_id(ctx, chain.buffer) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(resource) = shared.ext.get_mut::<State>().resources.get_mut(&id) {
                    resource.data = Data::Texture(Texture::new(format, width, height, 1, 1, 1));
                }
                if let Some((Object::Resource { desc, .. }, _)) = shared.ext.get_mut::<State>().objects.get_mut(&chain.buffer) {
                    desc[0..4].copy_from_slice(&width.to_le_bytes());
                    desc[4..8].copy_from_slice(&height.to_le_bytes());
                    desc[16..20].copy_from_slice(&format.to_le_bytes());
                }
                if let Some((Object::SwapChain(c), _)) = shared.ext.get_mut::<State>().objects.get_mut(&this) {
                    c.width = width;
                    c.height = height;
                    c.format = format;
                    if p(1) != 0 {
                        c.count = p(1);
                    }
                }
            }
            S_OK
        }
        "ResizeTarget" | "SetBackgroundColor" | "SetRotation" => S_OK,
        "GetContainingOutput" | "GetRestrictToOutput" => {
            let output = singleton(ctx, memory, Kind::Output);
            give(ctx, memory, p(1), output);
            S_OK
        }
        "GetFrameStatistics" => DXGI_ERROR_FRAME_STATISTICS_DISJOINT,
        "GetLastPresentCount" => {
            let _ = memory.write_u32(p(1), chain.presents);
            S_OK
        }
        "GetFullscreenDesc" => {
            let _ = memory.write_bytes(p(1), &[0u8; 28]);
            let _ = memory.write_u32(p(1) + 24, 1);
            S_OK
        }
        "IsTemporaryMonoSupported" => 0,
        "GetBackgroundColor" | "GetRotation" | "GetCoreWindow" => E_NOTIMPL,
        // IDXGISwapChain2, 3, 4 (#391): Firefox's DCSurfaceVideo sets its
        // video swap chain's colour space.
        "SetSourceSize" | "SetMaximumFrameLatency" | "SetMatrixTransform" | "SetHDRMetaData" => S_OK,
        "GetSourceSize" => {
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), chain.width);
            }
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), chain.height);
            }
            S_OK
        }
        "GetMaximumFrameLatency" => {
            if p(1) != 0 {
                let _ = memory.write_u32(p(1), 1);
            }
            S_OK
        }
        "GetFrameLatencyWaitableObject" => 0,
        "GetMatrixTransform" => DXGI_ERROR_INVALID_CALL,
        "GetCurrentBackBufferIndex" => 0,
        // (colour space, &DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG):
        // PRESENT for the ones composition knows.
        "CheckColorSpaceSupport" => {
            if p(2) != 0 {
                let _ = memory.write_u32(p(2), u32::from(super::video::ColorSpace::from_dxgi(p(1)).is_some()));
            }
            S_OK
        }
        "SetColorSpace1" => if super::video::ColorSpace::from_dxgi(p(1)).is_some() { S_OK } else { E_INVALIDARG },
        // (count, width, height, format, flags, node masks, queues): as
        // ResizeBuffers.
        "ResizeBuffers1" => swap_chain(ctx, memory, "ResizeBuffers", this, &a[..a.len().min(6)]),
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::nt6::testing::{x64, x86, Sparse};

    #[test]
    fn its_dll_name_is_lowered_without_allocating() {
        // As the core's dispatch looks DLL names up (#390): every system
        // call asks whether D3D11 handles it.
        assert_eq!(crate::kernel::sized::TestHeap::counted(|| handles("D3D11.DLL", "D3D_Context_Draw")), (true, 0));
    }

    fn qi(ctx: &ApiContext, m: &mut Sparse, this: u32, iid: &str) -> (u64, u32) {
        let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
        let hr = call(ctx, m, "D3D_Texture2D_QueryInterface", &[u64::from(this), 0x9000, 0x9100]).unwrap().wide.unwrap();
        (hr, get_ptr(m, 0x9100))
    }

    #[test]
    fn the_adapter_reports_its_driver_version_for_the_dxgi_device_only() {
        let (ctx, mut m) = x64();
        let adapter = singleton(&ctx, &mut m, Kind::Adapter);
        let mut check = |iid: &str| {
            let _ = m.write_bytes(0x9000, &com::guid_bytes(iid));
            let _ = m.write_u64(0x9100, 0);
            let hr = call(&ctx, &mut m, "D3D_Adapter_CheckInterfaceSupport", &[u64::from(adapter), 0x9000, 0x9100]).unwrap().wide.unwrap();
            (hr, m.read_u64(0x9100).unwrap_or(0))
        };
        assert_eq!(check(com::IDXGIDEVICE), (S_OK, DRIVER_VERSION));
        assert_eq!(check(com::ID3D11DEVICE).0, DXGI_ERROR_UNSUPPORTED);
    }

    #[test]
    fn textures_and_swap_chains_past_what_may_be_made_are_refused() {
        // #351: CreateTexture2D took 16384 x 16384 x 2048 slices and
        // made every level at once; CreateTexture3D 16384 a side; a swap
        // chain any u32 size.
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let texture = |m: &mut Sparse, kind: &str, fields: &[u32]| {
            let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = m.write_bytes(0x8000, &bytes);
            let _ = m.write_u64(0x8100, 0xDEAD);
            let hr = call(&ctx, m, &format!("D3D_Device_Create{kind}"), &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
            (hr, get_ptr(m, 0x8100))
        };
        let rgba = format::R8G8B8A8_UNORM;
        assert_eq!(texture(&mut m, "Texture2D", &[64, 64, 1, 1, rgba, 1, 0, 0, 0x28, 0, 0]).0, S_OK);
        assert_eq!(texture(&mut m, "Texture2D", &[16384, 16384, 1, 2048, rgba, 1, 0, 0, 0x28, 0, 0]), (E_OUTOFMEMORY, 0));
        assert_eq!(texture(&mut m, "Texture3D", &[4096, 4096, 4, 1, rgba, 0, 0x28, 0, 0]), (E_INVALIDARG, 0));
        let factory = singleton(&ctx, &mut m, Kind::Factory);
        let chain = |m: &mut Sparse, width: u32, height: u32| {
            let mut desc = vec![0u8; 48];
            desc[0..4].copy_from_slice(&width.to_le_bytes());
            desc[4..8].copy_from_slice(&height.to_le_bytes());
            desc[8..12].copy_from_slice(&rgba.to_le_bytes());
            desc[28..32].copy_from_slice(&2u32.to_le_bytes());
            let _ = m.write_bytes(0x8000, &desc);
            let _ = m.write_u64(0x8100, 0xDEAD);
            let hr = call(&ctx, m, "D3D_Factory_CreateSwapChainForHwnd", &[u64::from(factory), u64::from(device), 0, 0x8000, 0, 0, 0x8100]).unwrap().wide.unwrap();
            (hr, get_ptr(m, 0x8100))
        };
        assert_eq!(chain(&mut m, 0x10_0000, 0x10_0000), (DXGI_ERROR_INVALID_CALL, 0));
        assert_eq!(chain(&mut m, 32, 32).0, S_OK);
    }

    #[test]
    fn a_blob_is_made_in_the_programs_heap_or_not_at_all() {
        // #351: D3DCreateBlob(0xFFFFFFFF) made a buffer of 4 GiB to copy.
        let (ctx, mut m) = x64();
        let _ = m.write_u64(0x8100, 0xDEAD);
        assert_eq!(call(&ctx, &mut m, "D3DCreateBlob", &[0xFFFF_FFFF, 0x8100]).unwrap().wide.unwrap(), E_OUTOFMEMORY);
        assert_eq!(get_ptr(&mut m, 0x8100), 0);
        assert_eq!(call(&ctx, &mut m, "D3DCreateBlob", &[64, 0x8100]).unwrap().wide.unwrap(), S_OK);
        let blob = get_ptr(&mut m, 0x8100);
        assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, data }) if data != 0));
    }

    #[test]
    fn direct3d_and_the_compilers_exports_reach_it_through_the_dll_registry() {
        // Direct3D 11 registers with the core (#401), and with it the D3D
        // compiler DLL's exports (their blobs are this device's objects;
        // the compiler itself, `d3dcompiler`, has no DLL entry of its
        // own). A 32-bit program's call runs the 64-bit code, popping its
        // own stack slots; a 64-bit one's goes with the other leaves; the
        // COM methods are entry points of every process image.
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let import = |name: &str| ImportName::ByName(name.into());
        for (dll, name, slots) in [
            ("d3dcompiler_47.dll", "D3DCompile", 11),
            ("D3DCompiler_43.dll", "D3DCreateBlob", 2),
            ("d3d11.dll", "D3D11CreateDevice", 10),
            ("dxgi.dll", "CreateDXGIFactory1", 2),
            ("dcomp.dll", "DCompositionCreateDevice", 3),
        ] {
            assert_eq!(crate::win32::arg_count(dll, &import(name)), Some(slots), "{dll}!{name}");
        }
        // The compiler DLL is not the device's: its D3D11CreateDevice is no leaf's.
        assert_eq!(crate::win32::dlls::registry::wide32_arg_count("d3dcompiler_47.dll", &import("D3D11CreateDevice")), None);

        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let outcome = SystemCalls::call(&ctx, &mut m, "d3dcompiler_47.dll", &import("D3DCreateBlob"), &Args::narrow(&[64, 0x8100]), 0).unwrap();
        assert_eq!((u64::from(outcome.value), outcome.arg_count), (S_OK, 2));
        let blob = m.read_u32(0x8100).unwrap();
        assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, .. })));

        let (ctx, mut m) = x64();
        assert_eq!(crate::win32::x64::arg_count(&ctx, "d3dcompiler_47.dll", &import("D3DCreateBlob")), Some(2));
        assert_eq!(crate::win32::x64::arg_count(&ctx, "d3d11.dll", &import("D3D11CreateDevice")), Some(10));
        let outcome = SystemCalls::call(&ctx, &mut m, "d3dcompiler_47.dll", &import("D3DCreateBlob"), &Args::from_wide(&[64, 0x8100], true), 0).unwrap();
        assert_eq!(outcome.wide, Some(S_OK));
        let blob = get_ptr(&mut m, 0x8100);
        assert!(matches!(object(&ctx, blob), Some(Object::Blob { size: 64, .. })));
        assert!(crate::win32::entry_points().iter().any(|(dll, name)| dll == "d3d11.dll" && name.starts_with("D3D_Device_")));
    }

    #[test]
    fn d3d_disassemble_returns_the_listing_with_the_comments_asked_for() {
        // #376: a one-line summary was all D3DDisassemble gave.
        let (ctx, mut m) = x64();
        let code = include_bytes!("../../../../otw-shader/src/dxbc/testdata/ps_colour.dxbc");
        let _ = m.write_bytes(0x8000, code);
        let _ = m.write_bytes(0x8800, b"from a test\0");
        let _ = m.write_u64(0x8F00, 0xDEAD);
        let args = [0x8000, code.len() as u64, 0x44, 0x8800, 0x8F00];
        assert_eq!(call(&ctx, &mut m, "D3DDisassemble", &args).unwrap().wide.unwrap(), S_OK);
        let blob = get_ptr(&mut m, 0x8F00);
        let Some(Object::Blob { data, size }) = object(&ctx, blob) else { panic!("no blob") };
        let text = bytes(&mut m, data, size as usize);
        assert_eq!(text, b"// from a test\nps_4_0\ndcl_output o0.xyzw\ndcl_input_ps linear v1.xyzw\n  0: mov o0.xyzw, v1.xyzw\n  1: ret\n\0");
        let _ = m.write_bytes(0x8000, b"DXBCjunk");
        assert_eq!(call(&ctx, &mut m, "D3DDisassemble", &[0x8000, 8, 0, 0, 0x8F00]).unwrap().wide.unwrap(), E_FAIL);
        assert_eq!(get_ptr(&mut m, 0x8F00), 0);
    }

    #[test]
    fn views_bound_past_a_stages_slots_are_ignored() {
        // #351: PSSetShaderResources(0xFFFFFFF0, 1, ...) grew the stage's
        // slots to 4 Gi.
        let (ctx, mut m) = x64();
        let (_, context) = create_device(&ctx, &mut m, 0);
        let _ = m.write_u64(0x8000, 0);
        let set = |m: &mut Sparse, start: u32| call(&ctx, m, "D3D_Context_PSSetShaderResources", &[u64::from(context), u64::from(start), 1, 0x8000]);
        set(&mut m, 5);
        set(&mut m, 0xFFFF_FFF0);
        set(&mut m, 128);
        assert_eq!(with_pipeline(&ctx, context, |pl| pl.ps.resources.len()), Some(6));
        let mut views = Vec::new();
        assert!(set_uavs(&ctx, &mut m, context, "CSUnorderedAccessViews", 0xFFFF_FFF0, 1, 0x8000, 0).is_empty());
        bind_uavs(&mut views, set_uavs(&ctx, &mut m, context, "CSUnorderedAccessViews", 3, 1, 0x8000, 0));
        assert_eq!(views.len(), 4);
    }

    #[test]
    fn a_texture_has_a_dxgi_side_with_a_share_handle() {
        // ANGLE's pbuffer: the offscreen texture's IDXGIResource, for
        // GetSharedHandle; OpenSharedResource gives the texture back.
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 7, desc: vec![0; 44] });
        let (hr, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE);
        assert_eq!(hr, S_OK);
        assert_ne!(side, texture);
        assert!(matches!(object(&ctx, side), Some(Object::DxgiResource { resource }) if resource == texture));
        let method = |name: &str| format!("{}{name}", com::prefix(Kind::DxgiResource));
        let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
        assert_eq!(value(&mut m, "GetSharedHandle", &[u64::from(side), 0x9200]), S_OK);
        let handle = get_ptr(&mut m, 0x9200);
        assert_eq!(handle, texture);
        // Back from the DXGI side, and from the handle.
        let (hr, back) = qi(&ctx, &mut m, side, com::ID3D11TEXTURE2D);
        assert_eq!((hr, back), (S_OK, texture));
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
        let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource", &[u64::from(device), u64::from(handle), 0x9000, 0x9300]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9300)), (S_OK, texture));
        // The side holds the texture: releasing it lets the texture go
        // once the texture's own references are gone (1 + 1 + 1 given out).
        assert_eq!(value(&mut m, "Release", &[u64::from(side)]), 0);
        assert!(object(&ctx, side).is_none());
        let refs = ctx.shared.borrow().ext.get::<State>().objects.get(&texture).map(|(_, r)| *r);
        assert_eq!(refs, Some(3));
    }

    #[test]
    fn a_texture_shared_with_a_keyed_mutex_has_one_that_is_always_free() {
        // Firefox's compositor checks texture sharing with a
        // D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX texture and uses its
        // IDXGIKeyedMutex without checking the QueryInterface (#192).
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        // D3D11Checks' texture: D3D11_TEXTURE2D_DESC field by field, 32x32
        // B8G8R8A8, render target and shader resource, MiscFlags
        // SHARED_NTHANDLE | SHARED_KEYEDMUTEX.
        let create = |m: &mut Sparse, misc: u32| {
            let fields = [32u32, 32, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, misc];
            let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = m.write_bytes(0x8000, &bytes);
            let hr = call(&ctx, m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
            assert_eq!(hr, S_OK);
            get_ptr(m, 0x8100)
        };
        let texture = create(&mut m, 0x800 | MISC_SHARED_KEYEDMUTEX);
        let (hr, lock) = qi(&ctx, &mut m, texture, com::IDXGIKEYEDMUTEX);
        assert_eq!(hr, S_OK);
        assert!(matches!(object(&ctx, lock), Some(Object::KeyedMutex { resource }) if resource == texture));
        let method = |name: &str| format!("{}{name}", com::prefix(Kind::KeyedMutex));
        let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
        // Acquired with any key, at once, and released.
        assert_eq!(value(&mut m, "AcquireSync", &[u64::from(lock), 0, 10_000]), S_OK);
        assert_eq!(value(&mut m, "ReleaseSync", &[u64::from(lock), 1]), S_OK);
        assert_eq!(value(&mut m, "AcquireSync", &[u64::from(lock), 1, 0]), S_OK);
        // Its device, and the texture back from it.
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE));
        assert_eq!(value(&mut m, "GetDevice", &[u64::from(lock), 0x9000, 0x9400]), S_OK);
        assert_eq!(get_ptr(&mut m, 0x9400), device);
        let (hr, back) = qi(&ctx, &mut m, lock, com::ID3D11TEXTURE2D);
        assert_eq!((hr, back), (S_OK, texture));
        assert_eq!(value(&mut m, "Release", &[u64::from(lock)]), 0);
        assert!(object(&ctx, lock).is_none());

        // A texture made without the flag has no lock.
        let plain = create(&mut m, 0x2); // SHARED
        assert_eq!(qi(&ctx, &mut m, plain, com::IDXGIKEYEDMUTEX), (E_NOINTERFACE, 0));
    }

    #[test]
    fn a_device_has_a_multithread_lock_that_keeps_its_flag() {
        // Firefox asks its devices for ID3D10Multithread and protects
        // them (#192).
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let ask = |m: &mut Sparse| {
            let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D10MULTITHREAD));
            let hr = call(&ctx, m, "D3D_Device_QueryInterface", &[u64::from(device), 0x9000, 0x9100]).unwrap().wide.unwrap();
            (hr, get_ptr(m, 0x9100))
        };
        let (hr, lock) = ask(&mut m);
        assert_eq!(hr, S_OK);
        assert!(matches!(object(&ctx, lock), Some(Object::Multithread { device: d, .. }) if d == device));
        let method = |name: &str| format!("{}{name}", com::prefix(Kind::Multithread));
        let value = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &method(name), args).unwrap().wide.unwrap();
        assert_eq!(value(&mut m, "SetMultithreadProtected", &[u64::from(lock), 1]), 0, "was off");
        assert_eq!(value(&mut m, "GetMultithreadProtected", &[u64::from(lock)]), 1);
        value(&mut m, "Enter", &[u64::from(lock)]);
        value(&mut m, "Leave", &[u64::from(lock)]);
        // The same lock again, and the device back from it.
        assert_eq!(ask(&mut m), (S_OK, lock));
        // Let go of entirely and asked for again: still protected (#391).
        let release = |m: &mut Sparse| value(m, "Release", &[u64::from(lock)]);
        while release(&mut m) > 0 {}
        let (_, again) = ask(&mut m);
        assert_eq!(value(&mut m, "GetMultithreadProtected", &[u64::from(again)]), 1);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE));
        let hr = call(&ctx, &mut m, "D3D_Multithread_QueryInterface", &[u64::from(lock), 0x9000, 0x9200]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9200)), (S_OK, device));
    }

    #[test]
    fn a_child_of_one_of_several_devices_knows_its_own() {
        // Firefox makes a compositor device and a content device; ANGLE
        // refuses a swap chain's back buffer whose GetDevice is not its
        // device (EGL_BAD_PARAMETER, "Texture's device does not match"),
        // and WebRender fell back to software (#192).
        let (ctx, mut m) = x64();
        let (first, _) = create_device(&ctx, &mut m, 0);
        let (second, _) = create_device(&ctx, &mut m, 0);
        let get_device = |m: &mut Sparse, kind: Kind, child: u32| {
            let _ = m.write_u64(0x9500, 0);
            call(&ctx, m, &format!("{}GetDevice", com::prefix(kind)), &[u64::from(child), 0x9500]).unwrap();
            get_ptr(m, 0x9500)
        };
        for device in [first, second, first] {
            let fields = [8u32, 8, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, 0];
            let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
            let _ = m.write_bytes(0x8000, &bytes);
            let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
            assert_eq!(hr, S_OK);
            let texture = get_ptr(&mut m, 0x8100);
            assert_eq!(get_device(&mut m, Kind::Texture2D, texture), device);
            // Its views are the device's too.
            let hr = call(&ctx, &mut m, "D3D_Device_CreateRenderTargetView", &[u64::from(device), u64::from(texture), 0, 0x8200]).unwrap().wide.unwrap();
            assert_eq!(hr, S_OK);
            let view = get_ptr(&mut m, 0x8200);
            assert_eq!(get_device(&mut m, Kind::RenderTargetView, view), device);
        }
        // A swap chain made for the second device: its back buffer.
        let hr = create_swap_chain(&ctx, &mut m, second, (64, 32, format::B8G8R8A8_UNORM, 1, 0), 0x8300);
        assert_eq!(hr, S_OK);
        let chain = get_ptr(&mut m, 0x8300);
        let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
        assert_eq!(get_device(&mut m, Kind::Texture2D, c.buffer), second);
    }

    #[test]
    fn view_descriptions_come_back_at_their_own_size() {
        // ANGLE's GetRTVSubresourceIndex reads an RTV's description into
        // a 20-byte D3D11_RENDER_TARGET_VIEW_DESC on its stack; 24 bytes
        // overwrote the stack cookie behind it (#192).
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let fields = [16u32, 16, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28 | 0x80, 0, 0];
        let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = m.write_bytes(0x8000, &bytes);
        let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(device), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let texture = get_ptr(&mut m, 0x8100);
        for (create, kind, size) in [
            ("D3D_Device_CreateRenderTargetView", Kind::RenderTargetView, 20),
            ("D3D_Device_CreateShaderResourceView", Kind::ShaderResourceView, 24),
            ("D3D_Device_CreateDepthStencilView", Kind::DepthStencilView, 24),
            ("D3D_Device_CreateUnorderedAccessView", Kind::UnorderedAccessView, 20),
        ] {
            // Texture2D views of mip 0 (DSV: dimension 3, flags 0).
            let dimension: u32 = if kind == Kind::DepthStencilView { 3 } else { 4 };
            let format = if kind == Kind::DepthStencilView { format::D24_UNORM_S8_UINT } else { format::B8G8R8A8_UNORM };
            let mut desc = format.to_le_bytes().to_vec();
            desc.extend(dimension.to_le_bytes());
            desc.resize(size, 0);
            if kind == Kind::ShaderResourceView {
                desc[12..16].copy_from_slice(&1u32.to_le_bytes()); // MipLevels
            }
            let _ = m.write_bytes(0x8200, &desc);
            let hr = call(&ctx, &mut m, create, &[u64::from(device), u64::from(texture), 0x8200, 0x8300]).unwrap().wide.unwrap();
            assert_eq!(hr, S_OK, "{create}");
            let view = get_ptr(&mut m, 0x8300);
            let _ = m.write_bytes(0x8400, &[0xCC; 32]);
            let get = format!("{}GetDesc", com::prefix(kind));
            call(&ctx, &mut m, &get, &[u64::from(view), 0x8400]).unwrap();
            let back = m.read_bytes(0x8400, 32).unwrap();
            assert_eq!(&back[..size], &desc[..], "{kind:?}");
            assert!(back[size..].iter().all(|&b| b == 0xCC), "{kind:?} wrote past its {size} bytes");
        }
    }

    #[test]
    fn a_shared_handle_opens_the_texture_on_device1() {
        // D3D11Checks::DoesTextureSharingWork: IDXGIResource1's
        // CreateSharedHandle, then ID3D11Device1::OpenSharedResource1
        // (#192).
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 7, desc: vec![0; 44] });
        let (hr, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE1);
        assert_eq!(hr, S_OK);
        let side_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiResource)), args).unwrap().wide.unwrap();
        assert_eq!(side_call(&mut m, "CreateSharedHandle", &[u64::from(side), 0, 0x8000_0000 | 1, 0, 0x9200]), S_OK);
        let handle = get_ptr(&mut m, 0x9200);
        assert_ne!(handle, 0);
        // The device answers as ID3D11Device1, itself.
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11DEVICE1));
        let hr = call(&ctx, &mut m, "D3D_Device_QueryInterface", &[u64::from(device), 0x9000, 0x9300]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9300)), (S_OK, device));
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11RESOURCE));
        let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(device), u64::from(handle), 0x9000, 0x9400]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9400)), (S_OK, texture));
        // A handle it did not give out opens nothing.
        let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(device), 0x1234, 0x9000, 0x9400]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9400)), (E_INVALIDARG, 0));
    }

    #[test]
    fn get_shader_hands_back_the_class_instances_set_with_it() {
        let (ctx, mut m) = x64();
        let (_, context) = create_device(&ctx, &mut m, 0);
        let instance = |m: &mut Sparse, name: &str| {
            let i = ClassInstance { linkage: 0, name: name.into(), index: 0, type_name: name.into(), data: [0; 4], created: false };
            new_object(&ctx, m, Object::ClassInstance(i))
        };
        let (a, b) = (instance(&mut m, "Lambert"), instance(&mut m, "Phong"));
        let refs = |va: u32| ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(_, r)| *r);
        let method = |m: &mut Sparse, name: &str, args: &[u64]| {
            call(&ctx, m, &format!("{}{name}", com::prefix(Kind::Context)), args).unwrap().wide.unwrap()
        };
        // Slot 1 left empty.
        put_ptr(&mut m, 0x9400, a);
        put_ptr(&mut m, 0x9408, 0);
        put_ptr(&mut m, 0x9410, b);
        method(&mut m, "PSSetShader", &[u64::from(context), 0, 0x9400, 3]);
        // The context holds each one.
        assert_eq!((refs(a), refs(b)), (Some(2), Some(2)));
        // Room for four: all three slots, the instances with a reference.
        let _ = m.write_u32(0x9700, 4);
        method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
        assert_eq!(m.read_u32(0x9700), Some(3));
        assert_eq!([0, 8, 16].map(|o| get_ptr(&mut m, 0x9600 + o)), [a, 0, b]);
        assert_eq!((refs(a), refs(b)), (Some(3), Some(3)));
        // Room for one: the first; the count is still all of them.
        put_ptr(&mut m, 0x9608, 0xdead);
        let _ = m.write_u32(0x9700, 1);
        method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
        assert_eq!(m.read_u32(0x9700), Some(3));
        assert_eq!((get_ptr(&mut m, 0x9600), get_ptr(&mut m, 0x9608)), (a, 0xdead));
        assert_eq!((refs(a), refs(b)), (Some(4), Some(3)));
        // No array: just the count.
        let _ = m.write_u32(0x9700, 0);
        method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0, 0x9700]);
        assert_eq!(m.read_u32(0x9700), Some(3));
        // Another stage has none; setting the shader without instances
        // clears them.
        method(&mut m, "VSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
        assert_eq!(m.read_u32(0x9700), Some(0));
        method(&mut m, "PSSetShader", &[u64::from(context), 0, 0, 0]);
        let _ = m.write_u32(0x9700, 4);
        method(&mut m, "PSGetShader", &[u64::from(context), 0x9500, 0x9600, 0x9700]);
        assert_eq!(m.read_u32(0x9700), Some(0));
        // ...and lets go of the instances it held.
        assert_eq!((refs(a), refs(b)), (Some(3), Some(2)));
    }

    fn context_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, &format!("{}{name}", com::prefix(Kind::Context)), args).unwrap().wide.unwrap()
    }

    fn refs_of(ctx: &ApiContext, va: u32) -> Option<u32> {
        ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(_, r)| *r)
    }

    /// IUnknown's methods (the same for every kind).
    fn value_of(ctx: &ApiContext, m: &mut Sparse, this: u32, method: &str) -> u64 {
        call(ctx, m, &format!("{}{method}", com::prefix(Kind::VertexShader)), &[u64::from(this)]).unwrap().wide.unwrap()
    }

    fn shader(ctx: &ApiContext, m: &mut Sparse, kind: Kind) -> u32 {
        new_object(ctx, m, Object::Shader(kind, None, None))
    }

    #[test]
    fn a_shader_released_after_binding_comes_back_from_get_shader() {
        // The common pattern: create, bind, Release at once.
        let (ctx, mut m) = x64();
        let (_, context) = create_device(&ctx, &mut m, 0);
        let vs = shader(&ctx, &mut m, Kind::VertexShader);
        context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(vs), 0, 0]);
        assert_eq!(refs_of(&ctx, vs), Some(2));
        assert_eq!(value_of(&ctx, &mut m, vs, "Release"), 1);
        context_call(&ctx, &mut m, "VSGetShader", &[u64::from(context), 0x9500, 0, 0]);
        assert_eq!(get_ptr(&mut m, 0x9500), vs);
        assert_eq!(refs_of(&ctx, vs), Some(2));
        // The Get's reference given back, then the slot rebound: gone.
        assert_eq!(value_of(&ctx, &mut m, vs, "Release"), 1);
        let other = shader(&ctx, &mut m, Kind::VertexShader);
        context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(other), 0, 0]);
        assert_eq!(refs_of(&ctx, vs), None);
        assert_eq!(refs_of(&ctx, other), Some(2));
        // Bound again in its own slot: no change.
        context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(other), 0, 0]);
        assert_eq!(refs_of(&ctx, other), Some(2));
    }

    #[test]
    fn every_slot_kind_holds_what_is_bound_until_unbound() {
        let (ctx, mut m) = x64();
        let (_, context) = create_device(&ctx, &mut m, 0);
        let c = u64::from(context);
        let buffer = |m: &mut Sparse| new_object(&ctx, m, Object::Resource { kind: Kind::Buffer, id: 0, desc: vec![0; 24] });
        let (cb, vb, ib, so) = (buffer(&mut m), buffer(&mut m), buffer(&mut m), buffer(&mut m));
        let layout = new_object(&ctx, &mut m, Object::InputLayout(Arc::new(Vec::new())));
        let blend = new_object(&ctx, &mut m, Object::Blend(BlendState::default(), Vec::new()));
        let depth = new_object(&ctx, &mut m, Object::DepthStencil(DepthStencilState::default(), Vec::new()));
        let raster = new_object(&ctx, &mut m, Object::Rasterizer(RasterizerState::default(), Vec::new()));
        let sampler = new_object(&ctx, &mut m, Object::Sampler(Sampler::default(), Vec::new()));
        let all = [cb, sampler, vb, ib, layout, so, blend, depth, raster];
        let bind = |m: &mut Sparse| {
            put_ptr(m, 0x9400, cb);
            context_call(&ctx, m, "PSSetConstantBuffers", &[c, 2, 1, 0x9400]);
            put_ptr(m, 0x9400, sampler);
            context_call(&ctx, m, "DSSetSamplers", &[c, 0, 1, 0x9400]);
            put_ptr(m, 0x9400, vb);
            let _ = m.write_u32(0x9410, 16);
            let _ = m.write_u32(0x9420, 0);
            context_call(&ctx, m, "IASetVertexBuffers", &[c, 1, 1, 0x9400, 0x9410, 0x9420]);
            context_call(&ctx, m, "IASetIndexBuffer", &[c, u64::from(ib), 42, 0]);
            context_call(&ctx, m, "IASetInputLayout", &[c, u64::from(layout)]);
            put_ptr(m, 0x9400, so);
            context_call(&ctx, m, "SOSetTargets", &[c, 1, 0x9400, 0]);
            context_call(&ctx, m, "OMSetBlendState", &[c, u64::from(blend), 0, u64::from(u32::MAX)]);
            context_call(&ctx, m, "OMSetDepthStencilState", &[c, u64::from(depth), 1]);
            context_call(&ctx, m, "RSSetState", &[c, u64::from(raster)]);
        };
        bind(&mut m);
        assert!(all.iter().all(|&va| refs_of(&ctx, va) == Some(2)), "{:?}", all.map(|va| refs_of(&ctx, va)));
        // The program lets go of all of them: the context still holds
        // each, and the Get methods hand them back.
        for va in all {
            value_of(&ctx, &mut m, va, "Release");
        }
        context_call(&ctx, &mut m, "PSGetConstantBuffers", &[c, 2, 1, 0x9500]);
        context_call(&ctx, &mut m, "DSGetSamplers", &[c, 0, 1, 0x9508]);
        context_call(&ctx, &mut m, "IAGetVertexBuffers", &[c, 1, 1, 0x9510, 0, 0]);
        context_call(&ctx, &mut m, "IAGetIndexBuffer", &[c, 0x9518, 0, 0]);
        context_call(&ctx, &mut m, "IAGetInputLayout", &[c, 0x9520]);
        context_call(&ctx, &mut m, "SOGetTargets", &[c, 1, 0x9528]);
        context_call(&ctx, &mut m, "OMGetBlendState", &[c, 0x9530, 0, 0]);
        context_call(&ctx, &mut m, "OMGetDepthStencilState", &[c, 0x9538, 0]);
        context_call(&ctx, &mut m, "RSGetState", &[c, 0x9540]);
        assert_eq!((0..9).map(|i| get_ptr(&mut m, 0x9500 + 8 * i)).collect::<Vec<_>>(), all.to_vec());
        for va in all {
            assert_eq!(value_of(&ctx, &mut m, va, "Release"), 1);
        }
        // Unbinding each lets it go.
        put_ptr(&mut m, 0x9400, 0);
        context_call(&ctx, &mut m, "PSSetConstantBuffers", &[c, 2, 1, 0x9400]);
        context_call(&ctx, &mut m, "DSSetSamplers", &[c, 0, 1, 0x9400]);
        context_call(&ctx, &mut m, "IASetVertexBuffers", &[c, 1, 1, 0x9400, 0x9410, 0x9420]);
        context_call(&ctx, &mut m, "IASetIndexBuffer", &[c, 0, 0, 0]);
        context_call(&ctx, &mut m, "IASetInputLayout", &[c, 0]);
        context_call(&ctx, &mut m, "SOSetTargets", &[c, 0, 0, 0]);
        context_call(&ctx, &mut m, "OMSetBlendState", &[c, 0, 0, u64::from(u32::MAX)]);
        context_call(&ctx, &mut m, "OMSetDepthStencilState", &[c, 0, 0]);
        context_call(&ctx, &mut m, "RSSetState", &[c, 0]);
        assert!(all.iter().all(|&va| refs_of(&ctx, va).is_none()), "{:?}", all.map(|va| refs_of(&ctx, va)));
    }

    #[test]
    fn views_bound_hold_their_resources_and_clear_state_lets_go() {
        let (ctx, mut m) = x64();
        let (_, context) = create_device(&ctx, &mut m, 0);
        let c = u64::from(context);
        let texture = new_object(&ctx, &mut m, Object::Resource { kind: Kind::Texture2D, id: 3, desc: vec![0; 44] });
        ctx.shared.borrow_mut().ext.get_mut::<State>().resources.insert(3, Resource::new_buffer(Vec::new(), 0, 0));
        let view = |m: &mut Sparse, kind: Kind| {
            add_ref(&ctx, texture);
            new_object(&ctx, m, Object::View { kind, view: View::default(), resource: texture, desc: Vec::new() })
        };
        let rtv = view(&mut m, Kind::RenderTargetView);
        let dsv = view(&mut m, Kind::DepthStencilView);
        let srv = view(&mut m, Kind::ShaderResourceView);
        let uav = view(&mut m, Kind::UnorderedAccessView);
        let ps = shader(&ctx, &mut m, Kind::PixelShader);
        put_ptr(&mut m, 0x9400, rtv);
        context_call(&ctx, &mut m, "OMSetRenderTargets", &[c, 1, 0x9400, u64::from(dsv)]);
        put_ptr(&mut m, 0x9400, srv);
        context_call(&ctx, &mut m, "VSSetShaderResources", &[c, 0, 1, 0x9400]);
        put_ptr(&mut m, 0x9400, uav);
        context_call(&ctx, &mut m, "CSSetUnorderedAccessViews", &[c, 0, 1, 0x9400, 0]);
        context_call(&ctx, &mut m, "PSSetShader", &[c, u64::from(ps), 0, 0]);
        // The program keeps nothing but the device and its context.
        for va in [rtv, dsv, srv, uav, texture, ps] {
            value_of(&ctx, &mut m, va, "Release");
        }
        assert_eq!(refs_of(&ctx, texture), Some(4));
        assert!([rtv, dsv, srv, uav, ps].iter().all(|&va| refs_of(&ctx, va) == Some(1)));
        // Each view going lets go of the texture; the last one frees it.
        context_call(&ctx, &mut m, "ClearState", &[c]);
        assert!([rtv, dsv, srv, uav, ps, texture].iter().all(|&va| refs_of(&ctx, va).is_none()));
        assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&3));
    }

    #[test]
    fn the_device_and_context_going_away_unbind_what_the_context_held() {
        let (ctx, mut m) = x64();
        let (device, context) = create_device(&ctx, &mut m, 0);
        let vs = shader(&ctx, &mut m, Kind::VertexShader);
        context_call(&ctx, &mut m, "VSSetShader", &[u64::from(context), u64::from(vs), 0, 0]);
        value_of(&ctx, &mut m, vs, "Release");
        // The device alone going does not: the context still works.
        value_of(&ctx, &mut m, device, "Release");
        assert_eq!(refs_of(&ctx, vs), Some(1));
        value_of(&ctx, &mut m, context, "Release");
        assert_eq!(refs_of(&ctx, vs), None);
    }

    #[test]
    fn the_dxgi_device_sets_an_event_once_the_queued_work_is_done() {
        // Firefox's GPU process: device->QueryInterface(IDXGIDevice2)
        // (result unchecked), CreateEvent, EnqueueSetEvent(event),
        // WaitForSingleObject(event, INFINITE). Without IDXGIDevice2 it
        // called through a null pointer (#206).
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        let (hr, dxgi) = qi(&ctx, &mut m, device, com::IDXGIDEVICE2);
        assert_eq!(hr, S_OK);
        let Some(Object::Device { dxgi: own, .. }) = object(&ctx, device) else { panic!("a device") };
        assert_eq!(dxgi, own);
        assert_eq!(qi(&ctx, &mut m, device, com::IDXGIDEVICE3).0, S_OK);
        let kernel32 = |m: &mut Sparse, name: &str, args: &[u32]| {
            crate::win32::dispatch_with_memory(&ctx, m, "KERNEL32.dll", &ImportName::ByName(name.into()), args, 0).unwrap().value
        };
        let event = kernel32(&mut m, "CreateEventW", &[0, 1, 0, 0]);
        assert_ne!(event, 0);
        assert_eq!(kernel32(&mut m, "WaitForSingleObject", &[event, 0]), 0x102, "not set yet");
        let device_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiDevice)), args).unwrap().wide.unwrap();
        assert_eq!(device_call(&mut m, "EnqueueSetEvent", &[u64::from(dxgi), u64::from(event)]), S_OK);
        assert_eq!(kernel32(&mut m, "WaitForSingleObject", &[event, 0]), 0, "set");
        // Offered memory is never discarded.
        let _ = m.write_u32(0xA000, 7);
        assert_eq!(device_call(&mut m, "ReclaimResources", &[u64::from(dxgi), 1, 0xA100, 0xA000]), S_OK);
        assert_eq!(m.read_u32(0xA000), Some(0));
    }

    #[test]
    fn a_texture_opened_on_another_device_is_that_devices_over_the_same_pixels() {
        // Firefox's WebGL draws into a shared texture on ANGLE's device;
        // WebRender opens its NT handle on the compositor device and posts
        // it to an EGL stream, which ANGLE refuses unless the texture's
        // GetDevice is the compositor device: the canvas was black (#218).
        let (ctx, mut m) = x64();
        let (webgl, _) = create_device(&ctx, &mut m, 0);
        let (compositor, _) = create_device(&ctx, &mut m, 0);
        // BGRA 4x4, render target and shader resource, NTHANDLE | KEYEDMUTEX.
        let fields = [4u32, 4, 1, 1, format::B8G8R8A8_UNORM, 1, 0, 0, 0x28, 0, 0x900];
        let bytes: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        let _ = m.write_bytes(0x8000, &bytes);
        let hr = call(&ctx, &mut m, "D3D_Device_CreateTexture2D", &[u64::from(webgl), 0x8000, 0, 0x8100]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let texture = get_ptr(&mut m, 0x8100);
        let (_, side) = qi(&ctx, &mut m, texture, com::IDXGIRESOURCE1);
        let side_call = |m: &mut Sparse, name: &str, args: &[u64]| call(&ctx, m, &format!("{}{name}", com::prefix(Kind::DxgiResource)), args).unwrap().wide.unwrap();
        assert_eq!(side_call(&mut m, "CreateSharedHandle", &[u64::from(side), 0, 0x8000_0000 | 1, 0, 0x9200]), S_OK);
        let handle = get_ptr(&mut m, 0x9200);
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
        let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(compositor), u64::from(handle), 0x9000, 0x9400]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let opened = get_ptr(&mut m, 0x9400);
        assert_ne!(opened, texture);
        let get_device = |m: &mut Sparse, child: u32| {
            let _ = m.write_u64(0x9500, 0);
            call(&ctx, m, "D3D_Texture2D_GetDevice", &[u64::from(child), 0x9500]).unwrap();
            get_ptr(m, 0x9500)
        };
        assert_eq!(get_device(&mut m, opened), compositor);
        assert_eq!(get_device(&mut m, texture), webgl);
        // Both name the same storage, and the opened one has its keyed mutex.
        assert_eq!(resource_id(&ctx, opened), resource_id(&ctx, texture));
        let (hr, lock) = qi(&ctx, &mut m, opened, com::IDXGIKEYEDMUTEX);
        assert_eq!(hr, S_OK);
        assert!(matches!(object(&ctx, lock), Some(Object::KeyedMutex { resource }) if resource == opened));
        // On the device that made it, the handle opens the texture itself.
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
        let hr = call(&ctx, &mut m, "D3D_Device_OpenSharedResource1", &[u64::from(webgl), u64::from(handle), 0x9000, 0x9600]).unwrap().wide.unwrap();
        assert_eq!((hr, get_ptr(&mut m, 0x9600)), (S_OK, texture));
        // The storage stays while either object is left.
        let id = resource_id(&ctx, texture).unwrap();
        let _ = call(&ctx, &mut m, &format!("{}Release", com::prefix(Kind::KeyedMutex)), &[u64::from(lock)]);
        let _ = side_call(&mut m, "Release", &[u64::from(side)]);
        let release_all = |m: &mut Sparse, va: u32| while call(&ctx, m, "D3D_Texture2D_Release", &[u64::from(va)]).unwrap().wide.unwrap() > 0 {};
        release_all(&mut m, texture);
        assert!(ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
        release_all(&mut m, opened);
        assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
    }

    #[test]
    fn waiting_for_the_vertical_blank_always_waits() {
        // A caller looping on WaitForVBlank (Firefox's vsync thread) is
        // held at most a frame and at least a millisecond each time.
        assert_eq!(vblank_wait(0), 16);
        assert_eq!(vblank_wait(1), 15);
        assert_eq!(vblank_wait(15), 1);
        assert_eq!(vblank_wait(16), 16);
        assert!((0..1000).all(|t| (1..=16).contains(&vblank_wait(t))));
        // Successive waits land on the blanks.
        let mut t = 3;
        for _ in 0..5 {
            t += u64::from(vblank_wait(t));
            assert_eq!(t % 16, 0);
        }
    }

    fn chain_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        call(ctx, m, &format!("{}{name}", com::prefix(Kind::SwapChain)), args).unwrap().wide.unwrap()
    }

    #[test]
    fn a_released_swap_chain_lets_go_of_its_back_buffer_and_device() {
        // #246: the chain's own reference on its back buffer was never
        // given back, so every back buffer of a chain stayed for good.
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        assert_eq!(create_swap_chain(&ctx, &mut m, device, (64, 32, format::B8G8R8A8_UNORM, 1, 0), 0x8300), S_OK);
        let chain = get_ptr(&mut m, 0x8300);
        // The chain holds its device.
        assert_eq!(refs_of(&ctx, device), Some(2));
        let _ = m.write_bytes(0x9000, &com::guid_bytes(com::ID3D11TEXTURE2D));
        assert_eq!(chain_call(&ctx, &mut m, "GetBuffer", &[u64::from(chain), 0, 0x9000, 0x9100]), S_OK);
        let buffer = get_ptr(&mut m, 0x9100);
        let id = resource_id(&ctx, buffer).expect("the back buffer is a resource");
        let hr = call(&ctx, &mut m, "D3D_Device_CreateRenderTargetView", &[u64::from(device), u64::from(buffer), 0, 0x9200]).unwrap().wide.unwrap();
        assert_eq!(hr, S_OK);
        let view = get_ptr(&mut m, 0x9200);
        // The chain's, GetBuffer's and the view's.
        assert_eq!(refs_of(&ctx, buffer), Some(3));
        assert_eq!(chain_call(&ctx, &mut m, "Release", &[u64::from(chain)]), 0);
        assert_eq!(refs_of(&ctx, chain), None);
        assert_eq!(refs_of(&ctx, buffer), Some(2));
        assert_eq!(refs_of(&ctx, device), Some(1));
        // The program's references go: the texture and its pixels too.
        assert_eq!(value_of(&ctx, &mut m, buffer, "Release"), 1);
        assert!(ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
        assert_eq!(value_of(&ctx, &mut m, view, "Release"), 0);
        assert_eq!(refs_of(&ctx, buffer), None);
        assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
    }

    #[test]
    fn a_swap_chain_released_first_frees_its_back_buffer_at_once() {
        let (ctx, mut m) = x64();
        let (device, _) = create_device(&ctx, &mut m, 0);
        assert_eq!(create_swap_chain(&ctx, &mut m, device, (16, 16, format::B8G8R8A8_UNORM, 2, 0), 0x8300), S_OK);
        let chain = get_ptr(&mut m, 0x8300);
        let Some(Object::SwapChain(c)) = object(&ctx, chain) else { panic!("a swap chain") };
        let id = resource_id(&ctx, c.buffer).unwrap();
        assert_eq!(chain_call(&ctx, &mut m, "Release", &[u64::from(chain)]), 0);
        assert_eq!(refs_of(&ctx, c.buffer), None);
        assert!(!ctx.shared.borrow().ext.get::<State>().resources.contains_key(&id));
        assert_eq!(refs_of(&ctx, device), Some(1));
    }

    #[test]
    fn a_draw_runs_without_the_process_lock_over_the_resources_taken_out() {
        // Firefox's GPU process on the VM: one DrawIndexedInstanced of ten
        // seconds with the lock held, and its main thread could not answer
        // the browser in time (#233).
        let (ctx, _m) = x64();
        let (_lock, _hold, _scope) = crate::win32::slow::testing::enter_with_lock(&ctx, "D3D_Context_Draw");
        let compile = |source: &str, target: &str| {
            let code = crate::win32::d3dcompiler::compile(source, &[], "main", target, 0).expect("compiles");
            Some(Arc::new(Shader::parse(&code).expect("parses")))
        };
        let mut pipeline = Pipeline {
            topology: 4,
            render_targets: [Some(View { resource: 4, format: format::R8G8B8A8_UNORM, dimension: 4, ..View::default() }), None, None, None, None, None, None, None],
            viewports: vec![[0.0, 0.0, 4.0, 4.0, 0.0, 1.0]],
            blend_factor: [1.0; 4],
            ..Pipeline::default()
        };
        pipeline.vs.shader = compile("float4 main(uint id : SV_VertexID) : SV_Position { return float4(id == 1 ? 3.0 : -1.0, id == 2 ? -3.0 : 1.0, 0.5, 1.0); }", "vs_4_0");
        pipeline.ps.shader = compile("float4 main() : SV_Target { return float4(1.0, 0.0, 0.0, 1.0); }", "ps_4_0");
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.ext.get_mut::<State>().pipelines.insert(5, pipeline);
            shared.ext.get_mut::<State>().resources.insert(4, Resource::new_texture(Texture::new(format::R8G8B8A8_UNORM, 4, 4, 1, 1, 1), 3));
            shared.ext.get_mut::<State>().resources.insert(9, Resource::new_buffer(vec![1, 2, 3], 0, 0));
        }
        run_draw(&ctx, 5, DrawCall::Vertices(3, 0, 1, 0));
        assert_eq!(crate::win32::slow::take_released(), [true], "drawn without the lock");
        assert!(crate::kernel::lock::holding(), "and the lock is back for the rest of the call");
        let shared = ctx.shared.borrow();
        assert!(!shared.ext.get::<State>().drawing);
        let mut ids: Vec<u32> = shared.ext.get::<State>().resources.keys().copied().collect();
        ids.sort();
        assert_eq!(ids, [4, 9], "the resources are back");
        let target = shared.ext.get::<State>().resources[&4].texture().unwrap();
        assert_eq!(target.data[0][..4], [255, 0, 0, 255], "drawn into");
        // A pipeline that is not there draws nothing, and takes nothing out.
        drop(shared);
        run_draw(&ctx, 6, DrawCall::Vertices(3, 0, 1, 0));
        assert!(crate::win32::slow::take_released().is_empty());
        assert_eq!(ctx.shared.borrow().ext.get::<State>().resources.len(), 2);
    }

    /// IDXGIOutput6::GetDesc1 writes DXGI_OUTPUT_DESC1 and nothing
    /// after it: 144 bytes for a 32-bit program, 148 for a 64-bit one.
    /// Four bytes more were 32-bit Firefox's stack cookie, and it
    /// ended in __fastfail (#391).
    #[test]
    fn get_desc1_writes_no_more_than_dxgi_output_desc1() {
        for (bits, size) in [(32, 144u32), (64, 148)] {
            let (ctx, mut m) = if bits == 32 { x86() } else { x64() };
            let output = singleton(&ctx, &mut m, Kind::Output);
            let _ = m.write_bytes(0x8000, &[0xCC; 160]);
            let hr = call(&ctx, &mut m, "D3D_Output_GetDesc1", &[u64::from(output), 0x8000]).unwrap();
            assert_eq!(hr.wide.unwrap_or(u64::from(hr.value)), S_OK);
            let bytes = m.read_bytes(0x8000, 160).unwrap();
            assert!(bytes[size as usize..].iter().all(|&b| b == 0xCC), "{bits}-bit: written past {size}");
            // BitsPerColor, and the last float (MaxFullFrameLuminance).
            let after = if bits == 32 { 92 } else { 96 };
            assert_eq!(u32::from_le_bytes(bytes[after..after + 4].try_into().unwrap()), 8);
            assert_eq!(f32::from_le_bytes(bytes[size as usize - 4..size as usize].try_into().unwrap()), 270.0);
        }
    }
}
