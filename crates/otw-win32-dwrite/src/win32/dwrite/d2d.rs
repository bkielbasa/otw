//! Direct2D (`d2d1.dll`), as far as cairo draws its glyphs with it (#2003).
//!
//! Inkscape 1.4's cairo (MSYS2's 1.18.4 with its "glyph bitmap with D2D"
//! patch) renders each glyph into a WIC bitmap: D2D1CreateFactory, then
//! ID2D1Factory::CreateWicBitmapRenderTarget, CreateSolidColorBrush,
//! SetTextAntialiasMode, BeginDraw, Clear, SetTransform, DrawGlyphRun,
//! EndDraw, and the bitmap's CopyPixels. It never looks at the factory's
//! HRESULT: with OTW's stub (E_FAIL, no factory) it called through a NULL
//! pointer and Inkscape ended at its first piece of text.
//!
//! Served: the factory (ID2D1Factory, not its later versions), WIC bitmap
//! render targets and solid colour brushes; and, as Notepad4's Scintilla
//! draws its text (#2909), window and compatible render targets
//! (`d2d_window.rs`, `d2d_bitmap.rs`), rectangles, lines and axis-aligned
//! clips (`d2d_shapes.rs`), bitmaps and bitmap brushes, and DrawTextLayout
//! (`d2d_text.rs`). What Windows does, measured by
//! `d2d2003.cpp` (`testdata/d2d2003-windows.txt`, Server 2025 and 2022
//! alike): which bitmap and pixel format pairs a target takes and what
//! format it reports (an 8bppAlpha bitmap is A8, straight alpha unless
//! premultiplied was asked; 32bppPBGRA is BGRA premultiplied; 32bppBGR is
//! BGRA with the alpha ignored; 32bppBGRA is
//! WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT; a format or alpha mode the bitmap
//! does not have is E_INVALIDARG), its defaults (96 DPI, per-primitive and
//! default text antialiasing), drawing outside BeginDraw/EndDraw (nothing
//! drawn, EndDraw D2DERR_WRONG_STATE, as for a second EndDraw or a
//! BeginDraw inside one), and what a glyph run leaves: aliased text all
//! or nothing, grayscale and default text (in an A8 target) coverage in
//! the alpha, ClearType text nothing at all in an A8 target, and in a BGRA
//! one the colour channels only, the alpha bytes as they were. Windows'
//! ClearType gives each channel its own coverage; OTW's glyphs have one
//! coverage (Windows' green channel), given to all three.
//!
//! The pixels are the bitmap's own, reached through its vtable (Lock,
//! IWICBitmapLock's stride and data pointer), as Windows writes them; each
//! drawing call writes them at once. Geometry, gradients, layers, strokes'
//! styles, DrawText and DC targets are not there: their factories answer
//! E_NOTIMPL with no object, the drawing calls draw nothing. Only 64-bit processes
//! reach it (a 32-bit program's D2D1CreateFactory is still the stub's
//! E_FAIL), and the getters that return a structure (GetPixelFormat,
//! GetSize, GetPixelSize, GetColor) write it only for x64 code.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use std::collections::HashMap;
use crate::kernel::pe::ImportName;
use crate::win32::dlls::Answer;

/// Direct2D in the DLL registry.
pub struct Direct2D;

/// What `leaves` registers.
pub static DLL: Direct2D = Direct2D;

/// The DLL's name, as its module handle names it.
pub const DLL_NAME: &str = "d2d1.dll";

fn is_d2d(dll: &str) -> bool {
    dll.eq_ignore_ascii_case(DLL_NAME) || dll.eq_ignore_ascii_case("d2d1")
}

impl crate::win32::dlls::Dll for Direct2D {
    fn name(&self) -> &'static str {
        "d2d1"
    }

    fn order(&self) -> u8 {
        125
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        is_d2d(dll).then(|| name.as_str().and_then(arg_count))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
        is_d2d(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(entry_names().into_iter().map(|name| (DLL_NAME.to_owned(), name)));
    }
}

pub(super) const D2DERR_WRONG_STATE: u64 = 0x8899_0001;
const WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT: u64 = 0x8898_2F80;

/// DXGI_FORMAT_A8_UNORM and DXGI_FORMAT_B8G8R8A8_UNORM.
pub(super) const A8: u32 = 65;
pub(super) const BGRA: u32 = 87;
/// D2D1_ALPHA_MODE: unknown, premultiplied, straight, ignore.
pub(super) const PREMULTIPLIED: u32 = 1;
pub(super) const STRAIGHT: u32 = 2;
pub(super) const IGNORE: u32 = 3;
/// D2D1_TEXT_ANTIALIAS_MODE: default, ClearType, grayscale, aliased.
pub(super) const TEXT_CLEARTYPE: u32 = 1;
pub(super) const TEXT_ALIASED: u32 = 3;

// ── Interfaces ──

const UNKNOWN: [&str; 3] = ["QueryInterface", "AddRef", "Release"];

