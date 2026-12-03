//! Direct3D 11 and DXGI for 64-bit programs: the exported functions
//! (D3D11CreateDevice, D3D11CreateDeviceAndSwapChain, CreateDXGIFactory*)
//! and every method of the objects they hand out. The device is a
//! software one, as Windows' WARP: "Microsoft Basic Render Driver",
//! feature level 11_0. Structures are read from the program's memory into
//! the pipeline's (`pipeline`); Present draws the back buffer into the
//! window like any GDI picture.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::{collections::HashMap, rc::Rc};

use super::com::{self, guid_bytes, Kind};
use super::dxbc::Shader;
use super::format;
use super::pipeline::{
    self, BlendState, ConstantBuffer, Data, DepthStencilState, DrawCall, InputElement, Pipeline, RasterizerState, Resource, Sampler,
    StencilOps, Texture, VertexBuffer, View,
};
use crate::kernel::pe::ImportName;
use crate::win32::{raster, ApiContext, ApiOutcome, GuestMemory};

const S_OK: u64 = 0;
const S_FALSE: u64 = 1;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_POINTER: u64 = 0x8000_4003;
const E_FAIL: u64 = 0x8000_4005;
const E_INVALIDARG: u64 = 0x8007_0057;
const DXGI_ERROR_NOT_FOUND: u64 = 0x887A_0002;
const DXGI_ERROR_UNSUPPORTED: u64 = 0x887A_0004;
const DXGI_ERROR_INVALID_CALL: u64 = 0x887A_0001;
const DXGI_ERROR_FRAME_STATISTICS_DISJOINT: u64 = 0x887A_000B;

/// The feature level the device offers.
pub const FEATURE_LEVEL: u32 = 0xB000;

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
    InputLayout(Rc<Vec<InputElement>>),
    Shader(Kind, Option<Rc<Shader>>),
    Blend(BlendState, Vec<u8>),
    DepthStencil(DepthStencilState, Vec<u8>),
    Rasterizer(RasterizerState, Vec<u8>),
    Sampler(Sampler, Vec<u8>),
    Query(Vec<u8>),
    ClassLinkage,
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
            Object::Resource { kind, .. } | Object::View { kind, .. } | Object::Shader(kind, _) => *kind,
            Object::InputLayout(_) => Kind::InputLayout,
            Object::Blend(..) => Kind::BlendState,
            Object::DepthStencil(..) => Kind::DepthStencilState,
            Object::Rasterizer(..) => Kind::RasterizerState,
            Object::Sampler(..) => Kind::SamplerState,
            Object::Query(_) => Kind::Query,
            Object::ClassLinkage => Kind::ClassLinkage,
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

/// The DLLs and names served here (64-bit programs).
pub fn handles(dll: &str, name: &str) -> bool {
    let dll = dll.rsplit(['\\', '/']).next().unwrap_or(dll).to_ascii_lowercase();
    let dll = dll.strip_suffix(".dll").unwrap_or(&dll);
    (dll == "d3d11" || dll == "dxgi") && (com::EXPORTS.contains(&name) || name.starts_with("D3D_"))
}

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "D3D11CreateDevice" => 10,
        "D3D11CreateDeviceAndSwapChain" => 12,
        "CreateDXGIFactory" | "CreateDXGIFactory1" | "DXGIGetDebugInterface1" => 3,
        "CreateDXGIFactory2" => 3,
        _ if name.starts_with("D3D_") => 12,
        _ => return None,
    })
}

// ── Objects ─────────────────────────────────────────────────────────────

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().d3d11.vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = com::UNKNOWN.iter().copied().chain(com::methods(kind)).map(|m| format!("{}{m}", com::prefix(kind))).collect();
    let table = ctx.shared.borrow_mut().heap.alloc(8 * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_u64(table + 8 * index as u32, ctx.builtin_proc(name) as u64);
    }
    ctx.shared.borrow_mut().d3d11.vtables.insert(kind, table);
    table
}

fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let table = vtable(ctx, memory, object.kind());
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_u64(va, table as u64);
    let _ = memory.write_u64(va + 8, 0);
    ctx.shared.borrow_mut().d3d11.objects.insert(va, (object, 1));
    va
}

