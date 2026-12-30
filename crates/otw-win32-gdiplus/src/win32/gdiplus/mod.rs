//! GDI+ (gdiplus.dll), the flat API that WinForms and System.Drawing draw
//! through, for 32-bit, x64 and ARM64 programs alike: images (loaded from
//! files and streams, made from memory, GDI bitmaps and icons, locked,
//! drawn scaled and through image attributes, saved), text (fonts and
//! families, string formats, DrawString and MeasureString with OTW's
//! TrueType fonts), paths, regions and clipping, world and page
//! transforms, pens and brushes (solid, hatch, linear and path gradients,
//! textures), smoothed or aliased.
//!
//! GDI+ draws itself here rather than through GDI: shapes become polygons
//! (`geom`), polygons coverage (`raster`), and coverage pixels through a
//! brush (`paint`), on a bitmap of its own or on a device context's
//! surface (`gdi::with_dc`). Objects are handles of OTW's that programs
//! never look inside.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::{
    kernel::pe::ImportName,
    win32::{
        dlls::{Answer, Dll},
        gfx, ApiContext, ApiOutcome, GuestMemory,
    },
};

mod driver;
pub mod exif;
pub mod geom;
pub mod gif;
pub mod hbitmap;
pub mod image;
pub mod jpegenc;
pub mod metafile;
pub mod outline;
pub mod paint;
pub mod raster;
pub mod region;
pub mod sig;
pub mod text;
pub mod tiff;

mod api;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod high_round21_tests;
#[cfg(test)]
mod hbitmap_tests;

use geom::{Matrix, Path, Pt, RectF, Stroke, IDENTITY};
use image::Bitmap;
use paint::Brush;
use raster::{Bounds, Mask};
use region::Region;
use text::StringFormat;

/// GpStatus values.
pub const OK: u32 = 0;
pub const GENERIC_ERROR: u32 = 1;
pub const INVALID_PARAMETER: u32 = 2;
pub const OUT_OF_MEMORY: u32 = 3;
pub const OBJECT_BUSY: u32 = 4;
pub const INSUFFICIENT_BUFFER: u32 = 5;
pub const NOT_IMPLEMENTED: u32 = 6;
pub const WRONG_STATE: u32 = 8;
pub const FILE_NOT_FOUND: u32 = 10;
pub const UNKNOWN_IMAGE_FORMAT: u32 = 13;
pub const FONT_FAMILY_NOT_FOUND: u32 = 14;
pub const PROPERTY_NOT_FOUND: u32 = 19;

/// GraphicsUnit.
pub const UNIT_WORLD: u32 = 0;
pub const UNIT_DISPLAY: u32 = 1;
pub const UNIT_PIXEL: u32 = 2;
pub const UNIT_POINT: u32 = 3;
pub const UNIT_INCH: u32 = 4;
pub const UNIT_DOCUMENT: u32 = 5;
pub const UNIT_MILLIMETER: u32 = 6;

pub const DPI: f32 = 96.0;

/// Pixels a unit is (at 96 DPI); world, display and pixel are 1.
pub fn unit_pixels(unit: u32) -> f32 {
    match unit {
        UNIT_POINT => DPI / 72.0,
        UNIT_INCH => DPI,
        UNIT_DOCUMENT => DPI / 300.0,
        UNIT_MILLIMETER => DPI / 25.4,
        _ => 1.0,
    }
}

/// A font: its family's name, size, style and the unit of the size.
#[derive(Clone, Debug, PartialEq)]
pub struct FontObj {
    pub family: String,
    pub size: f32,
    pub style: u32,
    pub unit: u32,
}

/// A pen: how it strokes (its alignment, compound bands and custom caps
/// too), what it paints with, its unit and transform.
#[derive(Clone, Debug)]
pub struct Pen {
    pub stroke: Stroke,
    pub brush: Brush,
    pub unit: u32,
    pub transform: Matrix,
}

/// Image attributes: a colour matrix, a colour key range, a remap table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attributes {
    pub matrix: Option<[[f32; 5]; 5]>,
    pub key: Option<(u32, u32)>,
    pub remap: Vec<(u32, u32)>,
    pub wrap: u32,
    pub no_op: bool,
}

impl Attributes {
    /// A pixel through the attributes.
    pub fn apply(&self, p: u32) -> u32 {
        if self.no_op {
            return p;
        }
        let mut p = p;
        if let Some((low, high)) = self.key {
            let inside = (0..3).all(|i| {
                let s = i * 8;
                let c = p >> s & 0xFF;
                (low >> s & 0xFF) <= c && c <= (high >> s & 0xFF)
            });
            if inside {
                return 0;
            }
        }
        if let Some(&(_, to)) = self.remap.iter().find(|(from, _)| *from == p) {
            p = to;
        }
        if let Some(m) = &self.matrix {
            let c = [(p >> 16 & 0xFF) as f32 / 255.0, (p >> 8 & 0xFF) as f32 / 255.0, (p & 0xFF) as f32 / 255.0, (p >> 24) as f32 / 255.0, 1.0];
            let out: Vec<u32> = (0..4).map(|j| ((0..5).map(|i| c[i] * m[i][j]).sum::<f32>().clamp(0.0, 1.0) * 255.0).round() as u32).collect();
            p = out[3] << 24 | out[0] << 16 | out[1] << 8 | out[2];
        }
        p
    }
}