/// ID2D1Factory's methods after IUnknown's.
const FACTORY: &[&str] = &[
    "ReloadSystemMetrics",
    "GetDesktopDpi",
    "CreateRectangleGeometry",
    "CreateRoundedRectangleGeometry",
    "CreateEllipseGeometry",
    "CreateGeometryGroup",
    "CreateTransformedGeometry",
    "CreatePathGeometry",
    "CreateStrokeStyle",
    "CreateDrawingStateBlock",
    "CreateWicBitmapRenderTarget",
    "CreateHwndRenderTarget",
    "CreateDxgiSurfaceRenderTarget",
    "CreateDCRenderTarget",
];

/// ID2D1RenderTarget's methods after IUnknown's (ID2D1Resource's first).
const TARGET: &[&str] = &[
    "GetFactory",
    "CreateBitmap",
    "CreateBitmapFromWicBitmap",
    "CreateSharedBitmap",
    "CreateBitmapBrush",
    "CreateSolidColorBrush",
    "CreateGradientStopCollection",
    "CreateLinearGradientBrush",
    "CreateRadialGradientBrush",
    "CreateCompatibleRenderTarget",
    "CreateLayer",
    "CreateMesh",
    "DrawLine",
    "DrawRectangle",
    "FillRectangle",
    "DrawRoundedRectangle",
    "FillRoundedRectangle",
    "DrawEllipse",
    "FillEllipse",
    "DrawGeometry",
    "FillGeometry",
    "FillMesh",
    "FillOpacityMask",
    "DrawBitmap",
    "DrawText",
    "DrawTextLayout",
    "DrawGlyphRun",
    "SetTransform",
    "GetTransform",
    "SetAntialiasMode",
    "GetAntialiasMode",
    "SetTextAntialiasMode",
    "GetTextAntialiasMode",
    "SetTextRenderingParams",
    "GetTextRenderingParams",
    "SetTags",
    "GetTags",
    "PushLayer",
    "PopLayer",
    "Flush",
    "SaveDrawingState",
    "RestoreDrawingState",
    "PushAxisAlignedClip",
    "PopAxisAlignedClip",
    "Clear",
    "BeginDraw",
    "EndDraw",
    "GetPixelFormat",
    "SetDpi",
    "GetDpi",
    "GetSize",
    "GetPixelSize",
    "GetMaximumBitmapSize",
    "IsSupported",
];

/// ID2D1SolidColorBrush's methods after IUnknown's.
const BRUSH: &[&str] = &["GetFactory", "SetOpacity", "SetTransform", "GetOpacity", "GetTransform", "SetColor", "GetColor"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Factory,
    Target,
    Brush,
    HwndTarget,
    BitmapTarget,
    Bitmap,
    BitmapBrush,
}

const KINDS: [Kind; 7] = [Kind::Factory, Kind::Target, Kind::Brush, Kind::HwndTarget, Kind::BitmapTarget, Kind::Bitmap, Kind::BitmapBrush];

/// ID2D1BitmapBrush's methods after IUnknown's.
const BITMAP_BRUSH: &[&str] = &[
    "GetFactory", "SetOpacity", "SetTransform", "GetOpacity", "GetTransform", "SetExtendModeX", "SetExtendModeY", "SetInterpolationMode",
    "SetBitmap", "GetExtendModeX", "GetExtendModeY", "GetInterpolationMode", "GetBitmap",
];

/// ID2D1Bitmap's methods after IUnknown's.
const BITMAP_SLOTS: &[&str] = &["GetFactory", "GetSize", "GetPixelSize", "GetPixelFormat", "GetDpi", "CopyFromBitmap", "CopyFromRenderTarget", "CopyFromMemory"];

/// An interface's methods after IUnknown's, in vtable order (a target's
/// own after ID2D1RenderTarget's are [`added`]).
pub(super) fn methods(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => FACTORY,
        Kind::Target | Kind::HwndTarget | Kind::BitmapTarget => TARGET,
        Kind::Brush => BRUSH,
        Kind::Bitmap => BITMAP_SLOTS,
        Kind::BitmapBrush => BITMAP_BRUSH,
    }
}

/// What an interface adds after ID2D1RenderTarget's methods.
pub(super) fn added(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::HwndTarget => &["CheckWindowState", "Resize", "GetHwnd"],
        Kind::BitmapTarget => &["GetBitmap"],
        _ => &[],
    }
}

const IID_UNKNOWN: &str = "00000000-0000-0000-c000-000000000046";
pub(super) const IID_FACTORY: &str = "06152247-6f50-465a-9245-118bfd3b6007";
const IID_RESOURCE: &str = "2cd90691-12e2-11dc-9fed-001143a055f9";

/// The interfaces each object answers QueryInterface for, beyond
/// IUnknown (a factory is no ID2D1Resource, as Windows answered).
pub(super) fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &[IID_FACTORY],
        Kind::Target => &[IID_RESOURCE, "2cd90694-12e2-11dc-9fed-001143a055f9"],
        Kind::Brush => &[IID_RESOURCE, "2cd906a8-12e2-11dc-9fed-001143a055f9", "2cd906a9-12e2-11dc-9fed-001143a055f9"],
        Kind::HwndTarget => &[IID_RESOURCE, "2cd90694-12e2-11dc-9fed-001143a055f9", "2cd90698-12e2-11dc-9fed-001143a055f9"],
        Kind::BitmapTarget => &[IID_RESOURCE, "2cd90694-12e2-11dc-9fed-001143a055f9", "2cd90695-12e2-11dc-9fed-001143a055f9"],
        Kind::Bitmap => &[IID_RESOURCE, "a2296057-ea42-4099-983b-539fb6505426"],
        Kind::BitmapBrush => &[IID_RESOURCE, "2cd906a8-12e2-11dc-9fed-001143a055f9", "2cd906aa-12e2-11dc-9fed-001143a055f9"],
    }
}