fn object(ctx: &ApiContext, va: u32) -> Option<Object> {
    ctx.shared.borrow().d3d11.objects.get(&va).map(|(o, _)| o.clone())
}

fn add_ref(ctx: &ApiContext, va: u32) {
    if let Some((_, refs)) = ctx.shared.borrow_mut().d3d11.objects.get_mut(&va) {
        *refs += 1;
    }
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    if at != 0 {
        let _ = memory.write_u64(at, value as u64);
    }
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
            Kind::Factory => shared.d3d11.factory,
            Kind::Adapter => shared.d3d11.adapter,
            _ => shared.d3d11.output,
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
        Kind::Factory => shared.d3d11.factory = Some(va),
        Kind::Adapter => shared.d3d11.adapter = Some(va),
        _ => shared.d3d11.output = Some(va),
    }
    va
}

fn new_resource(ctx: &ApiContext, resource: Resource) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.d3d11;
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
    if let Some((Object::Device { context: c, dxgi: d, .. }, _)) = shared.d3d11.objects.get_mut(&device) {
        *c = context;
        *d = dxgi;
    }
    shared.d3d11.pipelines.insert(context, Pipeline { topology: 0, ..Pipeline::default() });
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
    if at == 0 {
        return vec![0; size];
    }
    memory.read_bytes(at, size).unwrap_or_else(|| vec![0; size])
}

fn le32(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0)
}

fn cstr(memory: &mut dyn GuestMemory, at: u32) -> String {
    String::from_utf8_lossy(&crate::win32::read_cstr(memory, at)).into_owned()
}

/// D3D11_SUBRESOURCE_DATA entries: (pointer, row pitch, slice pitch).
fn initial_data(memory: &mut dyn GuestMemory, at: u32, index: u32) -> Option<(u32, u32, u32)> {
    if at == 0 {
        return None;
    }
    let entry = at + index * 16;
    Some((memory.read_u64(entry).unwrap_or(0) as u32, u32_at(memory, entry + 8), u32_at(memory, entry + 12)))
}

/// Copy rows of a subresource from the program (rows `pitch` apart).
fn upload(memory: &mut dyn GuestMemory, texture: &mut Texture, subresource: usize, mip: u32, from: u32, pitch: u32, slice_pitch: u32) {
    let (w, h, d) = texture.mip_size(mip);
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
    };
    (sampler, desc)
}

// ── Entry ───────────────────────────────────────────────────────────────

/// Perform a call from a 64-bit program.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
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
    Some(ApiOutcome::wide(value, count))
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
                let desc = bytes(memory, p(7), 72);
                let hr = create_swap_chain(ctx, memory, device, &desc, false, p(8));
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
        _ => E_NOTIMPL,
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
        Object::Device { dxgi, .. } if is(com::IDXGIDEVICE) || is(com::IDXGIDEVICE1) || is(com::IDXGIOBJECT) => {
            give(ctx, memory, out, dxgi);
            return S_OK;
        }
        Object::DxgiDevice { device } if is(com::ID3D11DEVICE) => {
            give(ctx, memory, out, device);
            return S_OK;
        }
        _ => {}
    }
    if trace() {
        eprintln!("[d3d] {kind:?}.QueryInterface: no {iid:02x?}");
    }
    put_ptr(memory, out, 0);
    E_NOINTERFACE
}