/// Where a graphics draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    Dc { hdc: u32, hwnd: u32 },
    Image(u32),
}

/// What Save and BeginContainer keep.
#[derive(Clone, Debug)]
pub struct GState {
    pub world: Matrix,
    /// An enclosing container's transform and clip.
    pub base: Matrix,
    pub base_clip: Region,
    pub page_unit: u32,
    pub page_scale: f32,
    /// In device units.
    pub clip: Region,
    pub smoothing: u32,
    pub text_hint: u32,
    pub pixel_offset: u32,
    pub compositing_mode: u32,
    pub compositing_quality: u32,
    pub interpolation: u32,
    pub origin: (i32, i32),
    pub text_contrast: u32,
}

impl Default for GState {
    fn default() -> Self {
        GState {
            world: IDENTITY,
            base: IDENTITY,
            base_clip: Region::Infinite,
            page_unit: UNIT_DISPLAY,
            page_scale: 1.0,
            clip: Region::Infinite,
            smoothing: 0,
            text_hint: 0,
            pixel_offset: 0,
            compositing_mode: 0,
            compositing_quality: 0,
            interpolation: 3,
            origin: (0, 0),
            text_contrast: 4,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Graphics {
    pub target: Target,
    pub state: GState,
    pub saved: Vec<(u32, GState)>,
    pub next_save: u32,
    /// A DC GdipGetDC made for an image's graphics: DC, bitmap, the bitmap
    /// it replaced.
    pub dc_out: Option<(u32, u32, u32)>,
}

impl Graphics {
    pub fn new(target: Target) -> Graphics {
        Graphics { target, state: GState::default(), saved: Vec::new(), next_save: 1, dc_out: None }
    }

    pub fn page_factor(&self) -> f32 {
        unit_pixels(self.state.page_unit) * self.state.page_scale
    }

    /// World to device pixels.
    pub fn device(&self) -> Matrix {
        let pf = self.page_factor();
        self.state.world.then(&self.state.base).then(&Matrix::scale(pf, pf))
    }

    /// How far pixel centres sit from whole device coordinates: half a
    /// pixel unless the pixel offset mode is Half or HighQuality.
    pub fn offset(&self) -> f32 {
        if matches!(self.state.pixel_offset, 2 | 4) {
            0.0
        } else {
            0.5
        }
    }

    /// World to the rasterizer's pixels.
    pub fn raster(&self) -> Matrix {
        let d = self.offset();
        self.device().then(&Matrix::translate(d, d))
    }

    pub fn smooth(&self) -> bool {
        matches!(self.state.smoothing, 2 | 4 | 5 | 6)
    }

    pub fn text_smooth(&self) -> bool {
        !matches!(self.state.text_hint, 1 | 2)
    }

    pub fn copy(&self) -> bool {
        self.state.compositing_mode == 1
    }

    /// The clip in device units, the container's included.
    pub fn clip(&self) -> Region {
        if self.state.base_clip.is_infinite() {
            return self.state.clip.clone();
        }
        self.state.base_clip.clone().combine(region::INTERSECT, self.state.clip.clone()).unwrap_or(Region::Empty)
    }
}

#[derive(Clone, Debug)]
pub enum Object {
    Image(Bitmap),
    Graphics(Graphics),
    Brush(Brush),
    Pen(Pen),
    Path(Path),
    Region(Region),
    Matrix(Matrix),
    Family(String),
    Font(FontObj),
    Format(StringFormat),
    Collection,
    Attributes(Attributes),
    LineCap(geom::CustomCap),
}

#[derive(Debug, Default)]
pub struct State {
    pub objects: HashMap<u32, Object>,
    next: u32,
    /// GenericDefault and GenericTypographic: made once, never deleted.
    generic: [u32; 2],
    /// Multi-frame saves under way (SaveFlag MultiFrame), by image.
    pub saves: HashMap<u32, Saving>,
    /// GdiplusStartup's tokens and the notification hooks taken (#1849).
    session: api::Session,
}

/// A multi-frame file being saved: its encoder, where it goes, the pages
/// so far.
#[derive(Clone, Debug)]
pub struct Saving {
    pub clsid: Vec<u8>,
    pub sink: metafile::Sink,
    pub pages: Vec<Bitmap>,
    pub params: image::Params,
    /// A stream's position when the save began, and what has been
    /// written to it since.
    pub start: u64,
    pub written: Vec<u8>,
}

pub type GdiplusState = State;

pub fn add(ctx: &ApiContext, object: Object) -> u32 {
    let mut shared = ctx.shared.borrow_mut();
    let state = shared.ext.get_mut::<State>();
    state.next += 1;
    let handle = 0x6E00_0000 + state.next * 0x10;
    state.objects.insert(handle, object);
    handle
}

pub fn get(ctx: &ApiContext, handle: u32) -> Option<Object> {
    ctx.shared.borrow().ext.get::<State>().objects.get(&handle).cloned()
}

/// Change an object in place: INVALID_PARAMETER when there is none, or
/// it is not what `edit` wants (it returns None).
pub fn edit(ctx: &ApiContext, handle: u32, change: impl FnOnce(&mut Object) -> Option<u32>) -> u32 {
    match ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&handle) {
        Some(object) => change(object).unwrap_or(INVALID_PARAMETER),
        None => INVALID_PARAMETER,
    }
}

pub fn remove(ctx: &ApiContext, handle: u32) -> Option<Object> {
    let mut shared = ctx.shared.borrow_mut();
    if shared.ext.get::<State>().generic.contains(&handle) {
        return None;
    }
    shared.ext.get_mut::<State>().objects.remove(&handle)
}

/// GenericDefault (0) or GenericTypographic (1).
pub fn generic_format(ctx: &ApiContext, which: usize) -> u32 {
    let existing = ctx.shared.borrow().ext.get::<State>().generic[which];
    if existing != 0 {
        return existing;
    }
    let format = if which == 0 { StringFormat::default() } else { StringFormat::typographic() };
    let handle = add(ctx, Object::Format(format));
    ctx.shared.borrow_mut().ext.get_mut::<State>().generic[which] = handle;
    handle
}

/// GDI+ in the DLL registry (#401): a 32-bit program's calls among the
/// DLLs served by name, a 64-bit one's with the other leaves.
pub struct Gdiplus;

/// What `leaves` registers.
pub static DLL: Gdiplus = Gdiplus;

impl Dll for Gdiplus {
    fn name(&self) -> &'static str {
        "gdiplus"
    }

    fn order(&self) -> u8 {
        20
    }

    fn arg_count32(&self, dll: &str, name: &str) -> Answer<usize> {
        dll.eq_ignore_ascii_case("gdiplus.dll").then(|| arg_count(name))
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> Answer<ApiOutcome> {
        dll.eq_ignore_ascii_case("gdiplus.dll").then(|| dispatch(ctx, memory, name, args))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> Answer<usize> {
        is_gdiplus(dll).then(|| name.as_str().and_then(arg_count))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> Answer<ApiOutcome> {
        is_gdiplus(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }
}

pub fn is_gdiplus(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("gdiplus.dll") || dll.eq_ignore_ascii_case("gdiplus")
}

/// Stack slots (32-bit) or parameters (64-bit) of a function.
pub fn arg_count(name: &str) -> Option<usize> {
    sig::signature(name).map(str::len)
}

/// A 32-bit program's call.
pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let sig = sig::signature(name)?;
    let mut raw: Vec<u64> = args.iter().map(|&a| a as u64).collect();
    raw.resize(sig.len(), 0);
    let status = api::call(ctx, memory, name, &Args(raw));
    // GdipAlloc returns a pointer, GdiplusShutdown and the notification
    // unhook nothing; the rest a status.
    Some(ApiOutcome::new(status, sig.len()))
}

/// A 64-bit (x64 or ARM64) program's call.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let sig = sig::signature(name)?;
    let arm64 = memory.is_arm64();
    let mut values = Vec::with_capacity(sig.len());
    for slot in sig::slots(sig, false, arm64) {
        values.push(match slot {
            sig::Slot::Int(i) => args.get(i).copied().unwrap_or(0),
            sig::Slot::FloatReg(i) => memory.xmm(i) & 0xFFFF_FFFF,
            sig::Slot::Stack(i) => args.get(8 + i).copied().unwrap_or(0),
        });
    }
    let status = api::call(ctx, memory, name, &Args(values));
    Some(ApiOutcome::wide(status as u64, sig.len()))
}

/// A call's parameters: integers, or floats' bits.
pub struct Args(pub Vec<u64>);

impl Args {
    pub fn u(&self, i: usize) -> u32 {
        self.0.get(i).copied().unwrap_or(0) as u32
    }

    pub fn i(&self, i: usize) -> i32 {
        self.u(i) as i32
    }

    pub fn f(&self, i: usize) -> f32 {
        f32::from_bits(self.u(i))
    }

    pub fn p(&self, i: usize) -> u64 {
        self.0.get(i).copied().unwrap_or(0)
    }

    /// An object a program hands back, whole: OTW's are below 4 GiB
    /// (`add`), so one above is none of them (u32::MAX, never one), though
    /// its low half may be one, which it must not use or delete (#2028).
    pub fn h(&self, i: usize) -> u32 {
        own(self.p(i))
    }
}

/// An object's value as a key of OTW's ([`Args::h`]).
pub fn own(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

// ── Guest memory ─────────────────────────────────────────────────────────
//
// The program's out pointers, buffers and in pointers at their whole
// addresses: a 64-bit program's heap and stack may be above 4 GiB (#1690).

pub fn read_dword(memory: &mut dyn GuestMemory, va: u64) -> Option<u32> {
    memory.read_bytes_at(va, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read_f32(memory: &mut dyn GuestMemory, va: u64) -> f32 {
    f32::from_bits(read_dword(memory, va).unwrap_or(0))
}

pub fn write_f32(memory: &mut dyn GuestMemory, va: u64, value: f32) {
    write_u32(memory, va, value.to_bits());
}

pub fn write_u32(memory: &mut dyn GuestMemory, va: u64, value: u32) {
    if va != 0 {
        let _ = memory.write_bytes_at(va, &value.to_le_bytes());
    }
}

/// A pointer of the process's width (a handle, a buffer's address).
pub fn write_pointer(memory: &mut dyn GuestMemory, va: u64, value: u64) {
    if va != 0 {
        crate::win32::nt6::typeinfo::write_ptr(memory, va, value);
    }
}

pub fn read_pointer(memory: &mut dyn GuestMemory, va: u64) -> u64 {
    if va == 0 {
        return 0;
    }
    crate::win32::nt6::typeinfo::read_ptr(memory, va)
}

pub fn write_handle(memory: &mut dyn GuestMemory, va: u64, handle: u32) -> u32 {
    if va == 0 {
        return INVALID_PARAMETER;
    }
    write_pointer(memory, va, u64::from(handle));
    OK
}

/// Points (GpPointF, or GpPoint with `int`).
pub fn read_points(memory: &mut dyn GuestMemory, va: u64, count: u32, int: bool) -> Vec<Pt> {
    let count = count.min(1 << 20) as usize;
    let bytes = memory.read_bytes_at(va, count * 8).unwrap_or_default();
    bytes
        .chunks_exact(8)
        .map(|c| {
            let a = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
            let b = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
            if int {
                (a as i32 as f32, b as i32 as f32)
            } else {
                (f32::from_bits(a), f32::from_bits(b))
            }
        })
        .collect()
}

pub fn write_points(memory: &mut dyn GuestMemory, va: u64, points: &[Pt], int: bool) {
    let mut bytes = Vec::with_capacity(points.len() * 8);
    for &(x, y) in points {
        if int {
            bytes.extend_from_slice(&(x.round() as i32).to_le_bytes());
            bytes.extend_from_slice(&(y.round() as i32).to_le_bytes());
        } else {
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&y.to_le_bytes());
        }
    }
    let _ = memory.write_bytes_at(va, &bytes);
}

pub fn read_rect(memory: &mut dyn GuestMemory, va: u64, int: bool) -> RectF {
    let p = read_points(memory, va, 2, int);
    match p.as_slice() {
        [a, b] => RectF::new(a.0, a.1, b.0, b.1),
        _ => RectF::default(),
    }
}

pub fn write_rect(memory: &mut dyn GuestMemory, va: u64, r: RectF, int: bool) {
    if va != 0 {
        write_points(memory, va, &[(r.x, r.y), (r.w, r.h)], int);
    }
}

pub fn read_floats(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<f32> {
    let bytes = memory.read_bytes_at(va, count.min(1 << 20) as usize * 4).unwrap_or_default();
    bytes.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

pub fn read_u32s(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Vec<u32> {
    let bytes = memory.read_bytes_at(va, count.min(1 << 20) as usize * 4).unwrap_or_default();
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

/// A string argument: `length` units, or to its NUL when -1.
pub fn read_text(memory: &mut dyn GuestMemory, va: u64, length: i32) -> Vec<u16> {
    if va == 0 {
        return Vec::new();
    }
    if length < 0 {
        return read_wide(memory, va);
    }
    let bytes = memory.read_bytes_at(va, length.min(1 << 20) as usize * 2).unwrap_or_default();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

/// A NUL-terminated string's units (up to 32 Ki, as `unicode::read_wstr`).
pub fn read_wide(memory: &mut dyn GuestMemory, va: u64) -> Vec<u16> {
    let mut units = Vec::new();
    if va == 0 {
        return units;
    }
    while units.len() < 32768 {
        let Some(b) = memory.read_bytes_at(va + 2 * units.len() as u64, 2) else { break };
        let unit = u16::from_le_bytes([b[0], b[1]]);
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    units
}

/// `units` and their NUL written at `va`.
pub fn write_text(memory: &mut dyn GuestMemory, va: u64, units: &[u16]) {
    let bytes: Vec<u8> = units.iter().chain(&[0]).flat_map(|u| u.to_le_bytes()).collect();
    let _ = memory.write_bytes_at(va, &bytes);
}

/// A GDI function, called as the program would.
pub fn gdi(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value).unwrap_or(0)
}

/// An IStream's method `slot` (Read 3, Write 4, Seek 5): called through
/// the stream's whole address, vtable and method (a 64-bit program's may
/// be above 4 GiB, #1666); None with no stream or method.
fn stream_method(memory: &mut dyn GuestMemory, stream: u64, slot: u32, args: &[u64]) -> Option<u32> {
    crate::win32::clipboard::com_call_wide(memory, stream, slot, args)
}

/// The whole of an IStream from where it is, read through its vtable
/// (Read is method 3).
pub fn read_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64) -> Option<Vec<u8>> {
    let buffer = ctx.shared.borrow_mut().heap.alloc(0x1_0004)?;
    let mut data = Vec::new();
    loop {
        let _ = memory.write_u32(buffer + 0x1_0000, 0);
        let status = stream_method(memory, stream, 3, &[u64::from(buffer), 0x1_0000, u64::from(buffer + 0x1_0000)]);
        let got = memory.read_u32(buffer + 0x1_0000).unwrap_or(0).min(0x1_0000);
        data.extend(memory.read_bytes(buffer, got as usize).unwrap_or_default());
        if status.is_none_or(|s| s & 0x8000_0000 != 0) || got == 0 || data.len() > 64 << 20 {
            break;
        }
    }
    ctx.shared.borrow_mut().heap.free(buffer);
    Some(data)
}

/// Move an IStream's position (Seek is method 5; origin 0 from the
/// start, 1 from where it is, 2 from the end): where it is now.
pub fn seek_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, offset: i64, origin: u32) -> Option<u64> {
    if stream == 0 {
        return None;
    }
    let out = ctx.shared.borrow_mut().heap.alloc(8)?;
    let _ = memory.write_bytes(out, &[0; 8]);
    // The LARGE_INTEGER offset: one register for 64-bit code, two stack
    // slots for 32-bit code.
    let status = if memory.ptr_size() == 8 {
        stream_method(memory, stream, 5, &[offset as u64, u64::from(origin), u64::from(out)])
    } else {
        stream_method(memory, stream, 5, &[u64::from(offset as u32), u64::from((offset >> 32) as u32), u64::from(origin), u64::from(out)])
    };
    let at = memory.read_bytes(out, 8).map(|b| u64::from_le_bytes(b.try_into().unwrap_or([0; 8])));
    ctx.shared.borrow_mut().heap.free(out);
    status.filter(|s| s & 0x8000_0000 == 0).and(at)
}

/// Write bytes to an IStream (Write is method 4).
pub fn write_stream(ctx: &ApiContext, memory: &mut dyn GuestMemory, stream: u64, bytes: &[u8]) -> bool {
    if stream == 0 {
        return false;
    }
    let Some(buffer) = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32 + 8) else { return false };
    let _ = memory.write_bytes(buffer, bytes);
    let written = buffer + bytes.len() as u32;
    let status = stream_method(memory, stream, 4, &[u64::from(buffer), bytes.len() as u64, u64::from(written)]);
    ctx.shared.borrow_mut().heap.free(buffer);
    status.is_some_and(|s| s & 0x8000_0000 == 0)
}

// ── Images in program memory ─────────────────────────────────────────────

/// Read a bitmap's pixels from the program's memory when they live there.
pub fn sync_in(memory: &mut dyn GuestMemory, bitmap: &mut Bitmap) {
    if let Some((scan0, stride)) = bitmap.external {
        // A row at a time: the rows read in one buffer were up to the
        // whole picture again (512 MiB at 64 bits a pixel, #352).
        let row_bytes = image::stride_of(bitmap.width, bitmap.format);
        let format = bitmap.format;
        for y in 0..bitmap.height {
            let va = (scan0 as i64 + y as i64 * stride as i64) as u64;
            let mut row = memory.read_bytes_at(va, row_bytes).unwrap_or_default();
            row.resize(row_bytes, 0);
            bitmap.decode_rows((0, y, bitmap.width, 1), format, row_bytes, &row);
        }
    }
}

pub fn sync_out(memory: &mut dyn GuestMemory, bitmap: &Bitmap) {
    if let Some((scan0, stride)) = bitmap.external {
        let row_bytes = image::stride_of(bitmap.width, bitmap.format);
        let bytes = bitmap.encode_rows((0, 0, bitmap.width, bitmap.height), bitmap.format, row_bytes);
        for y in 0..bitmap.height as usize {
            let va = (scan0 as i64 + y as i64 * stride as i64) as u64;
            let _ = memory.write_bytes_at(va, &bytes[y * row_bytes..(y + 1) * row_bytes]);
        }
    }
}

/// An image, its pixels up to date.
pub fn image(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Bitmap> {
    let mut bitmap = match get(ctx, handle)? {
        Object::Image(b) => b,
        _ => return None,
    };
    if bitmap.external.is_some() {
        sync_in(memory, &mut bitmap);
    }
    Some(bitmap)
}

// ── Canvases ─────────────────────────────────────────────────────────────

/// What GDI+ draws on: pixels in device units, ARGB.
pub trait Canvas {
    fn bounds(&self) -> Bounds;
    fn get(&self, x: i32, y: i32) -> u32;
    fn put(&mut self, x: i32, y: i32, argb: u32);
    fn visible(&self, _x: i32, _y: i32) -> bool {
        true
    }
}

pub struct BitmapCanvas<'a>(pub &'a mut Bitmap);

impl Canvas for BitmapCanvas<'_> {
    fn bounds(&self) -> Bounds {
        (0, 0, self.0.width as i32, self.0.height as i32)
    }

    fn get(&self, x: i32, y: i32) -> u32 {
        self.0.get(x, y).unwrap_or(0)
    }

    fn put(&mut self, x: i32, y: i32, argb: u32) {
        self.0.set(x, y, argb);
    }
}

/// A device context's surface: device pixel (x, y) is the surface's
/// (x + off.0, y + off.1); its clip region decides what shows.
pub struct DcCanvas<'a, 'b> {
    pub target: &'a mut gfx::Target<'b>,
    pub off: (i32, i32),
}

impl Canvas for DcCanvas<'_, '_> {
    fn bounds(&self) -> Bounds {
        let r = self.target.clip.bounds().intersect(&self.target.surface.bounds());
        (r.left - self.off.0, r.top - self.off.1, r.right - self.off.0, r.bottom - self.off.1)
    }

    fn get(&self, x: i32, y: i32) -> u32 {
        0xFF00_0000 | self.target.surface.get(x + self.off.0, y + self.off.1).unwrap_or(0)
    }

    fn put(&mut self, x: i32, y: i32, argb: u32) {
        self.target.surface.put(x + self.off.0, y + self.off.1, argb & 0xFF_FFFF);
    }

    fn visible(&self, x: i32, y: i32) -> bool {
        self.target.clip.contains(x + self.off.0, y + self.off.1)
    }
}

/// Run `draw` on a graphics' canvas.
pub fn on_canvas(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: Target, draw: impl FnOnce(&mut dyn Canvas)) -> u32 {
    on_canvas_around(ctx, memory, target, None, draw)
}

/// [`on_canvas`] of a `draw` that draws only within the box of `points`
/// (rasterizer pixels; None: anywhere): of a DC on a DIB section, as a
/// double-buffered control paints into, only that much is read and
/// written back (#2997).
pub fn on_canvas_around(ctx: &ApiContext, memory: &mut dyn GuestMemory, target: Target, points: Option<&[Pt]>, draw: impl FnOnce(&mut dyn Canvas)) -> u32 {
    match target {
        Target::Image(handle) => {
            let taken = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.remove(&handle);
            let Some(Object::Image(mut bitmap)) = taken else {
                if let Some(other) = taken {
                    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(handle, other);
                }
                return INVALID_PARAMETER;
            };
            if bitmap.lock.is_some() {
                ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(handle, Object::Image(bitmap));
                return OBJECT_BUSY;
            }
            sync_in(memory, &mut bitmap);
            draw(&mut BitmapCanvas(&mut bitmap));
            sync_out(memory, &bitmap);
            ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(handle, Object::Image(bitmap));
            OK
        }
        Target::Dc { hdc, .. } => {
            let reach = |dctx: &crate::win32::gdi::DrawCtx| {
                let off = dctx.pt(0, 0);
                let on_surface = |&(x, y): &Pt| (f64::from(x) + f64::from(off.0), f64::from(y) + f64::from(off.1));
                crate::win32::gdi::reach::around(points?.iter().map(on_surface), 2.0)
            };
            crate::win32::gdi::with_dc_in(ctx, memory, hdc, reach, |target, dctx| {
                let off = dctx.pt(0, 0);
                let mut canvas = DcCanvas { target, off };
                draw(&mut canvas);
            });
            OK
        }
    }
}

/// The device bounds a graphics can draw in (its clip box).
pub fn canvas_bounds(ctx: &ApiContext, target: Target) -> RectF {
    match target {
        Target::Image(handle) => match get(ctx, handle) {
            Some(Object::Image(b)) => RectF::new(0.0, 0.0, b.width as f32, b.height as f32),
            _ => RectF::default(),
        },
        // (Nothing of the DC's picture is read for it.)
        Target::Dc { hdc, .. } => match crate::win32::gdi::clip_on_surface(ctx, hdc) {
            Some((r, off)) => RectF::new((r.left - off.0) as f32, (r.top - off.1) as f32, r.width() as f32, r.height() as f32),
            None => RectF::default(),
        },
    }
}

/// Paint coverage through a brush. `to_world` takes rasterizer pixels to
/// world coordinates; `origin` is the rendering origin (hatches).
pub fn paint_mask(canvas: &mut dyn Canvas, mask: &Mask, brush: &Brush, to_world: &Matrix, copy: bool, origin: (i32, i32)) {
    let hatch = matches!(brush, Brush::Hatch { .. });
    let solid = brush.solid();
    for row in 0..mask.h {
        let y = mask.y + row;
        for col in 0..mask.w {
            let cov = mask.cov[(row * mask.w + col) as usize];
            if cov == 0 {
                continue;
            }
            let x = mask.x + col;
            if !canvas.visible(x, y) {
                continue;
            }
            let src = match solid {
                Some(c) => c,
                None if hatch => brush.sample(x - origin.0, y - origin.1, to_world),
                None => brush.sample(x, y, to_world),
            };
            let dst = canvas.get(x, y);
            canvas.put(x, y, paint::blend(dst, src, cov, copy));
        }
    }
}

/// What a drawing call needs of its graphics, taken out of the state.
#[derive(Clone)]
pub struct Render {
    pub target: Target,
    pub raster: Matrix,
    pub to_world: Matrix,
    pub smooth: bool,
    pub copy: bool,
    pub clip: Region,
    pub offset: f32,
    pub origin: (i32, i32),
    pub interpolation: u32,
    pub device: Matrix,
    pub page_factor: f32,
    pub text_smooth: bool,
}

impl Render {
    pub fn of(g: &Graphics) -> Render {
        let raster = g.raster();
        Render {
            target: g.target,
            raster,
            to_world: raster.invert().unwrap_or(IDENTITY),
            smooth: g.smooth(),
            copy: g.copy(),
            clip: g.clip(),
            offset: g.offset(),
            origin: g.state.origin,
            interpolation: g.state.interpolation,
            device: g.device(),
            page_factor: g.page_factor(),
            text_smooth: g.text_smooth(),
        }
    }

    /// The clip's coverage over `bounds` (None: everything).
    pub fn clip_mask(&self, bounds: Bounds) -> Option<Mask> {
        if self.clip.is_infinite() {
            return None;
        }
        Some(self.clip.mask(&Matrix::translate(self.offset, self.offset), bounds))
    }

    /// Fill polygons (rasterizer pixels) through a brush.
    pub fn fill_polys(&self, canvas: &mut dyn Canvas, polys: &[Vec<Pt>], winding: bool, smooth: bool, brush: &Brush, extra_clip: Option<&Mask>) {
        let mut mask = raster::fill(polys, winding, smooth, canvas.bounds());
        if mask.is_empty() {
            return;
        }
        if let Some(clip) = self.clip_mask(mask.bounds()) {
            mask = mask.clipped(&clip);
        }
        if let Some(extra) = extra_clip {
            mask = mask.clipped(extra);
        }
        paint_mask(canvas, &mask, brush, &self.to_world, self.copy, self.origin);
    }

    /// Fill a path (world units).
    pub fn fill_path(&self, canvas: &mut dyn Canvas, path: &Path, brush: &Brush, smooth: bool, extra_clip: Option<&Mask>) {
        self.fill_polys(canvas, &self.path_polys(path), path.winding, smooth, brush, extra_clip);
    }

    /// The polygons of a path, in rasterizer pixels.
    pub fn path_polys(&self, path: &Path) -> Vec<Vec<Pt>> {
        path.flatten(&self.raster, 0.2).into_iter().map(|(p, _)| p).collect()
    }

    /// The polygons a pen strokes along a path, in rasterizer pixels.
    pub fn stroke_polys(&self, path: &Path, pen: &Pen) -> Vec<Vec<Pt>> {
        stroke_polys(&self.raster, self.page_factor, path, pen)
    }

    /// Stroke a path (world units) with a pen.
    pub fn draw_path(&self, canvas: &mut dyn Canvas, path: &Path, pen: &Pen) {
        let polys = self.stroke_polys(path, pen);
        self.fill_polys(canvas, &polys, true, self.smooth, &pen.brush, None);
    }
}

/// The polygons a pen strokes along a path through `raster` (world to
/// pixels); pens thinner than a pixel stroke one pixel wide (centred, in
/// one band). A pen's transform shapes the pen itself: the path is
/// widened in the pen's space and brought back, so a pen scaled (1, 4)
/// is four times as thick across a horizontal line and as thin as ever
/// across a vertical one.
pub fn stroke_polys(raster: &Matrix, page_factor: f32, path: &Path, pen: &Pen) -> Vec<Vec<Pt>> {
    let scale = raster.scale_factor();
    // A pen's width is in its unit; world units go through the transform.
    let width = if pen.unit == UNIT_WORLD || pen.unit == UNIT_DISPLAY || pen.unit == UNIT_PIXEL {
        pen.stroke.width
    } else {
        pen.stroke.width * unit_pixels(pen.unit) / page_factor.max(1e-6)
    };
    let [a, b, c, d, _, _] = pen.transform.0;
    let shape = Matrix([a, b, c, d, 0.0, 0.0]);
    let pen_scale = shape.scale_factor();
    let back = shape.invert().filter(|_| !shape.is_identity());
    if width * pen_scale.max(1e-6) * scale <= 1.0 {
        let figures = path.flatten(raster, 0.2);
        let thin = Stroke { width: 1.0, alignment: geom::ALIGN_CENTER, compound: Vec::new(), ..pen.stroke.clone() };
        return geom::widen(&figures, &thin);
    }
    let stroke = Stroke { width, ..pen.stroke.clone() };
    let tolerance = 0.2 / (scale * pen_scale.max(1e-6)).max(1e-6);
    let polys = match back {
        Some(back) => geom::widen(&path.flatten(&back, tolerance), &stroke).into_iter().map(|poly| poly.into_iter().map(|p| shape.apply(p)).collect()).collect(),
        None => geom::widen(&path.flatten(&IDENTITY, tolerance), &stroke),
    };
    polys.into_iter().map(|poly: Vec<Pt>| poly.into_iter().map(|p| raster.apply(p)).collect()).collect()
}

/// Draw `src` (its `src_rect`, pixels) onto the parallelogram `dst`
/// (rasterizer pixels: top-left, top-right, bottom-left corners).
#[allow(clippy::too_many_arguments)]
pub fn draw_image(canvas: &mut dyn Canvas, src: &Bitmap, src_rect: RectF, dst: [Pt; 3], interpolation: u32, attrs: Option<&Attributes>, clip: Option<&Region>, offset: f32, copy: bool) {
    let (p0, p1, p2) = (dst[0], dst[1], dst[2]);
    let to_dst = Matrix([p1.0 - p0.0, p1.1 - p0.1, p2.0 - p0.0, p2.1 - p0.1, p0.0, p0.1]);
    let Some(to_unit) = to_dst.invert() else { return };
    if src_rect.w == 0.0 || src_rect.h == 0.0 || src.width == 0 || src.height == 0 {
        return;
    }
    let p3 = (p1.0 + p2.0 - p0.0, p1.1 + p2.1 - p0.1);
    let b = RectF::bounding([p0, p1, p2, p3]);
    let bounds = raster::intersect(region::rect_bounds(b), canvas.bounds());
    if bounds.2 <= bounds.0 || bounds.3 <= bounds.1 {
        return;
    }
    let clip_mask = clip.filter(|c| !c.is_infinite()).map(|c| c.mask(&Matrix::translate(offset, offset), bounds));
    // Source pixels per destination pixel, each way (axis-aligned).
    let aligned = to_dst.is_axis_aligned();
    let fx = (src_rect.w / (p1.0 - p0.0)).abs();
    let fy = (src_rect.h / (p2.1 - p0.1)).abs();
    let nearest = interpolation == 5;
    let (sx0, sy0) = (src_rect.x.floor().max(0.0) as i32, src_rect.y.floor().max(0.0) as i32);
    let sx1 = (src_rect.right().ceil() as i32).min(src.width as i32) - 1;
    let sy1 = (src_rect.bottom().ceil() as i32).min(src.height as i32) - 1;
    if sx1 < sx0 || sy1 < sy0 {
        return;
    }
    let pixel = |x: i32, y: i32| -> u32 { src.pixels[(y.clamp(sy0, sy1) as u32 * src.width + x.clamp(sx0, sx1) as u32) as usize] };
    for y in bounds.1..bounds.3 {
        for x in bounds.0..bounds.2 {
            let (u, v) = to_unit.apply((x as f32 + 0.5, y as f32 + 0.5));
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            if !canvas.visible(x, y) {
                continue;
            }
            let cov = clip_mask.as_ref().map_or(255, |m| m.get(x, y));
            if cov == 0 {
                continue;
            }
            let (sx, sy) = (src_rect.x + u * src_rect.w, src_rect.y + v * src_rect.h);
            let color = if nearest || (aligned && (fx - 1.0).abs() < 1e-4 && (fy - 1.0).abs() < 1e-4) {
                pixel(sx.floor() as i32, sy.floor() as i32)
            } else if aligned && (fx > 1.5 || fy > 1.5) {
                // Shrinking: the average of the pixels under this one.
                let (hx, hy) = (fx.max(1.0) / 2.0, fy.max(1.0) / 2.0);
                let (ax, bx) = ((sx - hx).floor() as i32, ((sx + hx).ceil() as i32 - 1).max((sx - hx).floor() as i32));
                let (ay, by) = ((sy - hy).floor() as i32, ((sy + hy).ceil() as i32 - 1).max((sy - hy).floor() as i32));
                let mut acc = [0u32; 4];
                let mut n = 0;
                for yy in ay..=by {
                    for xx in ax..=bx {
                        let p = image::premultiply(pixel(xx, yy));
                        for (k, a) in acc.iter_mut().enumerate() {
                            *a += p >> (24 - 8 * k) & 0xFF;
                        }
                        n += 1;
                    }
                }
                let n = n.max(1);
                image::unpremultiply(acc.iter().enumerate().fold(0, |out, (k, a)| out | ((a + n / 2) / n) << (24 - 8 * k)))
            } else {
                // Bilinear, premultiplied.
                let (gx, gy) = (sx - 0.5, sy - 0.5);
                let (ix, iy) = (gx.floor() as i32, gy.floor() as i32);
                let (tx, ty) = (gx - ix as f32, gy - iy as f32);
                let q = [pixel(ix, iy), pixel(ix + 1, iy), pixel(ix, iy + 1), pixel(ix + 1, iy + 1)].map(image::premultiply);
                let w = [(1.0 - tx) * (1.0 - ty), tx * (1.0 - ty), (1.0 - tx) * ty, tx * ty];
                let mut out = 0u32;
                for shift in [24, 16, 8, 0] {
                    let c: f32 = (0..4).map(|k| (q[k] >> shift & 0xFF) as f32 * w[k]).sum();
                    out |= (c.round() as u32).min(255) << shift;
                }
                image::unpremultiply(out)
            };
            let color = attrs.map_or(color, |a| a.apply(color));
            let dst_pixel = canvas.get(x, y);
            canvas.put(x, y, paint::blend(dst_pixel, color, cov, copy));
        }
    }
}