fn prefix(kind: Kind) -> String {
    format!("D2D_{kind:?}_")
}

/// Every vtable method's entry-point name, and the factory function.
pub fn entry_names() -> Vec<String> {
    let mut names = vec!["D2D1CreateFactory".to_owned()];
    for kind in KINDS {
        for method in UNKNOWN.iter().chain(methods(kind)).chain(added(kind)) {
            names.push(format!("{}{method}", prefix(kind)));
        }
    }
    names
}

/// Parameters of a function (64-bit: read whole, more than any takes).
pub fn arg_count(name: &str) -> Option<usize> {
    if name == "D2D1CreateFactory" {
        return Some(4);
    }
    name.starts_with("D2D_").then_some(10)
}

/// A GUID's bytes from its text.
pub(super) fn guid(text: &str) -> [u8; 16] {
    let hex: Vec<u8> = text.bytes().filter(|c| *c != b'-').collect();
    let byte = |i: usize| core::str::from_utf8(&hex[i * 2..i * 2 + 2]).ok().and_then(|s| u8::from_str_radix(s, 16).ok()).unwrap_or(0);
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for (i, o) in out.iter_mut().enumerate().skip(8) {
        *o = byte(i);
    }
    out
}

/// The WIC pixel formats a target is made on.
pub(super) const WIC_8BPP_ALPHA: &str = "e6cd0116-eeba-4161-aa85-27dd9fb3a895";
pub(super) const WIC_32BPP_PBGRA: &str = "6fddc324-4e03-4bfe-b185-3d77768dc910";
pub(super) const WIC_32BPP_BGR: &str = "6fddc324-4e03-4bfe-b185-3d77768dc90e";

// ── Objects ──

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Target {
    pub(super) factory: u32,
    /// Where its pixels are, and their size.
    pub(super) backing: Backing,
    pub(super) width: u32,
    pub(super) height: u32,
    /// DXGI format and alpha mode.
    pub(super) format: u32,
    pub(super) alpha: u32,
    pub(super) dpi: (f32, f32),
    pub(super) transform: [f32; 6],
    pub(super) antialias: u32,
    pub(super) text_antialias: u32,
    /// Between BeginDraw and EndDraw, and the error EndDraw is to give.
    pub(super) drawing: bool,
    pub(super) error: u64,
    pub(super) tags: (u64, u64),
    /// PushAxisAlignedClip's, the last pushed last.
    pub(super) clips: Vec<shapes::Clip>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Backing {
    /// The program's IWICBitmap (a reference held).
    Wic(u64),
    /// OTW's buffer (`State::buffers`), shown in the window at EndDraw.
    Window(u32),
    /// OTW's buffer of a compatible render target.
    Compatible,
}

impl Target {
    /// A target at its defaults.
    pub(super) fn new(factory: u32, backing: Backing, width: u32, height: u32, format: u32, alpha: u32) -> Self {
        Target { factory, backing, width, height, format, alpha, dpi: (96.0, 96.0), transform: IDENTITY, antialias: 0, text_antialias: 0, drawing: false, error: S_OK, tags: (0, 0), clips: Vec::new() }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Object {
    Factory,
    Target(Target),
    Bitmap(bitmap::Bitmap),
    BitmapBrush(bitmap::BitmapBrush),
    /// Colour (r, g, b, a), opacity, transform.
    Brush { factory: u32, color: [f32; 4], opacity: f32, transform: [f32; 6] },
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Factory => Kind::Factory,
            Object::Target(t) => match t.backing {
                Backing::Window(_) => Kind::HwndTarget,
                Backing::Wic(_) => Kind::Target,
                Backing::Compatible => Kind::BitmapTarget,
            },
            Object::Bitmap(_) => Kind::Bitmap,
            Object::BitmapBrush(_) => Kind::BitmapBrush,
            Object::Brush { .. } => Kind::Brush,
        }
    }
}

#[derive(Default)]
pub struct State {
    /// Each object and its references.
    pub(super) objects: HashMap<u32, (Object, u32)>,
    vtables: HashMap<Kind, u32>,
    /// The pixels of the targets OTW keeps itself, BGRA rows of the
    /// target's width.
    pub(super) buffers: HashMap<u32, Vec<u8>>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "d2d::State({} objects)", self.objects.len())
    }
}

fn traced() -> bool {
    std::env::var_os("OTW_TRACE_D2D").is_some() || crate::win32::stub_missing()
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = UNKNOWN.iter().chain(methods(kind)).chain(added(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let size = memory.ptr_size();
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
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, (object, 1));
    va
}

pub(super) fn object(ctx: &ApiContext, va: u64) -> Option<Object> {
    let va = u32::try_from(va).ok()?;
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(o, _)| o.clone())
}