fn release(ctx: &ApiContext, this: u32) -> u64 {
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.d3d11;
    let Some((object, refs)) = state.objects.get_mut(&this) else { return 0 };
    *refs = refs.saturating_sub(1);
    let left = *refs;
    if left == 0 {
        // Devices, their contexts and the DXGI singletons stay.
        match object {
            Object::Resource { id, .. } => {
                let id = *id;
                state.resources.remove(&id);
                state.objects.remove(&this);
            }
            Object::Device { .. } | Object::DxgiDevice { .. } | Object::Context { .. } | Object::Factory | Object::Adapter | Object::Output => {}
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
            return ctx.shared.borrow().d3d11.objects.get(&this).map_or(0, |(_, r)| u64::from(*r));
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
        Kind::Factory | Kind::Adapter | Kind::Output | Kind::DxgiDevice | Kind::SwapChain => dxgi(ctx, memory, kind, method, this, a),
        Kind::Device => device(ctx, memory, method, this, a),
        Kind::Context => context(ctx, memory, method, this, a),
        _ => child(ctx, memory, method, this, a),
    }
}

/// Methods of device children: resources, views, states, shaders.
fn child(ctx: &ApiContext, memory: &mut dyn GuestMemory, method: &str, this: u32, a: &[u64]) -> u64 {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let Some(object) = object(ctx, this) else { return E_INVALIDARG };
    match method {
        "GetDevice" => {
            // The device of the process's (first) context.
            let device = ctx.shared.borrow().d3d11.objects.iter().find(|(_, (o, _))| matches!(o, Object::Device { .. })).map(|(va, _)| *va);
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
        "GetClassInstance" | "CreateClassInstance" => {
            put_ptr(memory, p(if method == "GetClassInstance" { 3 } else { 6 }), 0);
            E_NOTIMPL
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
    if !format::is_known(format) {
        return 0;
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
    if !format::is_known(format) || width == 0 || width > 16384 || height > 16384 || depth > 2048 || array > 2048 {
        if trace() {
            eprintln!("[d3d] Create{kind:?}: format {format}, {width}x{height}x{depth} [{array}]: refused");
        }
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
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
    };
    let id = new_resource(ctx, resource);
    let va = new_object(ctx, memory, Object::Resource { kind, id, desc });
    put_ptr(memory, out, va);
    S_OK
}

/// A view description, or the whole resource's.
fn create_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, resource_va: u32, desc_at: u32, out: u32) -> u64 {
    let Some(Object::Resource { id, kind: resource_kind, .. }) = object(ctx, resource_va) else {
        put_ptr(memory, out, 0);
        return E_INVALIDARG;
    };
    let (texture_format, array, mips, buffer_len) = {
        let shared = ctx.shared.borrow();
        match shared.d3d11.resources.get(&id).map(|r| &r.data) {
            Some(Data::Texture(t)) => (t.format, t.array, t.mips, 0),
            Some(Data::Buffer(b)) => (0, 1, 1, b.len() as u32),
            None => return E_INVALIDARG,
        }
    };
    let size = match kind {
        Kind::DepthStencilView => 24,
        _ => 24,
    };
    let mut desc = bytes(memory, desc_at, size);
    let mut view = View { resource: id, ..View::default() };
    if desc_at == 0 {
        // The whole resource, in its own format.
        let dimension = match (kind, resource_kind) {
            (_, Kind::Buffer) => 1,
            (Kind::ShaderResourceView, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (Kind::ShaderResourceView, Kind::Texture2D) => if array > 1 { 5 } else { 4 },
            (Kind::ShaderResourceView, _) => 8,
            (_, Kind::Texture1D) => if array > 1 { 3 } else { 2 },
            (_, Kind::Texture2D) => if array > 1 { 4 } else { 3 },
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
                view.first_element = field(0);
                view.elements = field(1);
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
                    view.first_slice = 0;
                    view.slices = 1;
                } else {
                    view.first_element = field(0);
                    view.elements = field(1);
                }
                view.mips = 1;
            }
        }
        if view.format == 0 {
            view.format = texture_format;
        }
    }
    // Dimensions in the pipeline's numbering (SRV's): RTV/DSV texture 2D
    // views sample like SRV TEXTURE2D.
    if kind != Kind::ShaderResourceView {
        view.dimension = 4;
    }
    let _ = buffer_len;
    if out == 0 {
        return S_FALSE;
    }
    add_ref(ctx, resource_va);
    let va = new_object(ctx, memory, Object::View { kind, view, resource: resource_va, desc });
    put_ptr(memory, out, va);
    S_OK
}

fn create_shader(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind, code: u32, length: u32, out: u32) -> u64 {
    let bytecode = bytes(memory, code, length.min(16 << 20) as usize);
    let shader = match Shader::parse(&bytecode) {
        Ok(shader) => Some(Rc::new(shader)),
        Err(error) => {
            if trace() || matches!(kind, Kind::VertexShader | Kind::PixelShader) {
                eprintln!("[d3d] Create{kind:?}: {error}");
            }
            if matches!(kind, Kind::VertexShader | Kind::PixelShader) {
                put_ptr(memory, out, 0);
                return E_INVALIDARG;
            }
            None
        }
    };
    if out == 0 {
        return S_FALSE;
    }
    let va = new_object(ctx, memory, Object::Shader(kind, shader));
    put_ptr(memory, out, va);
    S_OK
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
            // (descs, count, VS bytecode, length, &layout); x64
            // D3D11_INPUT_ELEMENT_DESC is 32 bytes.
            let (descs, count, out) = (p(1), p(2), p(5));
            let mut elements: Vec<InputElement> = Vec::new();
            let mut next_offset: HashMap<u32, u32> = HashMap::new();
            for i in 0..count.min(32) {
                let at = descs + i * 32;
                let name_at = memory.read_u64(at).unwrap_or(0) as u32;
                let name = cstr(memory, name_at);
                let (index, format, slot, offset, class, step) =
                    (u32_at(memory, at + 8), u32_at(memory, at + 12), u32_at(memory, at + 16), u32_at(memory, at + 20), u32_at(memory, at + 24), u32_at(memory, at + 28));
                let offset = if offset == u32::MAX { next_offset.get(&slot).copied().unwrap_or(0) } else { offset };
                next_offset.insert(slot, offset + format::size(format).unwrap_or(4));
                elements.push(InputElement { name, index, format, slot, offset, per_instance: class == 1, step_rate: step });
            }
            if out == 0 {
                return S_FALSE;
            }
            let va = new_object(ctx, memory, Object::InputLayout(Rc::new(elements)));
            put_ptr(memory, out, va);
            S_OK
        }
        "CreateVertexShader" => create_shader(ctx, memory, Kind::VertexShader, p(1), p(2), p(4)),
        "CreatePixelShader" => create_shader(ctx, memory, Kind::PixelShader, p(1), p(2), p(4)),
        "CreateGeometryShader" => create_shader(ctx, memory, Kind::GeometryShader, p(1), p(2), p(4)),
        "CreateGeometryShaderWithStreamOutput" => create_shader(ctx, memory, Kind::GeometryShader, p(1), p(2), p(9)),
        "CreateHullShader" => create_shader(ctx, memory, Kind::HullShader, p(1), p(2), p(4)),
        "CreateDomainShader" => create_shader(ctx, memory, Kind::DomainShader, p(1), p(2), p(4)),
        "CreateComputeShader" => create_shader(ctx, memory, Kind::ComputeShader, p(1), p(2), p(4)),
        "CreateClassLinkage" => {
            let va = new_object(ctx, memory, Object::ClassLinkage);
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
    shared.d3d11.pipelines.get_mut(&context).map(f)
}

fn remember(ctx: &ApiContext, context: u32, slot: &'static str, index: u32, va: u32) {
    let mut shared = ctx.shared.borrow_mut();
    let bound = shared.d3d11.bound.entry(context).or_default();
    if va == 0 {
        bound.objects.remove(&(slot, index));
    } else {
        bound.objects.insert((slot, index), va);
    }
}

fn recalled(ctx: &ApiContext, context: u32, slot: &'static str, index: u32) -> u32 {
    ctx.shared.borrow().d3d11.bound.get(&context).and_then(|b| b.objects.get(&(slot, index)).copied()).unwrap_or(0)
}

/// Pointers in an array (ppViews...).
fn pointers(memory: &mut dyn GuestMemory, at: u32, count: u32) -> Vec<u32> {
    (0..count.min(128)).map(|i| if at == 0 { 0 } else { memory.read_u64(at + i * 8).unwrap_or(0) as u32 }).collect()
}

fn view_of(ctx: &ApiContext, va: u32) -> Option<View> {
    match object(ctx, va)? {
        Object::View { view, .. } => Some(view),
        _ => None,
    }
}

/// The Get* methods: what was set, with references.
fn get_bound(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, slot: &'static str, start: u32, count: u32, out: u32) {
    for i in 0..count.min(128) {
        let va = recalled(ctx, context, slot, start + i);
        give(ctx, memory, out + i * 8, va);
    }
}

fn set_stage(ctx: &ApiContext, memory: &mut dyn GuestMemory, context: u32, method: &str, a: &[u64]) {
    let p = |i: usize| a.get(i).copied().unwrap_or(0) as u32;
    let stage_name = &method[..2];
    let what = &method[5..];
    // Only the vertex and pixel stages draw; the others are remembered.
    let (start, count, at) = (p(1), p(2), p(3));
    let slot: &'static str = match (stage_name, what) {
        ("VS", "ConstantBuffers") => "VSConstantBuffers",
        ("PS", "ConstantBuffers") => "PSConstantBuffers",
        ("VS", "ShaderResources") => "VSShaderResources",
        ("PS", "ShaderResources") => "PSShaderResources",
        ("VS", "Samplers") => "VSSamplers",
        ("PS", "Samplers") => "PSSamplers",
        ("GS", "ConstantBuffers") => "GSConstantBuffers",
        ("GS", "ShaderResources") => "GSShaderResources",
        ("GS", "Samplers") => "GSSamplers",
        ("HS", _) => "HS",
        ("DS", _) => "DS",
        _ => "CS",
    };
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
        let stage = match stage_name {
            "VS" => &mut pl.vs,
            "PS" => &mut pl.ps,
            _ => return,
        };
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

/// Draw and report a failure (a shader the interpreter can't run).
fn run_draw(ctx: &ApiContext, context: u32, call: DrawCall) {
    let mut shared = ctx.shared.borrow_mut();
    let state = &mut shared.d3d11;
    let Some(pipeline) = state.pipelines.get(&context).cloned() else { return };
    if let Err(error) = pipeline::draw(&mut state.resources, &pipeline, call) {
        eprintln!("[d3d] draw: {error}");
    }
}

/// Map: the subresource's contents in the program's memory.
fn map(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32, out: u32) -> u64 {
    let Some(id) = resource_id(ctx, resource_va) else { return E_INVALIDARG };
    let (contents, row, depth) = {
        let shared = ctx.shared.borrow();
        match shared.d3d11.resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => (b.clone(), b.len() as u32, b.len() as u32),
            Some(Data::Texture(t)) => {
                let (mip, _) = t.split(subresource);
                let row = t.row_pitch(mip) as u32;
                let (_, h, _) = t.mip_size(mip);
                (t.data.get(subresource as usize).cloned().unwrap_or_default(), row, row * h)
            }
            None => return E_INVALIDARG,
        }
    };
    let size = contents.len().max(1) as u32;
    let existing = ctx.shared.borrow().d3d11.mapped.get(&(id, subresource)).copied();
    let va = match existing {
        Some((va, capacity)) if capacity >= size => va,
        _ => {
            let va = memory.map_region(crate::kernel::memory::POOL_BASE, size).unwrap_or(0);
            if va == 0 {
                return 0x8007_000E; // E_OUTOFMEMORY
            }
            ctx.shared.borrow_mut().d3d11.mapped.insert((id, subresource), (va, size));
            va
        }
    };
    let _ = memory.write_bytes(va, &contents);
    if out != 0 {
        let _ = memory.write_u64(out, va as u64);
        let _ = memory.write_u32(out + 8, row);
        let _ = memory.write_u32(out + 12, depth);
    }
    S_OK
}

fn unmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, resource_va: u32, subresource: u32) {
    let Some(id) = resource_id(ctx, resource_va) else { return };
    let Some((va, _)) = ctx.shared.borrow().d3d11.mapped.get(&(id, subresource)).copied() else { return };
    let len = {
        let shared = ctx.shared.borrow();
        match shared.d3d11.resources.get(&id).map(|r| &r.data) {
            Some(Data::Buffer(b)) => b.len(),
            Some(Data::Texture(t)) => t.data.get(subresource as usize).map_or(0, Vec::len),
            None => 0,
        }
    };
    let Some(contents) = memory.read_bytes(va, len) else { return };
    let mut shared = ctx.shared.borrow_mut();
    match shared.d3d11.resources.get_mut(&id).map(|r| &mut r.data) {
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
    let Some(resource) = shared.d3d11.resources.get_mut(&id) else { return };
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
            let (w, h, d) = texture.mip_size(mip);
            let [left, top, front, right, bottom, back] = region.unwrap_or([0, 0, 0, w, h, d]);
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
    let resources = &mut shared.d3d11.resources;
    let Some(source) = resources.get(&src).map(|r| r.data.clone()) else { return };
    let Some(target) = resources.get_mut(&dst) else { return };
    match (&mut target.data, &source) {
        (Data::Buffer(to), Data::Buffer(from)) => {
            let (left, right) = region.map_or((0, from.len() as u32), |b| (b[0], b[3]));
            let len = (right.saturating_sub(left) as usize).min(from.len().saturating_sub(left as usize));
            let x = at[0] as usize;
            if x + len <= to.len() {
                to[x..x + len].copy_from_slice(&from[left as usize..left as usize + len]);
            }
        }
        (Data::Texture(to), Data::Texture(from)) => {
            let (src_mip, _) = from.split(src_sub);
            let (dst_mip, _) = to.split(dst_sub);
            let (w, h, d) = from.mip_size(src_mip);
            let [left, top, front, right, bottom, back] = region.unwrap_or([0, 0, 0, w, h, d]);
            let size = from.element_size();
            if size != to.element_size() {
                return;
            }
            let (tw, th, td) = to.mip_size(dst_mip);
            let Some(from_data) = from.data.get(src_sub as usize) else { return };
            for z in front..back.min(d) {
                for y in top..bottom.min(h) {
                    let (dy, dz) = (at[1] + y - top, at[2] + z - front);
                    if dy >= th || dz >= td {
                        continue;
                    }
                    let columns = (right.min(w).saturating_sub(left)).min(tw.saturating_sub(at[0]));
                    let len = columns as usize * size;
                    let s = from.offset(src_mip, left, y, z);
                    let t = to.offset(dst_mip, at[0], dy, dz);
                    if let (Some(src), Some(dst)) = (from_data.get(s..s + len), to.data.get_mut(dst_sub as usize).and_then(|v| v.get_mut(t..t + len))) {
                        dst.copy_from_slice(src);
                    }
                }
            }
        }
        _ => {}
    }
}

/// GenerateMips: each level the average of the one above (2D).
fn generate_mips(ctx: &ApiContext, view: &View) {
    let mut shared = ctx.shared.borrow_mut();
    let Some(texture) = shared.d3d11.resources.get_mut(&view.resource).and_then(Resource::texture_mut) else { return };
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
            let shader = match object(ctx, va) {
                Some(Object::Shader(_, shader)) => shader,
                _ => None,
            };
            if method == "GSSetShader" && va != 0 && trace() {
                eprintln!("[d3d] geometry shaders are not run");
            }
            with_pipeline(ctx, c, |pl| match &method[..2] {
                "VS" => pl.vs.shader = shader,
                "PS" => pl.ps.shader = shader,
                _ => {}
            });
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
                let Some(buffer) = shared.d3d11.resources.get(&id).and_then(Resource::buffer) else { return 0 };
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
        "DrawAuto" | "Dispatch" | "DispatchIndirect" => {
            if trace() {
                eprintln!("[d3d] {method}: not run");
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
        "Begin" | "End" | "SetPredication" | "SOSetTargets" | "ExecuteCommandList" | "Flush" | "SetResourceMinLOD"
        | "CopyStructureCount" | "ClearUnorderedAccessViewUint" | "ClearUnorderedAccessViewFloat" | "CSSetUnorderedAccessViews" => 0,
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
                    .and_then(|id| shared.d3d11.resources.get(&id).map(|r| match &r.data {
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
            pipeline::clear_render_target(&mut shared.d3d11.resources, &view, color);
            0
        }
        "ClearDepthStencilView" => {
            // (this, view, flags, depth (XMM3 on x64, S0 on ARM64), stencil)
            let Some(view) = view_of(ctx, p(1)) else { return 0 };
            let arm64 = memory.is_arm64();
            let depth = f32::from_bits(memory.xmm(if arm64 { 0 } else { 3 }) as u32);
            let stencil = p(if arm64 { 3 } else { 4 }) as u8;
            let mut shared = ctx.shared.borrow_mut();
            pipeline::clear_depth_stencil(&mut shared.d3d11.resources, &view, p(2), depth, stencil);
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
            if p(3) != 0 {
                let _ = memory.write_u32(p(3), 0);
            }
            0
        }
        "VSGetConstantBuffers" | "PSGetConstantBuffers" | "GSGetConstantBuffers" | "VSGetShaderResources" | "PSGetShaderResources"
        | "GSGetShaderResources" | "VSGetSamplers" | "PSGetSamplers" | "GSGetSamplers" => {
            let slot: &'static str = match method {
                "VSGetConstantBuffers" => "VSConstantBuffers",
                "PSGetConstantBuffers" => "PSConstantBuffers",
                "GSGetConstantBuffers" => "GSConstantBuffers",
                "VSGetShaderResources" => "VSShaderResources",
                "PSGetShaderResources" => "PSShaderResources",
                "GSGetShaderResources" => "GSShaderResources",
                "VSGetSamplers" => "VSSamplers",
                "PSGetSamplers" => "PSSamplers",
                _ => "GSSamplers",
            };
            get_bound(ctx, memory, c, slot, p(1), p(2), p(3));
            0
        }
        "HSGetConstantBuffers" | "DSGetConstantBuffers" | "CSGetConstantBuffers" | "HSGetShaderResources" | "DSGetShaderResources"
        | "CSGetShaderResources" | "HSGetSamplers" | "DSGetSamplers" | "CSGetSamplers" | "CSGetUnorderedAccessViews" => {
            for i in 0..p(2).min(128) {
                put_ptr(memory, p(3) + i * 8, 0);
            }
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
                give(ctx, memory, p(3) + i * 8, va);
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
            for i in 0..p(1).min(8) {
                let va = recalled(ctx, c, "RenderTargets", i);
                give(ctx, memory, p(2) + i * 8, va);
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
        "GetPredication" | "SOGetTargets" => {
            put_ptr(memory, p(1), 0);
            0
        }
        "ClearState" => {
            with_pipeline(ctx, c, |pl| *pl = Pipeline::default());
            ctx.shared.borrow_mut().d3d11.bound.remove(&c);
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

/// DXGI_ADAPTER_DESC(1/2) of the software adapter.
fn adapter_desc(memory: &mut dyn GuestMemory, at: u32, version: u32) {
    let size = match version {
        0 => 304,
        1 => 312,
        _ => 328,
    };
    let _ = memory.write_bytes(at, &vec![0u8; size]);
    write_wide(memory, at, "Microsoft Basic Render Driver", 128);
    let _ = memory.write_u32(at + 256, 0x1414); // vendor: Microsoft
    let _ = memory.write_u32(at + 260, 0x8C); // device: Basic Render Driver
    let _ = memory.write_u64(at + 280, 0);
    let _ = memory.write_u64(at + 288, 256 << 20); // shared system memory
    let _ = memory.write_u32(at + 296, 0x4F54_57); // LUID
    if version >= 1 {
        let _ = memory.write_u32(at + 304, 2); // DXGI_ADAPTER_FLAG_SOFTWARE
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
    };
    let id = new_resource(ctx, resource);
    let mut desc = vec![0u8; 44];
    for (i, v) in [width, height, 1, 1, format, 1, 0, 0, 0x28, 0, 0].iter().enumerate() {
        desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    new_object(ctx, memory, Object::Resource { kind: Kind::Texture2D, id, desc })
}

/// A swap chain for a window, from DXGI_SWAP_CHAIN_DESC (or, `one`,
/// DXGI_SWAP_CHAIN_DESC1 with the window given apart).
fn create_swap_chain(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: u32, desc: &[u8], one: bool, out: u32) -> u64 {
    let (width, height, format, count, hwnd) = if one {
        (le32(desc, 0), le32(desc, 4), le32(desc, 8), le32(desc, 28), le32(desc, 48))
    } else {
        (le32(desc, 0), le32(desc, 4), le32(desc, 16), le32(desc, 44), le32(desc, 48))
    };
    let format = if format::is_known(format) { format } else { format::B8G8R8A8_UNORM };
    let (cw, ch) = client_size(ctx, hwnd);
    let (width, height) = (if width == 0 { cw } else { width }, if height == 0 { ch } else { height });
    let buffer = back_buffer(ctx, memory, width, height, format);
    let chain = SwapChain { device, hwnd, buffer, width, height, format, count, presents: 0 };
    let va = new_object(ctx, memory, Object::SwapChain(chain));
    put_ptr(memory, out, va);
    S_OK
}

/// Show the back buffer in the window.
fn present(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) -> u64 {
    let Some(Object::SwapChain(chain)) = object(ctx, this) else { return E_INVALIDARG };
    let Some(id) = resource_id(ctx, chain.buffer) else { return E_FAIL };
    let picture = {
        let shared = ctx.shared.borrow();
        let Some(texture) = shared.d3d11.resources.get(&id).and_then(Resource::texture) else { return E_FAIL };
        pipeline::picture(texture)
    };
    let user = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).map_or(0, |o| o.value)
    };
    let hdc = user(memory, "GetDC", &[chain.hwnd]);
    if hdc != 0 {
        crate::win32::gdi::draw_frame(ctx, memory, hdc, chain.width as i32, chain.height as i32, &picture);
        user(memory, "ReleaseDC", &[chain.hwnd, hdc]);
    }
    if let Some((Object::SwapChain(chain), _)) = ctx.shared.borrow_mut().d3d11.objects.get_mut(&this) {
        chain.presents += 1;
    }
    S_OK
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
            let desc = bytes(memory, p(2), 72);
            create_swap_chain(ctx, memory, device, &desc, false, p(3))
        }
        (Kind::Factory, "CreateSwapChainForHwnd") => {
            // (device, hwnd, desc1, fullscreen desc, output, &swap chain)
            let Some(device) = device_of(ctx, p(1)) else { return E_INVALIDARG };
            let mut desc = bytes(memory, p(3), 48);
            desc.resize(52, 0);
            desc[48..52].copy_from_slice(&p(2).to_le_bytes());
            create_swap_chain(ctx, memory, device, &desc, true, p(6))
        }
        (Kind::Factory, "IsCurrent") => 1,
        (Kind::Factory, "IsWindowedStereoEnabled") => 0,
        (Kind::Factory, "CreateSoftwareAdapter") => {
            put_ptr(memory, p(2), 0);
            DXGI_ERROR_UNSUPPORTED
        }
        (Kind::Factory, "CreateSwapChainForCoreWindow" | "CreateSwapChainForComposition") => {
            put_ptr(memory, p(if method == "CreateSwapChainForComposition" { 4 } else { 5 }), 0);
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
        (Kind::Adapter, "CheckInterfaceSupport") => DXGI_ERROR_UNSUPPORTED,
        (Kind::Output, "GetDesc") => {
            let (w, h) = screen(ctx);
            let _ = memory.write_bytes(p(1), &[0u8; 96]);
            write_wide(memory, p(1), "\\\\.\\DISPLAY1", 32);
            for (i, v) in [0, 0, w, h, 1, 1].iter().enumerate() {
                let _ = memory.write_u32(p(1) + 64 + i as u32 * 4, *v);
            }
            let _ = memory.write_u64(p(1) + 88, 0x0001_0001);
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
            let now = ctx.shared.borrow().ticks();
            let wait = vblank_wait(now);
            crate::win32::dispatch_with_memory(ctx, memory, "KERNEL32.dll", &ImportName::ByName("Sleep".into()), &[wait], 0);
            S_OK
        }
        (Kind::Output, "ReleaseOwnership") => S_OK,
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
            let mut desc = vec![0u8; 72];
            for (i, v) in [chain.width, chain.height, 60, 1, chain.format, 0, 0, 1, 0, 0x20, chain.count.max(1)].iter().enumerate() {
                desc[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
            }
            desc[48..56].copy_from_slice(&u64::from(chain.hwnd).to_le_bytes());
            desc[56..60].copy_from_slice(&1u32.to_le_bytes()); // windowed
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
            if let Some(id) = resource_id(ctx, chain.buffer) {
                let mut shared = ctx.shared.borrow_mut();
                if let Some(resource) = shared.d3d11.resources.get_mut(&id) {
                    resource.data = Data::Texture(Texture::new(format, width, height, 1, 1, 1));
                }
                if let Some((Object::Resource { desc, .. }, _)) = shared.d3d11.objects.get_mut(&chain.buffer) {
                    desc[0..4].copy_from_slice(&width.to_le_bytes());
                    desc[4..8].copy_from_slice(&height.to_le_bytes());
                    desc[16..20].copy_from_slice(&format.to_le_bytes());
                }
                if let Some((Object::SwapChain(c), _)) = shared.d3d11.objects.get_mut(&this) {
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
        _ => E_NOTIMPL,
    }
}

#[cfg(test)]
mod tests {
    use super::vblank_wait;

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
}