fn set_object(ctx: &ApiContext, va: u64, object: Object) {
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&(va as u32)) {
        entry.0 = object;
    }
}

fn add_ref(ctx: &ApiContext, va: u32) {
    if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&va) {
        entry.1 += 1;
    }
}

fn floats<const N: usize>(memory: &mut dyn GuestMemory, at: u64) -> Option<[f32; N]> {
    let bytes = memory.read_bytes_at(at, N * 4)?;
    Some(std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]))))
}

fn put_floats(memory: &mut dyn GuestMemory, at: u64, values: &[f32]) {
    if at != 0 {
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        let _ = memory.write_bytes_at(at, &bytes);
    }
}

fn put64(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    if at != 0 {
        let _ = memory.write_bytes_at(at, &value.to_le_bytes());
    }
}

fn read32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    memory.read_bytes_at(at, 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

// ── The program's bitmap, through its vtable ──

/// IWICBitmapSource::GetSize and GetPixelFormat, IWICBitmap::Lock, and
/// IWICBitmapLock::GetStride and GetDataPointer: their slots.
const SOURCE_GET_SIZE: u32 = 3;
const SOURCE_GET_PIXEL_FORMAT: u32 = 4;
const BITMAP_LOCK: u32 = 8;
const LOCK_GET_STRIDE: u32 = 4;
const LOCK_GET_DATA_POINTER: u32 = 5;
const RELEASE: u32 = 2;
const ADD_REF: u32 = 1;
/// WICBitmapLockRead | WICBitmapLockWrite.
const LOCK_READ_WRITE: u64 = 3;

/// Method `slot` of the program's object `this`, None if it has none.
fn vcall(memory: &mut dyn GuestMemory, this: u64, slot: u32, args: &[u64]) -> Option<u64> {
    let size = u64::from(memory.ptr_size());
    let table = if this == 0 { 0 } else { read_ptr(memory, this) };
    if table == 0 || read_ptr(memory, table + u64::from(slot) * size) == 0 {
        return None;
    }
    crate::win32::nt6::typeinfo::call_method(memory, this, slot, args)
}

fn failed(hr: Option<u64>) -> bool {
    hr.is_none_or(|hr| (hr as u32) & 0x8000_0000 != 0)
}

/// Scratch memory of the process's for a call's out values.
fn scratch(ctx: &ApiContext, memory: &mut dyn GuestMemory, size: u32) -> Option<u32> {
    let at = ctx.shared.borrow_mut().heap.alloc(size)?;
    let _ = memory.write_bytes(at, &vec![0; size as usize]);
    Some(at)
}

/// The bitmap's size and pixel format.
fn bitmap_shape(ctx: &ApiContext, memory: &mut dyn GuestMemory, bitmap: u64) -> Option<(u32, u32, [u8; 16])> {
    let out = scratch(ctx, memory, 32)?;
    let at = u64::from(out);
    let sized = vcall(memory, bitmap, SOURCE_GET_SIZE, &[at, at + 4]);
    let formatted = vcall(memory, bitmap, SOURCE_GET_PIXEL_FORMAT, &[at + 8]);
    let shape = (!failed(sized) && !failed(formatted)).then(|| {
        let format = memory.read_bytes(out + 8, 16).unwrap_or_default();
        (read32(memory, at), read32(memory, at + 4), format.try_into().unwrap_or([0; 16]))
    });
    ctx.shared.borrow_mut().heap.free(out);
    shape
}

/// The pixels of target `this`, locked for writing: `change` gets the rows
/// (`stride` bytes apart) and what it leaves is written back.
pub(super) fn with_pixels(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, change: impl FnOnce(&mut [u8], usize)) {
    let bitmap = match target.backing {
        Backing::Wic(bitmap) => bitmap,
        Backing::Window(_) | Backing::Compatible => {
            let taken = ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.remove(&(this as u32));
            if let Some(mut bytes) = taken {
                change(&mut bytes, target.width as usize * if target.format == A8 { 1 } else { 4 });
                ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.insert(this as u32, bytes);
            }
            return;
        }
    };
    let Some(out) = scratch(ctx, memory, 32) else { return };
    let at = u64::from(out);
    if !failed(vcall(memory, bitmap, BITMAP_LOCK, &[0, LOCK_READ_WRITE, at])) {
        let lock = read_ptr(memory, at);
        let strode = vcall(memory, lock, LOCK_GET_STRIDE, &[at + 8]);
        let pointed = vcall(memory, lock, LOCK_GET_DATA_POINTER, &[at + 12, at + 16]);
        let (stride, size, data) = (read32(memory, at + 8) as usize, read32(memory, at + 12) as usize, read_ptr(memory, at + 16));
        if !failed(strode) && !failed(pointed) && data != 0 && size > 0 {
            if let Some(mut bytes) = memory.read_bytes_at(data, size) {
                change(&mut bytes, stride);
                let _ = memory.write_bytes_at(data, &bytes);
            }
        }
        vcall(memory, lock, RELEASE, &[]);
    }
    ctx.shared.borrow_mut().heap.free(out);
}

// ── Calls ──

/// A call: D2D1CreateFactory, or a method through a vtable.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let ok = |value: u64| Some(ApiOutcome::wide(value, 10));
    if name == "D2D1CreateFactory" {
        return ok(create_factory(ctx, memory, a));
    }
    let rest = name.strip_prefix("D2D_")?;
    let (_, method) = rest.split_once('_')?;
    let this = a.first().copied().unwrap_or(0);
    let Some(here) = object(ctx, this) else {
        if traced() {
            eprintln!("[d2d] {name}: {this:#x} is not an object of OTW's");
        }
        return ok(E_INVALIDARG);
    };
    match method_call(ctx, memory, this, here, method, a) {
        Reply::Value(value) => ok(value),
        Reply::Float(value) => {
            memory.set_xmm0(u64::from(value.to_bits()));
            ok(0)
        }
    }
}

/// What a method gives back: a value in RAX, or a FLOAT in XMM0.
pub(super) enum Reply {
    Value(u64),
    Float(f32),
}

/// D2D1CreateFactory(type, &iid, &options, &factory).
fn create_factory(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let out = arg(3);
    if out != 0 {
        write_ptr(memory, out, 0);
    }
    // D2D1_FACTORY_TYPE: single- or multi-threaded.
    if arg(0) > 1 || out == 0 {
        return E_INVALIDARG;
    }
    let iid = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
    if iid != guid(IID_UNKNOWN) && iid != guid(IID_FACTORY) {
        if traced() {
            eprintln!("[d2d] D2D1CreateFactory: no interface {iid:02x?} (only ID2D1Factory)");
        }
        return E_NOINTERFACE;
    }
    let factory = new_object(ctx, memory, Object::Factory);
    write_ptr(memory, out, u64::from(factory));
    S_OK
}

/// The pixel format a target takes on a bitmap of `bitmap` format, given
/// what was asked (DXGI format, alpha mode; 0 is "the bitmap's"): the
/// format and alpha mode it reports, or the HRESULT.
pub(super) fn target_format(bitmap: &[u8; 16], format: u32, alpha: u32) -> Result<(u32, u32), u64> {
    if *bitmap == guid(WIC_8BPP_ALPHA) {
        if format != 0 && format != A8 {
            return Err(E_INVALIDARG);
        }
        return match alpha {
            PREMULTIPLIED => Ok((A8, PREMULTIPLIED)),
            0 | STRAIGHT => Ok((A8, STRAIGHT)),
            _ => Err(E_INVALIDARG),
        };
    }
    let (wanted, given) = if *bitmap == guid(WIC_32BPP_PBGRA) {
        (&[0, PREMULTIPLIED][..], PREMULTIPLIED)
    } else if *bitmap == guid(WIC_32BPP_BGR) {
        (&[0, IGNORE][..], IGNORE)
    } else {
        return Err(WINCODEC_ERR_UNSUPPORTEDPIXELFORMAT);
    };
    if (format != 0 && format != BGRA) || !wanted.contains(&alpha) {
        return Err(E_INVALIDARG);
    }
    Ok((BGRA, given))
}

/// CreateWicBitmapRenderTarget(bitmap, &properties, &target).
fn create_target(ctx: &ApiContext, memory: &mut dyn GuestMemory, factory: u32, bitmap: u64, props: u64, out: u64) -> u64 {
    if out != 0 {
        write_ptr(memory, out, 0);
    }
    if bitmap == 0 || props == 0 || out == 0 {
        // (Windows' reads through a NULL bitmap and faults.)
        return E_INVALIDARG;
    }
    // D2D1_RENDER_TARGET_PROPERTIES: type, pixel format (format, alpha),
    // dpi x, dpi y, usage, minimum level.
    let (format, alpha) = (read32(memory, props + 4), read32(memory, props + 8));
    let dpi = floats::<2>(memory, props + 12).unwrap_or([0.0; 2]);
    let Some((width, height, pixel_format)) = bitmap_shape(ctx, memory, bitmap) else { return E_INVALIDARG };
    let (format, alpha) = match target_format(&pixel_format, format, alpha) {
        Ok(taken) => taken,
        Err(hr) => return hr,
    };
    let dpi = if dpi[0] > 0.0 && dpi[1] > 0.0 { (dpi[0], dpi[1]) } else { (96.0, 96.0) };
    vcall(memory, bitmap, ADD_REF, &[]);
    add_ref(ctx, factory);
    let target = Target { dpi, ..Target::new(factory, Backing::Wic(bitmap), width, height, format, alpha) };
    let made = new_object(ctx, memory, Object::Target(target));
    write_ptr(memory, out, u64::from(made));
    S_OK
}

/// An object's last reference given back: what it held is let go.
fn released(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, object: Object) {
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.remove(&(this as u32));
    ctx.shared.borrow_mut().heap.free(this as u32);
    match object {
        Object::Target(target) => {
            match target.backing {
                Backing::Wic(bitmap) => {
                    vcall(memory, bitmap, RELEASE, &[]);
                }
                Backing::Window(_) | Backing::Compatible => {
                    ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.remove(&(this as u32));
                }
            }
            release(ctx, memory, target.factory);
        }
        Object::Brush { factory, .. } => {
            release(ctx, memory, factory);
        }
        Object::Bitmap(bitmap) => {
            if bitmap.held == 0 {
                ctx.shared.borrow_mut().ext.get_mut::<State>().buffers.remove(&bitmap.buffer);
            } else {
                release(ctx, memory, bitmap.held);
            }
            release(ctx, memory, bitmap.factory);
        }
        Object::BitmapBrush(brush) => {
            release(ctx, memory, brush.bitmap);
            release(ctx, memory, brush.factory);
        }
        Object::Factory => {}
    }
}

fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u32) -> u32 {
    let (refs, object) = {
        let mut shared = ctx.shared.borrow_mut();
        let Some(entry) = shared.ext.get_mut::<State>().objects.get_mut(&this) else { return 0 };
        entry.1 = entry.1.saturating_sub(1);
        (entry.1, entry.0.clone())
    };
    if refs == 0 {
        released(ctx, memory, u64::from(this), object);
    }
    refs
}

/// Where a Create method that is not served writes its NULL object.
fn out_of(method: &str) -> Option<usize> {
    Some(match method {
        "CreatePathGeometry" | "CreateMesh" => 1,
        "CreateRectangleGeometry" | "CreateRoundedRectangleGeometry" | "CreateEllipseGeometry" | "CreateDCRenderTarget" | "CreateLayer" => 2,
        "CreateTransformedGeometry" | "CreateDrawingStateBlock" |"CreateDxgiSurfaceRenderTarget" | "CreateBitmapFromWicBitmap" => 3,
        "CreateGeometryGroup" | "CreateStrokeStyle" | "CreateSharedBitmap" |"CreateLinearGradientBrush" | "CreateRadialGradientBrush" => 4,
        "CreateGradientStopCollection" => 5,
        _ => return None,
    })
}

fn method_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, here: Object, method: &str, a: &[u64]) -> Reply {
    use Reply::{Float, Value};
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let kind = here.kind();
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes_at(arg(1), 16).unwrap_or_default();
            let known = iid == guid(IID_UNKNOWN) || interfaces(kind).iter().any(|g| iid == guid(g));
            if arg(2) != 0 {
                write_ptr(memory, arg(2), if known { this } else { 0 });
            }
            if !known {
                return Value(E_NOINTERFACE);
            }
            add_ref(ctx, this as u32);
            return Value(S_OK);
        }
        "AddRef" => {
            add_ref(ctx, this as u32);
            let refs = ctx.shared.borrow().ext.get::<State>().objects.get(&(this as u32)).map_or(0, |e| e.1);
            return Value(u64::from(refs));
        }
        "Release" => return Value(u64::from(release(ctx, memory, this as u32))),
        "GetFactory" => {
            let factory = match &here {
                Object::Target(t) => t.factory,
                Object::Brush { factory, .. } => *factory,
                Object::Bitmap(b) => b.factory,
                Object::BitmapBrush(b) => b.factory,
                Object::Factory => this as u32,
            };
            add_ref(ctx, factory);
            if arg(1) != 0 {
                write_ptr(memory, arg(1), u64::from(factory));
            }
            return Value(0);
        }
        _ => {}
    }
    if let Some(out) = out_of(method) {
        if arg(out) != 0 {
            write_ptr(memory, arg(out), 0);
        }
        if traced() {
            eprintln!("[d2d] {kind:?}.{method} is not implemented");
        }
        return Value(E_NOTIMPL);
    }
    match here {
        Object::Factory => Value(match method {
            "ReloadSystemMetrics" => S_OK,
            "GetDesktopDpi" => {
                put_floats(memory, arg(1), &[96.0]);
                put_floats(memory, arg(2), &[96.0]);
                0
            }
            "CreateWicBitmapRenderTarget" => create_target(ctx, memory, this as u32, arg(1), arg(2), arg(3)),
            "CreateHwndRenderTarget" => window::create(ctx, memory, this as u32, arg(1), arg(2), arg(3)),
            _ => E_NOTIMPL,
        }),
        Object::Brush { factory, color, opacity, transform } => match method {
            "SetOpacity" => {
                let opacity = float_arg(memory, a, 1, 0);
                set_object(ctx, this, Object::Brush { factory, color, opacity, transform });
                Value(0)
            }
            "GetOpacity" => Float(opacity),
            "SetTransform" => {
                let transform = floats::<6>(memory, arg(1)).unwrap_or(transform);
                set_object(ctx, this, Object::Brush { factory, color, opacity, transform });
                Value(0)
            }
            "GetTransform" => {
                put_floats(memory, arg(1), &transform);
                Value(0)
            }
            "SetColor" => {
                let color = floats::<4>(memory, arg(1)).unwrap_or(color);
                set_object(ctx, this, Object::Brush { factory, color, opacity, transform });
                Value(0)
            }
            "GetColor" => Value(returned(memory, arg(1), &color.map(f32::to_bits))),
            _ => Value(0),
        },
        Object::Target(target) => target_call(ctx, memory, this, target, method, a),
        Object::Bitmap(bitmap) => Value(bitmap::method(memory, &bitmap, method, a)),
        Object::BitmapBrush(brush) => bitmap::brush_method(ctx, memory, this, brush, method, a),
    }
}

/// A structure returned by a method: x64 code passes where it goes after
/// `this` and gets that address back.
fn returned(memory: &mut dyn GuestMemory, at: u64, words: &[u32]) -> u64 {
    if memory.is_arm64() || at == 0 {
        return 0;
    }
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(at, &bytes);
    at
}

fn target_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, mut target: Target, method: &str, a: &[u64]) -> Reply {
    use Reply::Value;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    if shapes::method(ctx, memory, this, &mut target, method, a) {
        return Value(0);
    }
    if let Some(value) = bitmap::target_method(ctx, memory, this, &mut target, method, a) {
        return Value(value);
    }
    let keep = |target: Target| set_object(ctx, this, Object::Target(target));
    match method {
        "CreateSolidColorBrush" => {
            // (&colour, &properties or NULL, &brush)
            let Some(color) = floats::<4>(memory, arg(1)) else { return Value(E_INVALIDARG) };
            let (opacity, transform) = match floats::<7>(memory, arg(2)).filter(|_| arg(2) != 0) {
                Some(p) => (p[0], [p[1], p[2], p[3], p[4], p[5], p[6]]),
                None => (1.0, IDENTITY),
            };
            add_ref(ctx, target.factory);
            let brush = new_object(ctx, memory, Object::Brush { factory: target.factory, color, opacity, transform });
            if arg(3) != 0 {
                write_ptr(memory, arg(3), u64::from(brush));
            }
            Value(S_OK)
        }
        "DrawTextLayout" => {
            if target.drawing {
                draw_text::draw_layout(ctx, memory, this, &target, a);
            } else {
                target.error = D2DERR_WRONG_STATE;
                keep(target);
            }
            Value(0)
        }
        "DrawGlyphRun" => {
            // (origin by value, &run, brush, measuring mode): the origin's
            // two FLOATs in one register for x64 code, in S0 and S1 for
            // ARM64 code (an HFA), the rest after them.
            let (origin, run, brush) = if memory.is_arm64() {
                ((f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32)), arg(1), arg(2))
            } else {
                ((f32::from_bits(arg(1) as u32), f32::from_bits((arg(1) >> 32) as u32)), arg(2), arg(3))
            };
            if !target.drawing {
                target.error = D2DERR_WRONG_STATE;
                keep(target);
                return Value(0);
            }
            draw_glyph_run(ctx, memory, this, &target, origin, run, brush);
            Value(0)
        }
        "BeginDraw" => {
            if target.drawing {
                target.error = D2DERR_WRONG_STATE;
            }
            target.drawing = true;
            keep(target);
            Value(0)
        }
        "EndDraw" | "Flush" => {
            put64(memory, arg(1), target.tags.0);
            put64(memory, arg(2), target.tags.1);
            if !target.drawing {
                return Value(D2DERR_WRONG_STATE);
            }
            let error = target.error;
            window::present(ctx, memory, this, &target);
            if method == "EndDraw" {
                target.drawing = false;
                target.error = S_OK;
                keep(target);
            }
            Value(error)
        }
        "SetTransform" => {
            if let Some(m) = floats::<6>(memory, arg(1)) {
                target.transform = m;
                keep(target);
            }
            Value(0)
        }
        "GetTransform" => {
            put_floats(memory, arg(1), &target.transform);
            Value(0)
        }
        "SetAntialiasMode" | "SetTextAntialiasMode" => {
            // A mode Direct2D does not have changes nothing.
            let mode = arg(1) as u32;
            if method == "SetAntialiasMode" && mode <= 1 {
                target.antialias = mode;
            } else if method == "SetTextAntialiasMode" && mode <= TEXT_ALIASED {
                target.text_antialias = mode;
            }
            keep(target);
            Value(0)
        }
        "GetAntialiasMode" => Value(u64::from(target.antialias)),
        "GetTextAntialiasMode" => Value(u64::from(target.text_antialias)),
        "SetTags" => {
            target.tags = (arg(1), arg(2));
            keep(target);
            Value(0)
        }
        "GetTags" => {
            put64(memory, arg(1), target.tags.0);
            put64(memory, arg(2), target.tags.1);
            Value(0)
        }
        "GetTextRenderingParams" => {
            if arg(1) != 0 {
                write_ptr(memory, arg(1), 0);
            }
            Value(0)
        }
        "GetPixelFormat" => Value(returned(memory, arg(1), &[target.format, target.alpha])),
        "GetPixelSize" => Value(returned(memory, arg(1), &[target.width, target.height])),
        "GetSize" => {
            let (w, h) = (target.width as f32 * 96.0 / target.dpi.0, target.height as f32 * 96.0 / target.dpi.1);
            Value(returned(memory, arg(1), &[w.to_bits(), h.to_bits()]))
        }
        "SetDpi" => {
            let (x, y) = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
            if x > 0.0 && y > 0.0 {
                target.dpi = (x, y);
                keep(target);
            }
            Value(0)
        }
        "GetDpi" => {
            put_floats(memory, arg(1), &[target.dpi.0]);
            put_floats(memory, arg(2), &[target.dpi.1]);
            Value(0)
        }
        _ => {
            if let Some(value) = window::method(ctx, memory, this, target, method, a) {
                return Value(value);
            }
            if traced() && !matches!(method, "SetTextRenderingParams"| "SaveDrawingState" | "RestoreDrawingState") {
                eprintln!("[d2d] Target.{method}: draws nothing in OTW");
            }
            Value(0)
        }
    }
}

/// The bytes Clear puts in each pixel: premultiplied BGRA (the alpha 255
/// when it is ignored), or the alpha of an A8 target.
pub(super) fn clear_pixel(target: &Target, color: [f32; 4]) -> Vec<u8> {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let a = if target.alpha == IGNORE { 1.0 } else { color[3] };
    let k = if target.alpha == STRAIGHT { 1.0 } else { a };
    if target.format == A8 {
        return vec![byte(color[3])];
    }
    vec![byte(color[2] * k), byte(color[1] * k), byte(color[0] * k), byte(a)]
}

/// DrawGlyphRun: the run's coverage in the brush's colour over the
/// target's pixels.
fn draw_glyph_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, origin: (f32, f32), run: u64, brush: u64) {
    let Some(Object::Brush { color, opacity, .. }) = object(ctx, brush) else { return };
    if run == 0 || (target.format == A8 && target.text_antialias == TEXT_CLEARTYPE) {
        // An A8 target has no channels to draw ClearType text in.
        return;
    }
    // DIPs through the world transform, then to pixels.
    let ppd = target.dpi.0 / 96.0;
    let m = target.transform;
    let m = [m[0], m[1], m[2], m[3], m[4] * ppd, m[5] * ppd];
    let Some(rendered) = render_run(ctx, memory, run, ppd, m, origin) else { return };
    paint_coverage(ctx, memory, this, target, rendered, color, opacity);
}

/// Rendered glyphs in `color` over the target's pixels, as its text
/// antialiasing and its clips have it.
pub(super) fn paint_coverage(ctx: &ApiContext, memory: &mut dyn GuestMemory, this: u64, target: &Target, rendered: crate::win32::fonts::Rendered, color: [f32; 4], opacity: f32) {
    let width = (rendered.right - rendered.left).max(0) as usize;
    if width == 0 {
        return;
    }
    let mut coverage = if target.text_antialias == TEXT_ALIASED { aliased_coverage(&rendered.coverage, width) } else { rendered.coverage };
    if !target.clips.is_empty() {
        for (i, c) in coverage.iter_mut().enumerate() {
            let (x, y) = (rendered.left + (i % width) as i32, rendered.top + (i / width) as i32);
            *c = (f32::from(*c) * shapes::left_by(&target.clips, x, y) + 0.5) as u8;
        }
    }
    let cleartype = target.format == BGRA && target.text_antialias != TEXT_ALIASED && target.text_antialias != 2;
    let paint = Paint { color, opacity, cleartype };
    let (left, top) = (rendered.left, rendered.top);
    let target = target.clone();
    with_pixels(ctx, memory, this, &target, |bytes, stride| blend(&target, bytes, stride, &coverage, width, (left, top), &paint));
}

/// What a glyph run is drawn with.
pub(super) struct Paint {
    pub(super) color: [f32; 4],
    pub(super) opacity: f32,
    /// ClearType: the colour channels only, the alpha bytes kept.
    pub(super) cleartype: bool,
}

/// Coverage (rows `width` wide, its first pixel at `at`) blended in
/// `paint` into the target's pixels (`stride` bytes a row), source over.
pub(super) fn blend(target: &Target, bytes: &mut [u8], stride: usize, coverage: &[u8], width: usize, at: (i32, i32), paint: &Paint) {
    let alpha = (paint.color[3] * paint.opacity).clamp(0.0, 1.0);
    let bpp = if target.format == A8 { 1 } else { 4 };
    // Premultiplied BGRA of the colour.
    let src = [paint.color[2] * alpha, paint.color[1] * alpha, paint.color[0] * alpha, alpha];
    for (i, &c) in coverage.iter().enumerate() {
        if c == 0 {
            continue;
        }
        let (x, y) = (at.0 + (i % width) as i32, at.1 + (i / width) as i32);
        if x < 0 || y < 0 || x as u32 >= target.width || y as u32 >= target.height {
            continue;
        }
        let k = f32::from(c) / 255.0;
        let offset = y as usize * stride + x as usize * bpp;
        let Some(px) = bytes.get_mut(offset..offset + bpp) else { continue };
        let over = |dst: u8, s: f32| -> u8 {
            let d = f32::from(dst) / 255.0;
            ((s * k + d * (1.0 - alpha * k)).clamp(0.0, 1.0) * 255.0 + 0.5) as u8
        };
        if bpp == 1 {
            px[0] = over(px[0], alpha);
            continue;
        }
        let channels = if paint.cleartype || target.alpha == IGNORE { 3 } else { 4 };
        for ch in 0..channels {
            px[ch] = over(px[ch], src[ch]);
        }
    }
}

#[cfg(test)]
#[path = "d2d_tests.rs"]
mod tests;

#[path = "d2d_window.rs"]
mod window;
#[path = "d2d_shapes.rs"]
mod shapes;
#[path = "d2d_bitmap.rs"]
mod bitmap;
#[path = "d2d_text.rs"]
mod draw_text;
