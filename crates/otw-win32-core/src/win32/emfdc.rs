//! GDI's enhanced metafiles.
//!
//! A metafile DC (`CreateEnhMetaFile`) is an information DC whose
//! drawing calls are kept as EMF records, laid out as Windows writes
//! them: the objects selected into it are created in the metafile first
//! (and deleted from it when the program deletes them), every drawing
//! record grows the picture's bounds in the reference device's pixels,
//! and `CloseEnhMetaFile` ends it with the header (its frame worked out
//! from those bounds unless the program gave one) and the EOF record.
//!
//! Playing (`PlayEnhMetaFile`, `EnumEnhMetaFile` and
//! `PlayEnhMetaFileRecord`) makes each record's GDI call again on the
//! target DC, under a world transform that takes the metafile's frame to
//! the rectangle asked for and its own mapping mode and transform, with
//! the objects it creates in a handle table: what was recorded comes
//! back as the same calls drew it.
//!
//! The records' layouts are `emf`'s, shared with GDI+'s player.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::kernel::pe::ImportName;
use crate::win32::emf::{self, emr, Dib, Point, Record, Rect as RectL, Xform};
use crate::win32::gdi::{self, Brush, GdiObject, GdiState, LogFont, STOCK_BASE};
use crate::win32::gfx::{Rect, Region, Surface};
use crate::win32::{unicode, ApiContext, ApiOutcome, GuestMemory, GuestMemoryAt};

/// What a metafile DC has recorded so far.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    header: emf::Header,
    /// The frame came from CreateEnhMetaFile (else it is the bounds').
    frame_given: bool,
    /// The records after the header.
    body: Vec<u8>,
    count: u32,
    /// The metafile's handle table: entry i is index i + 1 (0 is the
    /// metafile itself); 0 is a free entry.
    handles: Vec<u32>,
    in_use: u16,
    /// What was drawn, in device pixels (inclusive).
    bounds: Option<RectL>,
    /// The file to write it to.
    file: Option<std::path::PathBuf>,
    /// A path is being recorded (BeginPath): drawing does not grow the
    /// bounds.
    path: bool,
    path_bounds: Option<RectL>,
    palette: Vec<u32>,
    /// Whether the solid brush and pen SetDCBrushColor and SetDCPenColor
    /// made, while DC_BRUSH or DC_PEN was selected, are in the handle
    /// table (under `DC_BRUSH_OBJECT` and `DC_PEN_OBJECT`, #303).
    dc_brush: bool,
    dc_pen: bool,
}

/// The handle table's entries for the DC brush's and DC pen's colours
/// (no GDI handle is this small).
const DC_BRUSH_OBJECT: u32 = 1;
const DC_PEN_OBJECT: u32 = 2;

impl Recorder {
    fn new(device: (i32, i32), millimeters: (i32, i32), micrometers: (u32, u32), frame: Option<RectL>, description: Vec<u16>) -> Recorder {
        Recorder {
            header: emf::Header {
                bounds: emf::EMPTY,
                frame: frame.unwrap_or(emf::EMPTY),
                version: 0x10000,
                bytes: 0,
                records: 0,
                handles: 1,
                description,
                palette_entries: 0,
                device,
                millimeters,
                pixel_format: (0, 0),
                opengl: 0,
                micrometers,
            },
            frame_given: frame.is_some(),
            in_use: 1,
            ..Default::default()
        }
    }

    fn push(&mut self, rec: &Record) {
        self.body.extend(rec.bytes());
        self.count += 1;
    }

    /// The metafile's index of a GDI object, if it is in the table.
    fn find(&self, handle: u32) -> Option<u32> {
        self.handles.iter().position(|&h| h == handle).map(|i| i as u32 + 1)
    }

    /// A free entry for `handle`; the header counts the most in use.
    fn add(&mut self, handle: u32) -> u32 {
        let i = match self.handles.iter().position(|&h| h == 0) {
            Some(i) => i,
            None => {
                self.handles.push(0);
                self.handles.len() - 1
            }
        };
        self.handles[i] = handle;
        self.in_use += 1;
        if self.in_use > self.header.handles {
            self.header.handles += 1;
        }
        i as u32 + 1
    }

    /// DELETEOBJECT for a GDI object being deleted.
    fn delete(&mut self, handle: u32) {
        if let Some(index) = self.find(handle) {
            self.push(&Record::Value { kind: emr::DELETEOBJECT, value: index });
            self.handles[index as usize - 1] = 0;
            self.in_use -= 1;
        }
    }

    fn grow(&mut self, device: RectL) {
        let target = if self.path { &mut self.path_bounds } else { &mut self.bounds };
        *target = Some(match *target {
            None => device,
            Some(b) => [b[0].min(device[0]), b[1].min(device[1]), b[2].max(device[2]), b[3].max(device[3])],
        });
    }

    /// The file: header, records, EOF.
    /// SetDCBrushColor (or SetDCPenColor) with DC_BRUSH (DC_PEN)
    /// selected: the colour as a new solid brush (pen) selected in its
    /// place, the last one deleted first (Wine's EMF_DCBRUSH_BITS, from
    /// Windows).
    fn dc_color(&mut self, pen: bool, color: u32) {
        let object = if pen { DC_PEN_OBJECT } else { DC_BRUSH_OBJECT };
        if std::mem::replace(if pen { &mut self.dc_pen } else { &mut self.dc_brush }, true) {
            self.delete(object);
        }
        let index = self.add(object);
        self.push(&if pen { Record::CreatePen { handle: index, style: 0, width: (0, 0), color } } else { Record::CreateBrush { handle: index, style: 0, color, hatch: 0 } });
        self.push(&Record::Value { kind: emr::SELECTOBJECT, value: index });
    }

    fn finish(mut self) -> Vec<u8> {
        // The DC brush and pen go as the metafile is closed.
        if self.dc_brush {
            self.delete(DC_BRUSH_OBJECT);
        }
        if self.dc_pen {
            self.delete(DC_PEN_OBJECT);
        }
        self.push(&Record::Eof { palette: self.palette.clone() });
        let h = &mut self.header;
        h.bounds = self.bounds.unwrap_or(emf::EMPTY);
        if !self.frame_given {
            // The frame is the bounds in 0.01 mm of the reference device
            // (its whole millimetres), rounded: all 222 headers of the
            // caps1032b `frame` round (#1039).
            let scale = |v: i32, mm: i32, px: i32| (v as f64 * mm as f64 * 100.0 / px.max(1) as f64).round() as i32;
            let (b, mm, dev) = (h.bounds, h.millimeters, h.device);
            h.frame = [scale(b[0], mm.0, dev.0), scale(b[1], mm.1, dev.1), scale(b[2], mm.0, dev.0), scale(b[3], mm.1, dev.1)];
        }
        h.palette_entries = self.palette.len() as u32;
        h.records = self.count + 1;
        h.bytes = h.size() + self.body.len() as u32;
        let mut file = h.bytes();
        file.extend(self.body);
        file
    }
}

/// A metafile being played onto a DC.
#[derive(Clone, Debug)]
pub struct Playback {
    hdc: u32,
    /// The metafile's device pixels to the target's (the frame onto the
    /// rectangle, and the target's own mapping).
    init: Xform,
    state: MapState,
    saved: Vec<MapState>,
    /// The reference device, for the metric mapping modes.
    device: (i32, i32),
    millimeters: (i32, i32),
    /// The target's clip when playing started: what the metafile's clip
    /// is kept within.
    base_clip: Option<Region>,
    /// The handle table in guest memory and its size (a 64-bit program's
    /// table, given to PlayEnhMetaFileRecord, whole: #2080).
    table: u64,
    handles: u32,
}

/// The metafile's own mapping: its mapping mode, window and viewport,
/// and world transform.
#[derive(Clone, Debug)]
struct MapState {
    mode: u32,
    window_org: (f64, f64),
    window_ext: (f64, f64),
    viewport_org: (f64, f64),
    viewport_ext: (f64, f64),
    world: Xform,
}

impl Default for MapState {
    fn default() -> Self {
        MapState { mode: 1, window_org: (0.0, 0.0), window_ext: (1.0, 1.0), viewport_org: (0.0, 0.0), viewport_ext: (1.0, 1.0), world: emf::IDENTITY }
    }
}

/// `a` then `b`, as CombineTransform.
fn combine(a: &Xform, b: &Xform) -> Xform {
    [
        a[0] * b[0] + a[1] * b[2],
        a[0] * b[1] + a[1] * b[3],
        a[2] * b[0] + a[3] * b[2],
        a[2] * b[1] + a[3] * b[3],
        a[4] * b[0] + a[5] * b[2] + b[4],
        a[4] * b[1] + a[5] * b[3] + b[5],
    ]
}

fn apply(x: &Xform, p: (f32, f32)) -> (f32, f32) {
    (p.0 * x[0] + p.1 * x[2] + x[4], p.0 * x[1] + p.1 * x[3] + x[5])
}

// ── Guest calls ──────────────────────────────────────────────────────────

/// A GDI32 (or USER32) call, as the program would make it.
fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> u32 {
    try_call(ctx, memory, "GDI32.dll", name, args).unwrap_or(0)
}

fn try_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<u32> {
    crate::win32::dispatch_with_memory(ctx, memory, dll, &ImportName::ByName(name.into()), args, 0).map(|o| o.value)
}

/// Guest memory for a call's data, freed when done.
struct Scratch(Vec<u32>);

impl Scratch {
    fn new() -> Scratch {
        Scratch(Vec::new())
    }

    fn put(&mut self, ctx: &ApiContext, memory: &mut dyn GuestMemory, bytes: &[u8]) -> u32 {
        let va = ctx.shared.borrow_mut().heap.alloc(bytes.len().max(4) as u32).unwrap_or(0);
        if va != 0 {
            let _ = memory.write_bytes(va, bytes);
            self.0.push(va);
        }
        va
    }

    fn free(self, ctx: &ApiContext) {
        let shared = ctx.shared.borrow_mut();
        for va in self.0 {
            shared.heap.free(va);
        }
    }
}

fn words(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn points_bytes(points: &[Point]) -> Vec<u8> {
    points.iter().flat_map(|&(x, y)| [x.to_le_bytes(), y.to_le_bytes()]).flatten().collect()
}

/// `n` POINTs at `va`, a whole address (#2064).
fn read_points(memory: &mut dyn GuestMemory, va: u64, n: u32) -> Vec<Point> {
    let n = n.min(1 << 20) as usize;
    let bytes = memory.read_bytes_at(va, 8 * n).unwrap_or_default();
    bytes.chunks_exact(8).map(|c| (emf::i32_at(c, 0), emf::i32_at(c, 4))).collect()
}

/// The RECT at `va`, a whole address (#2019).
fn read_rect(memory: &mut dyn GuestMemory, va: impl Into<u64>) -> Option<RectL> {
    let b = memory.read_bytes_at(va.into(), 16)?;
    Some([0, 4, 8, 12].map(|i| emf::i32_at(&b, i)))
}

// ── Recording ────────────────────────────────────────────────────────────

/// Whether `hdc` is a metafile DC.
pub fn is_recording(ctx: &ApiContext, hdc: u32) -> bool {
    ctx.shared.borrow().gdi.emf.contains_key(&hdc)
}

/// The reference device: the screen, in pixels and millimetres (as
/// GetDeviceCaps gives them).
fn reference_device(ctx: &ApiContext) -> ((i32, i32), (i32, i32), (u32, u32)) {
    let (w, h) = ctx.shared.borrow().gui.screen;
    ((w, h), (gdi::screen_mm(w), gdi::screen_mm(h)), (gdi::screen_um(w), gdi::screen_um(h)))
}

/// A logical rectangle in the DC's device pixels, its corners in order.
fn to_device(attrs: &gdi::DcAttrs, r: RectL) -> RectL {
    let (l, t) = attrs.lp_to_dp(r[0], r[1]);
    let (rr, b) = attrs.lp_to_dp(r[2], r[3]);
    [l.min(rr), t.min(b), l.max(rr), t.max(b)]
}

fn bounds_of(points: &[Point]) -> Option<RectL> {
    let (&(x, y), rest) = points.split_first()?;
    Some(rest.iter().fold([x, y, x, y], |b, &(x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)]))
}

/// Record on `hdc`'s recorder (with its DC's attributes).
fn with_rec<R>(ctx: &ApiContext, hdc: u32, f: impl FnOnce(&mut Recorder, &gdi::DcAttrs) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    let gdi = &mut shared.gdi;
    let attrs = gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
    gdi.emf.get_mut(&hdc).map(|rec| f(rec, &attrs))
}

fn record(ctx: &ApiContext, hdc: u32, rec: Record) {
    with_rec(ctx, hdc, |r, _| r.push(&rec));
}

/// Record a drawing record whose logical bounds are `bounds`.
fn draw(ctx: &ApiContext, hdc: u32, rec: Record, bounds: Option<RectL>) {
    with_rec(ctx, hdc, |r, attrs| {
        r.push(&rec);
        if let Some(b) = bounds {
            r.grow(to_device(attrs, b));
        }
    });
}

/// A LOGFONTW and the rest of an EXTLOGFONTW, as Windows writes a font
/// record (full name and style empty, the PANOSE "no fit").
fn logfont_w(lf: &LogFont) -> Vec<u8> {
    let mut b = words(&[lf.height as u32, lf.width as u32, lf.escapement as u32, lf.orientation as u32, lf.weight as u32]);
    b.extend([lf.italic as u8, lf.underline as u8, lf.strike as u8, lf.charset, lf.out_precision, lf.clip_precision, lf.quality, lf.pitch]);
    let mut face: Vec<u16> = unicode::ansi_to_wide(&lf.face);
    face.resize(32, 0);
    face[31] = 0;
    b.extend(face.iter().flat_map(|c| c.to_le_bytes()));
    b.resize(92 + 128 + 64 + 4 * 4 + 4 + 4, 0);
    // Culture, then the PANOSE: PAN_NO_FIT throughout.
    b.extend([1u8; 10]);
    b.resize(320, 0);
    b
}

/// A surface as a DIB: 1 bit a pixel (no colour table, as a monochrome
/// pattern brush is written) or 24.
pub(crate) fn surface_dib(surface: &Surface, mono: bool) -> Dib {
    let (w, h) = (surface.width.max(0) as usize, surface.height.max(0) as usize);
    let bpp: usize = if mono { 1 } else { 24 };
    let stride = (w * bpp).div_ceil(32) * 4;
    let mut bits = vec![0u8; stride * h];
    for y in 0..h {
        let row = &mut bits[(h - 1 - y) * stride..(h - y) * stride];
        for x in 0..w {
            let p = surface.get(x as i32, y as i32).unwrap_or(0);
            if mono {
                if p & 0xFF_FFFF != 0 {
                    row[x / 8] |= 0x80 >> (x % 8);
                }
            } else {
                row[3 * x..3 * x + 3].copy_from_slice(&[p as u8, (p >> 8) as u8, (p >> 16) as u8]);
            }
        }
    }
    let bmi = [words(&[40, w as u32, h as u32]), (1u16).to_le_bytes().to_vec(), (bpp as u16).to_le_bytes().to_vec(), words(&[0, (stride * h) as u32, 0, 0, 0, 0])].concat();
    Dib { bmi, bits }
}

/// A MaskBlt or PlgBlt mask as a record keeps it: 1 bit a pixel, its
/// header without colours, bottom-up. A 1-bit DIB section's own bits (its
/// colour table aside: they are the mask's indices), the bits past the
/// width 0, as GetDIBits gives them; any other bitmap's white pixels.
fn mask_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, handle: u32) -> Option<Dib> {
    let bitmap = match ctx.shared.borrow().gdi.objects.get(&handle)? {
        GdiObject::Bitmap(b) => b.clone(),
        _ => return None,
    };
    let mut dib = surface_dib(&bitmap.surface, true);
    let Some(section) = bitmap.dib.as_ref().filter(|section| section.bpp == 1) else { return Some(dib) };
    let (w, h) = (section.width.unsigned_abs() as usize, section.height.unsigned_abs() as usize);
    let stride = w.div_ceil(32) * 4;
    let raw = memory.read_bytes(section.bits, stride * h)?;
    // (`dib`, made from the surface, has the section's size.)
    if dib.bits.len() != raw.len() {
        return Some(dib);
    }
    for line in 0..h {
        let from = if section.height > 0 { line } else { h - 1 - line };
        let row = &mut dib.bits[line * stride..(line + 1) * stride];
        row.copy_from_slice(&raw[from * stride..(from + 1) * stride]);
        for (i, byte) in row.iter_mut().enumerate() {
            let used = w.saturating_sub(8 * i).min(8) as u32;
            *byte &= !0xFFu8.checked_shr(used).unwrap_or(0);
        }
    }
    Some(dib)
}

/// The record that creates a GDI object in the metafile, at `index`.
fn create_record(object: &GdiObject, index: u32) -> Option<Record> {
    Some(match object {
        GdiObject::Pen(p) => match &p.ext {
            None => Record::CreatePen { handle: index, style: p.style, width: (p.width, 0), color: p.color },
            // An extended pen: its whole EXTLOGPEN (#304), as Wine's
            // test_emf_ExtCreatePen dump shows Windows writes it; a
            // pattern brush's bitmap after it (a monochrome one as
            // BS_PATTERN with no colour table, drawn in the DC's text and
            // background colours, any other as BS_DIBPATTERNPT).
            Some(ext) => {
                let (brush_style, hatch, dib) = match &ext.brush {
                    Brush::Pattern(surface) => {
                        let mono = surface.is_mono();
                        (if mono { 3 } else { 6 }, 0, Some(surface_dib(surface, mono)))
                    }
                    _ => (ext.brush_style, ext.hatch, None),
                };
                Record::ExtCreatePen { handle: index, style: p.style, width: p.width as u32, brush_style, color: p.color, hatch, entries: ext.entries.clone(), dib }
            }
        },
        GdiObject::Brush(Brush::Solid(c)) => Record::CreateBrush { handle: index, style: 0, color: *c, hatch: 0 },
        GdiObject::Brush(Brush::Null) => Record::CreateBrush { handle: index, style: 1, color: 0, hatch: 0 },
        GdiObject::Brush(Brush::Hatch(style, color)) => Record::CreateBrush { handle: index, style: 2, color: *color, hatch: *style },
        GdiObject::Brush(Brush::Pattern(surface)) => {
            let mono = surface.is_mono();
            // A monochrome pattern: DIB_PAL_INDICES, no colour table.
            Record::PatternBrush { kind: if mono { emr::CREATEMONOBRUSH } else { emr::CREATEDIBPATTERNBRUSHPT }, handle: index, usage: if mono { 2 } else { 0 }, dib: surface_dib(surface, mono) }
        }
        GdiObject::Font(lf) => Record::CreateFont { handle: index, logfont: logfont_w(lf) },
        GdiObject::Palette(entries) => Record::CreatePalette { handle: index, entries: entries.iter().map(|&c| gdi_rgb_to_entry(c)).collect() },
        _ => return None,
    })
}

/// A palette colour (0xRRGGBB) as a PALETTEENTRY (red first).
fn gdi_rgb_to_entry(c: u32) -> u32 {
    (c >> 16 & 0xFF) | (c & 0xFF00) | (c & 0xFF) << 16
}

/// The stock object `handle` is, by its GetStockObject index.
fn stock_index(handle: u32) -> Option<u32> {
    (GdiState::is_stock(handle) && handle < gdi::SYSBRUSH_BASE).then(|| (handle - STOCK_BASE) / 4)
}

/// SelectObject (and FillRgn's brush): the object's index in the
/// metafile, created there first if it is not yet; a stock object's with
/// the high bit. None for what a metafile does not take.
fn object_index(ctx: &ApiContext, hdc: u32, handle: u32, reuse: bool) -> Option<u32> {
    if let Some(i) = stock_index(handle).filter(|i| *i != 9) {
        return Some(emf::STOCK | i);
    }
    let object = ctx.shared.borrow().gdi.objects.get(&handle).cloned()?;
    with_rec(ctx, hdc, |r, _| {
        if reuse {
            if let Some(index) = r.find(handle) {
                return Some(index);
            }
        }
        let index = r.add(handle);
        match create_record(&object, index) {
            Some(rec) => {
                if let Record::CreatePalette { entries, .. } = &rec {
                    for e in entries {
                        if !r.palette.contains(e) {
                            r.palette.push(*e);
                        }
                    }
                }
                r.push(&rec);
                Some(index)
            }
            None => {
                r.handles[index as usize - 1] = 0;
                r.in_use -= 1;
                None
            }
        }
    })
    .flatten()
}

/// A region's RGNDATA (device units, in bands).
fn rgn_data(ctx: &ApiContext, rgn: u32) -> Option<emf::RgnData> {
    match ctx.shared.borrow().gdi.objects.get(&rgn) {
        Some(GdiObject::Region(region)) => {
            let rects = region.banded();
            let b = rects.iter().fold(Rect::default(), |acc, r| acc.union(r));
            Some(emf::RgnData { bounds: [b.left, b.top, b.right, b.bottom], rects: rects.iter().map(|r| [r.left, r.top, r.right, r.bottom]).collect() })
        }
        _ => None,
    }
}

/// The source of a blit as a DIB, in the format Windows records: a DIB
/// section's own (16 and 32 bits a pixel with their masks), a bitmap's
/// as 32 bits a pixel. With the source DC's world transform and
/// background colour.
pub(crate) fn source_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, src: u32) -> Option<(Dib, Xform, u32)> {
    let (bitmap, attrs) = {
        let shared = ctx.shared.borrow();
        let dc = shared.gdi.dcs.get(&src)?;
        match shared.gdi.objects.get(&dc.attrs.bitmap)? {
            GdiObject::Bitmap(b) => (b.clone(), dc.attrs.clone()),
            _ => return None,
        }
    };
    let xform = attrs.world;
    let header = |w: i32, h: i32, bpp: u16, compression: u32, size: u32| [words(&[40, w as u32, h as u32]), 1u16.to_le_bytes().to_vec(), bpp.to_le_bytes().to_vec(), words(&[compression, size, 0, 0, 0, 0])].concat();
    let dib = match &bitmap.dib {
        Some(section) => {
            let stride = (section.width.unsigned_abs() as usize * section.bpp as usize).div_ceil(32) * 4;
            let size = stride * section.height.unsigned_abs() as usize;
            let bits = memory.read_bytes(section.bits, size)?;
            let (compression, table) = match section.bpp {
                b if b <= 8 => {
                    let mut colors = section.colors.clone();
                    colors.resize(1 << b, 0);
                    (0, words(&colors))
                }
                16 => (3, { let m = section.masks.unwrap_or((0x7C00, 0x3E0, 0x1F)); words(&[m.0, m.1, m.2]) }),
                32 => (3, { let m = section.masks.unwrap_or((0xFF_0000, 0xFF00, 0xFF)); words(&[m.0, m.1, m.2]) }),
                _ => (0, Vec::new()),
            };
            let mut bmi = header(section.width, section.height, section.bpp, compression, size as u32);
            bmi.extend(table);
            Dib { bmi, bits }
        }
        None => {
            let s = &bitmap.surface;
            let (w, h) = (s.width.max(0) as usize, s.height.max(0) as usize);
            if s.is_mono() {
                let mut dib = surface_dib(s, true);
                dib.bmi.extend(words(&[0, 0xFF_FFFF]));
                dib
            } else {
                let mut bits = Vec::with_capacity(4 * w * h);
                for y in (0..h).rev() {
                    for x in 0..w {
                        bits.extend_from_slice(&(s.get(x as i32, y as i32).unwrap_or(0) & 0xFF_FFFF).to_le_bytes());
                    }
                }
                let mut bmi = header(w as i32, h as i32, 32, 3, bits.len() as u32);
                bmi.extend(words(&[0xFF_0000, 0xFF00, 0xFF]));
                Dib { bmi, bits }
            }
        }
    };
    Some((dib, xform, attrs.bk_color))
}

/// A program's BITMAPINFO and bits as a record keeps them: a core header
/// made a BITMAPINFOHEADER, the colour table as long as it says, the bits
/// `lines` rows (all of them when None). The addresses are whole (a
/// 64-bit program's may be above 4 GiB, #2064).
pub(crate) fn user_dib(memory: &mut dyn GuestMemory, bmi_va: impl Into<u64>, bits_va: impl Into<u64>, usage: u32, lines: Option<u32>) -> Option<Dib> {
    let (bmi_va, bits_va) = (bmi_va.into(), bits_va.into());
    let size = memory.read_u32_at(bmi_va)?;
    let raw = memory.read_bytes_at(bmi_va, if size == 12 { 12 } else { 40 })?;
    let mut h = vec![0u8; 40];
    let core = size == 12;
    if core {
        h[4..8].copy_from_slice(&(emf::u16_at(&raw, 4) as i32).to_le_bytes());
        h[8..12].copy_from_slice(&(emf::u16_at(&raw, 6) as i16 as i32).to_le_bytes());
        h[12..14].copy_from_slice(&raw[8..10]);
        h[14..16].copy_from_slice(&raw[10..12]);
    } else if size >= 40 {
        h.copy_from_slice(&raw);
    } else {
        return None;
    }
    h[0..4].copy_from_slice(&40u32.to_le_bytes());
    let (width, height, bpp, compression) = (emf::i32_at(&h, 4), emf::i32_at(&h, 8), emf::u16_at(&h, 14) as u32, emf::u32_at(&h, 16));
    if width <= 0 || height == 0 || bpp == 0 {
        return None;
    }
    let table_va = bmi_va + u64::from(if core { 12 } else { size });
    let mut bmi = h.clone();
    if compression == 3 {
        bmi.extend(memory.read_bytes_at(bmi_va + 40, 12)?);
    } else if bpp <= 8 {
        let used = emf::u32_at(&h, 32);
        let colors = if used == 0 { 1 << bpp } else { used };
        if usage == 1 {
            bmi.extend(memory.read_bytes_at(table_va, 2 * colors as usize)?);
        } else if core {
            let t = memory.read_bytes_at(table_va, 3 * colors as usize)?;
            bmi.extend(t.chunks_exact(3).flat_map(|c| [c[0], c[1], c[2], 0]));
        } else {
            bmi.extend(memory.read_bytes_at(table_va, 4 * colors as usize)?);
        }
    }
    let stride = (width as usize * bpp as usize).div_ceil(32) * 4;
    let rows = lines.map_or(height.unsigned_abs(), |l| l.min(height.unsigned_abs()));
    let image = if compression == 1 || compression == 2 { emf::u32_at(&h, 20) as usize } else { stride * rows as usize };
    let bits = memory.read_bytes_at(bits_va, image)?;
    Some(Dib { bmi, bits })
}

/// Text's extent on a DC (GetTextExtentPoint32W).
fn text_extent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, chars: &[u16]) -> (i32, i32) {
    // (No text: the font's height, where GetTextExtentPoint32W gives 0 by
    // 0, #1405.)
    if chars.is_empty() {
        return crate::win32::gdi::text_extent(ctx, hdc, b"");
    }
    let mut s = Scratch::new();
    let text: Vec<u8> = chars.iter().flat_map(|c| c.to_le_bytes()).collect();
    let (text, out) = (s.put(ctx, memory, &text), s.put(ctx, memory, &[0; 8]));
    let mut size = (0, 0);
    if try_call(ctx, memory, "GDI32.dll", "GetTextExtentPoint32W", &[hdc, text, chars.len() as u32, out]).unwrap_or(0) != 0 {
        let b = memory.read_bytes(out, 8).unwrap_or_default();
        size = (emf::i32_at(&b, 0), emf::i32_at(&b, 4));
    }
    s.free(ctx);
    size
}

fn descent(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32) -> i32 {
    let mut s = Scratch::new();
    let tm = s.put(ctx, memory, &[0; 64]);
    let d = if try_call(ctx, memory, "GDI32.dll", "GetTextMetricsW", &[hdc, tm]).unwrap_or(0) != 0 { memory.read_u32(tm + 8).unwrap_or(0) as i32 } else { 0 };
    s.free(ctx);
    d
}

/// ExtTextOut on a metafile DC: EXTTEXTOUTW, its advances measured when
/// the program gave none, its bounds as Windows works them out.
#[allow(clippy::too_many_arguments)]
fn record_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<RectL>, chars: Vec<u16>, dx: Option<Vec<i32>>) -> bool {
    let n = chars.len();
    let pdy = options & 0x2000 != 0;
    if dx.is_none() && pdy {
        return false;
    }
    let (attrs, rec_info) = {
        let shared = ctx.shared.borrow();
        let attrs = shared.gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone()).unwrap_or_default();
        let info = shared.gdi.emf.get(&hdc).map(|r| (r.header.device, r.header.millimeters, r.path));
        (attrs, info)
    };
    let Some((device, mm, in_path)) = rec_info else { return false };
    let scale = if attrs.advanced {
        (0.0, 0.0)
    } else {
        let (we, ve) = (attrs.window_ext, attrs.viewport_ext);
        let f = |size: i32, res: i32, w: i32, v: i32| (100.0 * (size as f32 / res.max(1) as f32) / (w as f32 / if v == 0 { 1.0 } else { v as f32 })) as f32;
        (f(mm.0, device.0, we.0, ve.0), f(mm.1, device.1, we.1, ve.1))
    };
    let (mut width, mut height, mut top, mut bottom) = (0, 0, y, y);
    let dx = match dx {
        Some(dx) => {
            height = text_extent(ctx, memory, hdc, &chars).1;
            if pdy {
                let mut cur = y;
                for i in 0..n {
                    top = top.min(cur);
                    bottom = bottom.max(cur);
                    width += dx[2 * i];
                    cur -= dx[2 * i + 1];
                }
            } else {
                width = dx.iter().sum();
            }
            dx
        }
        None => chars
            .iter()
            .map(|&c| {
                let (w, h) = text_extent(ctx, memory, hdc, &[c]);
                width += w;
                height = height.max(h);
                w
            })
            .collect(),
    };
    let mut bounds = emf::EMPTY;
    if !in_path {
        let align = attrs.text_align;
        (bounds[0], bounds[2]) = match align & 6 {
            6 => (x - width / 2 - 1, x + width / 2 + 1),
            2 => (x - width - 1, x),
            _ => (x, x + width + 1),
        };
        (bounds[1], bounds[3]) = match align & 24 {
            24 => (top - height - 1, bottom + descent(ctx, memory, hdc) + 1),
            8 => (top - height - 1, bottom),
            _ => (top, bottom + height + 1),
        };
    }
    let rec = Record::Text(Box::new(emf::Text { wide: true, bounds, graphics_mode: if attrs.advanced { 2 } else { 1 }, scale, reference: (x, y), options, rect: rect.unwrap_or(emf::EMPTY), chars, dx }));
    draw(ctx, hdc, rec, (!in_path).then_some(bounds));
    true
}

/// ArcChordPie's bounds, as Windows works them out: the ends' points on
/// the ellipse, and the corners of each quarter it passes.
fn arc_bounds(kind: u32, b: RectL, start: Point, end: Point, pos: Point) -> RectL {
    let [left, top, right, bottom] = b;
    let (xc, yc) = ((left + right + 1) / 2, (top + bottom + 1) / 2);
    let mut a0 = (-(start.1 - yc) as f64).atan2((start.0 - xc) as f64);
    let mut a1 = (-(end.1 - yc) as f64).atan2((end.0 - xc) as f64);
    let (rx, ry) = (((right - left + 1) / 2) as f64, ((bottom - top + 1) / 2) as f64);
    let (xs, ys) = (rx * a0.cos() + xc as f64, -ry * a0.sin() + yc as f64);
    let (xe, ye) = (rx * a1.cos() + xc as f64, -ry * a1.sin() + yc as f64);
    use core::f64::consts::PI;
    if a0 < 0.0 {
        a0 += 2.0 * PI;
    }
    if a1 < 0.0 {
        a1 += 2.0 * PI;
    }
    if a1 < a0 {
        a1 += 2.0 * PI;
    }
    let mut r = [xs.min(xe) as i32, ys.min(ye) as i32, xs.max(xe) as i32, ys.max(ye) as i32];
    for i in 0..=8 {
        let q = i as f64 * PI / 2.0;
        if q < a0 {
            continue;
        }
        if q > a1 {
            break;
        }
        match i % 4 {
            0 => r[2] = right,
            1 => r[1] = top,
            2 => r[0] = left,
            _ => r[3] = bottom,
        }
    }
    if kind == emr::PIE {
        if r[0] > xc {
            r[0] = xc;
        } else if r[2] < xc {
            r[2] = xc;
        }
        if r[1] > yc {
            r[1] = yc;
        } else if r[3] < yc {
            r[3] = yc;
        }
    } else if kind == emr::ARCTO {
        r = [r[0].min(pos.0), r[1].min(pos.1), r[2].max(pos.0), r[3].max(pos.1)];
    }
    r
}

/// The point where the line from an ellipse's centre towards `p` meets it.
fn on_ellipse(b: RectL, p: Point) -> Point {
    let (cx, cy) = ((b[0] + b[2]) as f64 / 2.0, (b[1] + b[3]) as f64 / 2.0);
    let (rx, ry) = ((b[2] - b[0]) as f64 / 2.0, (b[3] - b[1]) as f64 / 2.0);
    let a = (-(p.1 as f64 - cy)).atan2(p.0 as f64 - cx);
    ((cx + rx * a.cos()).round() as i32, (cy - ry * a.sin()).round() as i32)
}

fn set_pos(ctx: &ApiContext, hdc: u32, pos: Point) {
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.pos = pos;
    }
}

/// Arguments a recorded call takes (what the caller pops).
fn count(name: &str) -> usize {
    match name {
        "BeginPath" | "EndPath" | "CloseFigure" | "FlattenPath" | "WidenPath" | "AbortPath" | "FillPath" | "StrokePath" | "StrokeAndFillPath" | "SetMetaRgn" => 1,
        "SelectClipPath" | "InvertRgn" | "PaintRgn" | "InvertRect" | "DrawFocusRect" => 2,
        "LineTo" | "Polyline" | "Polygon" | "PolyBezier" | "PolylineTo" | "PolyBezierTo" | "FillRgn" | "GdiComment" | "FillRect" | "FrameRect" => 3,
        "SetPixel" | "SetPixelV" | "PolyPolyline" | "PolyPolygon" | "PolyDraw" | "DrawEdge" | "DrawIcon" => 4,
        "Rectangle" | "Ellipse" | "FrameRgn" | "TextOutA" | "TextOutW" => 5,
        "PatBlt" | "AngleArc" => 6,
        "RoundRect" => 7,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        "GdiGradientFill" => 6,
        "Arc" | "Chord" | "Pie" | "ArcTo" | "BitBlt" | "DrawIconEx" => 9,
        "PlgBlt" => 10,
        "StretchBlt" | "GdiAlphaBlend" | "GdiTransparentBlt" => 11,
        "SetDIBitsToDevice" | "MaskBlt" => 12,
        "StretchDIBits" => 13,
        _ => 0,
    }
}

/// A GDI call on a metafile DC, recorded. Calls that only change the
/// DC's state are recorded and then made as usual (None: the caller goes
/// on to do it); drawing is recorded only.
pub fn intercept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    if ctx.shared.borrow().gdi.emf.is_empty() || args.is_empty() {
        return None;
    }
    let user = dll.eq_ignore_ascii_case("user32.dll");
    if user && !matches!(name, "FillRect" | "FrameRect" | "InvertRect" | "DrawFocusRect" | "DrawEdge" | "DrawIcon" | "DrawIconEx") {
        return None;
    }
    // A deleted object leaves the metafiles that have it.
    if name == "DeleteObject" {
        for rec in ctx.shared.borrow_mut().gdi.emf.values_mut() {
            rec.delete(args[0]);
        }
        return None;
    }
    let hdc = args[0];
    if !is_recording(ctx, hdc) {
        return None;
    }
    let n = count(name);
    if args.len() < n {
        return None;
    }
    let a = |i: usize| args[i] as i32;
    // A 64-bit program's pointers whole: they may be above 4 GiB (#2064).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let ok = |v: u32| Some(ApiOutcome::new(v, n));
    let value = |kind: u32, v: u32| {
        record(ctx, hdc, Record::Value { kind, value: v });
        None
    };
    let point = |kind: u32, p: Point| {
        record(ctx, hdc, Record::Point { kind, point: p });
        None
    };
    let pos = || ctx.shared.borrow().gdi.dcs.get(&hdc).map_or((0, 0), |dc| dc.attrs.pos);
    let advanced = || ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.advanced);
    // A box as recorded: ordered, inclusive in GM_COMPATIBLE.
    let boxed = |l: i32, t: i32, r: i32, b: i32| {
        let mut bx = [l.min(r), t.min(b), l.max(r), t.max(b)];
        if !advanced() {
            bx[2] -= 1;
            bx[3] -= 1;
        }
        bx
    };
    match name {
        // ── State: recorded, then done ──
        "SetMapMode" => value(emr::SETMAPMODE, args[1]),
        "SetBkMode" => value(emr::SETBKMODE, args[1]),
        "SetPolyFillMode" => value(emr::SETPOLYFILLMODE, args[1]),
        "SetROP2" => value(emr::SETROP2, args[1]),
        "SetStretchBltMode" => value(emr::SETSTRETCHBLTMODE, args[1]),
        "SetTextAlign" => value(emr::SETTEXTALIGN, args[1]),
        "SetTextColor" => value(emr::SETTEXTCOLOR, args[1]),
        "SetBkColor" => value(emr::SETBKCOLOR, args[1]),
        "SetArcDirection" => value(emr::SETARCDIRECTION, args[1]),
        "SetMapperFlags" => value(emr::SETMAPPERFLAGS, args[1]),
        "SetICMMode" => value(emr::SETICMMODE, args[1]),
        "SetLayout" => value(emr::SETLAYOUT, args[1]),
        "SetMiterLimit" => value(emr::SETMITERLIMIT, gdi::miter_args(memory, args).0),
        "SetDCBrushColor" | "SetDCPenColor" => {
            let pen = name == "SetDCPenColor";
            let color = *args.get(1)?;
            with_rec(ctx, hdc, |r, attrs| {
                // Only while DC_BRUSH (DC_PEN) is the one selected.
                if (pen && attrs.pen == gdi::DC_PEN) || (!pen && attrs.brush == gdi::DC_BRUSH) {
                    r.dc_color(pen, color);
                }
            });
            None
        }
        "RestoreDC" => value(emr::RESTOREDC, args[1]),
        "SelectClipPath" => {
            with_rec(ctx, hdc, |r, _| {
                r.push(&Record::Value { kind: emr::SELECTCLIPPATH, value: args[1] });
                r.path = false;
                r.path_bounds = None;
            });
            ok(1)
        }
        "SaveDC" => {
            record(ctx, hdc, Record::Empty { kind: emr::SAVEDC });
            None
        }
        "SetWindowExtEx" => point(emr::SETWINDOWEXTEX, (a(1), a(2))),
        "SetWindowOrgEx" => point(emr::SETWINDOWORGEX, (a(1), a(2))),
        "SetViewportExtEx" => point(emr::SETVIEWPORTEXTEX, (a(1), a(2))),
        "SetViewportOrgEx" => point(emr::SETVIEWPORTORGEX, (a(1), a(2))),
        "OffsetWindowOrgEx" | "OffsetViewportOrgEx" => {
            let (window, viewport) = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(((0, 0), (0, 0)), |dc| (dc.attrs.window_org, dc.attrs.viewport_org));
            if name == "OffsetWindowOrgEx" {
                point(emr::SETWINDOWORGEX, (window.0 + a(1), window.1 + a(2)))
            } else {
                point(emr::SETVIEWPORTORGEX, (viewport.0 + a(1), viewport.1 + a(2)))
            }
        }
        "SetBrushOrgEx" => point(emr::SETBRUSHORGEX, (a(1), a(2))),
        "OffsetClipRgn" => point(emr::OFFSETCLIPRGN, (a(1), a(2))),
        "MoveToEx" => point(emr::MOVETOEX, (a(1), a(2))),
        "ScaleViewportExtEx" | "ScaleWindowExtEx" if args.len() >= 5 => {
            let kind = if name == "ScaleViewportExtEx" { emr::SCALEVIEWPORTEXTEX } else { emr::SCALEWINDOWEXTEX };
            record(ctx, hdc, Record::Scale { kind, values: [a(1), a(2), a(3), a(4)] });
            None
        }
        "SetWorldTransform" | "ModifyWorldTransform" => {
            let mode = if name == "SetWorldTransform" { 0 } else { args.get(2).copied().unwrap_or(1) };
            let xform = memory.read_bytes_at(arg(1), 24).map(|b| core::array::from_fn(|i| emf::f32_at(&b, 4 * i))).unwrap_or(emf::IDENTITY);
            let kind = if mode == 0 { emr::SETWORLDTRANSFORM } else { emr::MODIFYWORLDTRANSFORM };
            record(ctx, hdc, Record::Transform { kind, xform, mode });
            None
        }
        "SelectObject" => {
            let handle = *args.get(1)?;
            let kind = ctx.shared.borrow().gdi.objects.get(&handle).map(|o| match o {
                GdiObject::Region(_) => 1,
                GdiObject::Bitmap(_) => 2,
                _ => 0,
            });
            match kind {
                // A region: the clip.
                Some(1) => record(ctx, hdc, Record::ClipRgn { mode: 5, rgn: rgn_data(ctx, handle) }),
                // A bitmap cannot be selected into a metafile DC.
                Some(2) => return Some(ApiOutcome::new(0, 2)),
                _ => {
                    if let Some(index) = object_index(ctx, hdc, handle, true) {
                        record(ctx, hdc, Record::Value { kind: emr::SELECTOBJECT, value: index });
                    }
                }
            }
            None
        }
        "SelectPalette" => {
            let handle = *args.get(1)?;
            let index = if stock_index(handle) == Some(15) { Some(emf::STOCK | 15) } else { object_index(ctx, hdc, handle, true) };
            if let Some(index) = index {
                record(ctx, hdc, Record::Value { kind: emr::SELECTPALETTE, value: index });
            }
            None
        }
        "RealizePalette" => {
            let palette = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.palette);
            if stock_index(palette) != Some(15) {
                record(ctx, hdc, Record::Empty { kind: emr::REALIZEPALETTE });
            }
            None
        }
        "SelectClipRgn" | "ExtSelectClipRgn" => {
            let mode = if name == "SelectClipRgn" { 5 } else { *args.get(2)? };
            let rgn = rgn_data(ctx, *args.get(1)?);
            record(ctx, hdc, Record::ClipRgn { mode: if rgn.is_none() { 5 } else { mode }, rgn });
            None
        }
        "IntersectClipRect" | "ExcludeClipRect" if args.len() >= 5 => {
            let kind = if name == "IntersectClipRect" { emr::INTERSECTCLIPRECT } else { emr::EXCLUDECLIPRECT };
            record(ctx, hdc, Record::Rect { kind, rect: [a(1), a(2), a(3), a(4)] });
            None
        }
        "SetMetaRgn" => {
            record(ctx, hdc, Record::Empty { kind: emr::SETMETARGN });
            ok(2)
        }
        "DeleteDC" => {
            ctx.shared.borrow_mut().gdi.emf.remove(&hdc);
            None
        }

        // ── Paths ──
        "BeginPath" | "EndPath" | "CloseFigure" | "FlattenPath" | "WidenPath" | "AbortPath" => {
            let kind = match name {
                "BeginPath" => emr::BEGINPATH,
                "EndPath" => emr::ENDPATH,
                "CloseFigure" => emr::CLOSEFIGURE,
                "FlattenPath" => emr::FLATTENPATH,
                "WidenPath" => emr::WIDENPATH,
                _ => emr::ABORTPATH,
            };
            with_rec(ctx, hdc, |r, _| {
                r.push(&Record::Empty { kind });
                if kind == emr::BEGINPATH {
                    r.path = true;
                    r.path_bounds = None;
                } else if kind == emr::ABORTPATH {
                    r.path = false;
                    r.path_bounds = None;
                } else if kind == emr::ENDPATH {
                    // What it covers is the fill's, when it is filled.
                    r.path = false;
                }
            });
            ok(1)
        }
        "FillPath" | "StrokePath" | "StrokeAndFillPath" => {
            let kind = match name {
                "FillPath" => emr::FILLPATH,
                "StrokePath" => emr::STROKEPATH,
                _ => emr::STROKEANDFILLPATH,
            };
            with_rec(ctx, hdc, |r, _| {
                r.path = false;
                let bounds = r.path_bounds.take();
                r.push(&Record::Rect { kind, rect: bounds.unwrap_or(emf::EMPTY) });
                if let Some(b) = bounds {
                    r.grow(b);
                }
            });
            ok(1)
        }

        // ── Drawing: recorded only ──
        "LineTo" => {
            let (from, to) = (pos(), (a(1), a(2)));
            draw(ctx, hdc, Record::Point { kind: emr::LINETO, point: to }, bounds_of(&[from, to]));
            set_pos(ctx, hdc, to);
            ok(1)
        }
        "Rectangle" | "Ellipse" => {
            if a(1) == a(3) || a(2) == a(4) {
                return ok(0);
            }
            let bx = boxed(a(1), a(2), a(3), a(4));
            draw(ctx, hdc, Record::Rect { kind: if name == "Rectangle" { emr::RECTANGLE } else { emr::ELLIPSE }, rect: bx }, Some(bx));
            ok(1)
        }
        "RoundRect" => {
            if a(1) == a(3) || a(2) == a(4) {
                return ok(0);
            }
            let bx = boxed(a(1), a(2), a(3), a(4));
            draw(ctx, hdc, Record::RoundRect { rect: bx, corner: (a(5), a(6)) }, Some(bx));
            ok(1)
        }
        "Arc" | "Chord" | "Pie" | "ArcTo" => {
            if a(1) == a(3) || a(2) == a(4) {
                return ok(0);
            }
            let kind = match name {
                "Arc" => emr::ARC,
                "Chord" => emr::CHORD,
                "Pie" => emr::PIE,
                _ => emr::ARCTO,
            };
            let bx = boxed(a(1), a(2), a(3), a(4));
            let (start, end) = ((a(5), a(6)), (a(7), a(8)));
            let bounds = arc_bounds(kind, bx, start, end, pos());
            draw(ctx, hdc, Record::Arc { kind, rect: bx, start, end }, Some(bounds));
            if kind == emr::ARCTO {
                set_pos(ctx, hdc, on_ellipse([a(1), a(2), a(3), a(4)], end));
            }
            ok(1)
        }
        "AngleArc" => {
            let (center, radius) = ((a(1), a(2)), args[3]);
            let (start, sweep) = gdi::angle_arc_floats(memory, args);
            let r = radius as i32;
            let bounds = bounds_of(&[pos(), (center.0 - r, center.1 - r), (center.0 + r, center.1 + r)]);
            draw(ctx, hdc, Record::AngleArc { center, radius, start, sweep }, bounds);
            set_pos(ctx, hdc, gdi::angle_arc_points(center, radius, start, sweep).1);
            ok(1)
        }
        "SetPixel" | "SetPixelV" => {
            let p = (a(1), a(2));
            draw(ctx, hdc, Record::SetPixel { point: p, color: args[3] }, Some([p.0, p.1, p.0, p.1]));
            ok(if name == "SetPixel" { args[3] } else { 1 })
        }
        "Polyline" | "Polygon" | "PolyBezier" | "PolylineTo" | "PolyBezierTo" => {
            let points = read_points(memory, arg(1), args[2]);
            if name == "Polygon" && points.len() < 2 {
                return ok(0);
            }
            let base = match name {
                "Polyline" => emr::POLYLINE,
                "Polygon" => emr::POLYGON,
                "PolyBezier" => emr::POLYBEZIER,
                "PolylineTo" => emr::POLYLINETO,
                _ => emr::POLYBEZIERTO,
            };
            let to = base == emr::POLYLINETO || base == emr::POLYBEZIERTO;
            let kind = if emf::fits_small(&points) { base - emr::POLYBEZIER + emr::POLYBEZIER16 } else { base };
            let in_path = with_rec(ctx, hdc, |r, _| r.path).unwrap_or(false);
            let mut all = points.clone();
            if to {
                all.insert(0, pos());
            }
            let bounds = if in_path { None } else { bounds_of(&all) };
            draw(ctx, hdc, Record::Poly { kind, bounds: bounds.unwrap_or(emf::EMPTY), points: points.clone() }, bounds.or_else(|| in_path.then(|| bounds_of(&all)).flatten()));
            if to {
                if let Some(&last) = points.last() {
                    set_pos(ctx, hdc, last);
                }
            }
            ok(1)
        }
        "PolyPolyline" | "PolyPolygon" => {
            let polys = args[3].min(1 << 16);
            let counts_va = arg(2);
            let counts: Vec<u32> = (0..polys).map(|i| memory.read_u32_at(counts_va + 4 * u64::from(i)).unwrap_or(0)).collect();
            let total: u32 = counts.iter().fold(0u32, |sum, &c| sum.saturating_add(c));
            let points = read_points(memory, arg(1), total);
            let valid = total > 0 && counts.iter().all(|&c| c >= 2);
            let base = if name == "PolyPolyline" { emr::POLYPOLYLINE } else { emr::POLYPOLYGON };
            let kind = if emf::fits_small(&points) { base - emr::POLYPOLYLINE + emr::POLYPOLYLINE16 } else { base };
            let in_path = with_rec(ctx, hdc, |r, _| r.path).unwrap_or(false);
            let bounds = if valid && !in_path { bounds_of(&points) } else { None };
            draw(ctx, hdc, Record::PolyPoly { kind, bounds: bounds.unwrap_or(emf::EMPTY), counts, points: points.clone() }, bounds.or_else(|| (valid && in_path).then(|| bounds_of(&points)).flatten()));
            ok(valid as u32)
        }
        "PolyDraw" => {
            let points = read_points(memory, arg(1), args[3]);
            let types = memory.read_bytes_at(arg(2), points.len()).unwrap_or_default();
            let kind = if emf::fits_small(&points) { emr::POLYDRAW16 } else { emr::POLYDRAW };
            let bounds = bounds_of(&points);
            let in_path = with_rec(ctx, hdc, |r, _| r.path).unwrap_or(false);
            draw(ctx, hdc, Record::PolyDraw { kind, bounds: if in_path { emf::EMPTY } else { bounds.unwrap_or(emf::EMPTY) }, points: points.clone(), types }, bounds);
            if let Some(&last) = points.last() {
                set_pos(ctx, hdc, last);
            }
            ok(1)
        }
        "FillRgn" | "FrameRgn" | "InvertRgn" | "PaintRgn" => {
            let Some(rgn) = rgn_data(ctx, args[1]) else { return ok(0) };
            let kind = match name {
                "FillRgn" => emr::FILLRGN,
                "FrameRgn" => emr::FRAMERGN,
                "InvertRgn" => emr::INVERTRGN,
                _ => emr::PAINTRGN,
            };
            // Windows makes the brush anew each time (and never deletes it).
            let brush = if kind == emr::FILLRGN || kind == emr::FRAMERGN {
                match object_index(ctx, hdc, args[2], false) {
                    Some(i) => i,
                    None => return ok(0),
                }
            } else {
                0
            };
            let stroke = if kind == emr::FRAMERGN { (a(3), a(4)) } else { (0, 0) };
            let b = rgn.bounds;
            let bounds = [b[0], b[1], b[2] - 1, b[3] - 1];
            draw(ctx, hdc, Record::Region { kind, bounds, brush, stroke, rgn }, Some(bounds));
            ok(1)
        }
        "PatBlt" => {
            let dst = [a(1), a(2), a(3), a(4)];
            record_patblt(ctx, hdc, dst, args[5]);
            ok(1)
        }
        "BitBlt" | "StretchBlt" | "GdiAlphaBlend" | "GdiTransparentBlt" => {
            let dst = [a(1), a(2), a(3), a(4)];
            let src = args[5];
            let (sx, sy) = (a(6), a(7));
            let (sw, sh, rop) = if name == "BitBlt" { (dst[2], dst[3], args[8]) } else { (a(8), a(9), args[10]) };
            let kind = match name {
                "BitBlt" => emr::BITBLT,
                "StretchBlt" => emr::STRETCHBLT,
                "GdiAlphaBlend" => emr::ALPHABLEND,
                _ => emr::TRANSPARENTBLT,
            };
            let uses_src = kind == emr::ALPHABLEND || kind == emr::TRANSPARENTBLT || (rop >> 2) & 0x33_0000 != rop & 0x33_0000;
            if !uses_src {
                record_patblt(ctx, hdc, dst, rop);
                return ok(1);
            }
            // The source cannot be a metafile.
            if is_recording(ctx, src) {
                return ok(0);
            }
            let Some((dib, xform, bk_color)) = source_dib(ctx, memory, src) else { return ok(0) };
            let bounds = [dst[0], dst[1], dst[0] + dst[2] - 1, dst[1] + dst[3] - 1];
            let rec = emf::Blt { kind, bounds, dst, rop, src: (sx, sy), src_size: (sw, sh), xform, bk_color, usage: 0, dib: Some(dib), mask: None, plg: [(0, 0); 3] };
            draw(ctx, hdc, Record::Blt(Box::new(rec)), Some(bounds));
            ok(1)
        }
        "MaskBlt" | "PlgBlt" => {
            // MaskBlt(dc, x, y, w, h, src, sx, sy, mask, mx, my, rop4),
            // PlgBlt(dc, POINT[3], src, sx, sy, w, h, mask, mx, my).
            let mask_blt = name == "MaskBlt";
            let (src, mask, mask_origin) = if mask_blt { (args[5], args[8], (a(9), a(10))) } else { (args[2], args[7], (a(8), a(9))) };
            let dst = if mask_blt { [a(1), a(2), a(3), a(4)] } else { [0; 4] };
            // A ROP4 without the source: a PatBlt (as Windows records it).
            if mask_blt && (args[11] >> 2) & 0x33_0000 == args[11] & 0x33_0000 {
                record_patblt(ctx, hdc, dst, args[11]);
                return ok(1);
            }
            if is_recording(ctx, src) {
                return ok(0);
            }
            let Some((dib, xform, bk_color)) = source_dib(ctx, memory, src) else { return ok(0) };
            // The mask as 1-bit pixels, its header without colours, and
            // DIB_PAL_INDICES.
            let mask = match mask {
                0 => None,
                handle => match mask_dib(ctx, memory, handle) {
                    Some(m) => Some((mask_origin, 2, m)),
                    None => return ok(0),
                },
            };
            let rec = if mask_blt {
                let bounds = [dst[0], dst[1], dst[0] + dst[2] - 1, dst[1] + dst[3] - 1];
                emf::Blt { kind: emr::MASKBLT, bounds, dst, rop: args[11], src: (a(6), a(7)), src_size: (dst[2], dst[3]), xform, bk_color, usage: 0, dib: Some(dib), mask, plg: [(0, 0); 3] }
            } else {
                let p = read_points(memory, arg(1), 3);
                if p.len() < 3 {
                    return ok(0);
                }
                let plg = [p[0], p[1], p[2]];
                // The box of the parallelogram's four corners, its right
                // and bottom one less: Windows' record in the dump of Wine's
                // tests (Wine's own emfdc.c leaves them as they are).
                let fourth = (p[1].0 + p[2].0 - p[0].0, p[1].1 + p[2].1 - p[0].1);
                let corners = [plg[0], plg[1], plg[2], fourth];
                let (xs, ys) = (corners.map(|c| c.0), corners.map(|c| c.1));
                let bounds = [xs.iter().copied().min().unwrap_or(0), ys.iter().copied().min().unwrap_or(0), xs.iter().copied().max().unwrap_or(0) - 1, ys.iter().copied().max().unwrap_or(0) - 1];
                emf::Blt { kind: emr::PLGBLT, bounds, dst, rop: 0x00CC_0020, src: (a(3), a(4)), src_size: (a(5), a(6)), xform, bk_color, usage: 0, dib: Some(dib), mask, plg }
            };
            let bounds = rec.bounds;
            draw(ctx, hdc, Record::Blt(Box::new(rec)), Some(bounds));
            ok(1)
        }
        // GdiGradientFill(dc, TRIVERTEX[], count, mesh, count, mode): the
        // vertices and mesh as given, bounded by the vertices the mesh
        // uses (the right and bottom one less), as Windows records it.
        "GdiGradientFill" => {
            let (vertices, count, mesh, shapes, mode) = (arg(1), args[2], arg(3), args[4], args[5]);
            if vertices == 0 || count == 0 || mesh == 0 || shapes == 0 || mode > 2 {
                ctx.shared.borrow_mut().last_error = 87; // ERROR_INVALID_PARAMETER
                return ok(0);
            }
            // (More than Windows could allocate for one call.)
            if count > 1 << 24 || shapes > 1 << 24 {
                return ok(0);
            }
            let per = if mode == 2 { 3 } else { 2 };
            let Some(raw) = memory.read_bytes_at(mesh, shapes as usize * per * 4) else { return ok(0) };
            let indices: Vec<u32> = raw.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            if indices.iter().any(|&i| i >= count) {
                return ok(0);
            }
            let Some(raw) = memory.read_bytes_at(vertices, count as usize * 16) else { return ok(0) };
            let vertices: Vec<(Point, [u16; 4])> = raw.chunks_exact(16).map(|v| ((emf::i32_at(v, 0), emf::i32_at(v, 4)), [8, 10, 12, 14].map(|c| emf::u16_at(v, c)))).collect();
            let used = || indices.iter().map(|&i| vertices[i as usize].0);
            let bounds = [used().map(|p| p.0).min().unwrap_or(0), used().map(|p| p.1).min().unwrap_or(0), used().map(|p| p.0).max().unwrap_or(0) - 1, used().map(|p| p.1).max().unwrap_or(0) - 1];
            draw(ctx, hdc, Record::GradientFill { bounds, mode, vertices, shapes, mesh: indices }, Some(bounds));
            ok(1)
        }
        "StretchDIBits" => {
            let Some(dib) = user_dib(memory, arg(10), arg(9), args[11], None) else { return ok(0) };
            let (dst, size) = ((a(1), a(2)), (a(3), a(4)));
            let bounds = [dst.0, dst.1, dst.0 + size.0 - 1, dst.1 + size.1 - 1];
            let lines = dib.height().unsigned_abs();
            let rec = emf::DiBits { kind: emr::STRETCHDIBITS, bounds, dst, src: (a(5), a(6)), src_size: (a(7), a(8)), usage: args[11], rop: args[12], dst_size: size, start_scan: 0, scans: 0, dib: Some(dib) };
            draw(ctx, hdc, Record::DiBits(Box::new(rec)), Some(bounds));
            ok(lines)
        }
        "SetDIBitsToDevice" => {
            let (w, h, ys, start, mut lines) = (args[3], args[4], args[6], args[7], args[8]);
            let height = memory.read_u32_at(arg(10) + 8).unwrap_or(0) as i32;
            if height >= 0 {
                let src_height = (height as u32).min(ys + h);
                lines = if src_height < start { 0 } else { lines.min(src_height - start) };
                if lines == 0 {
                    return ok(0);
                }
            }
            let Some(dib) = user_dib(memory, arg(10), arg(9), args[11], (height >= 0).then_some(lines)) else { return ok(0) };
            let dst = (a(1), a(2));
            let bounds = [dst.0, dst.1, dst.0 + w as i32 - 1, dst.1 + h as i32 - 1];
            let rec = emf::DiBits { kind: emr::SETDIBITSTODEVICE, bounds, dst, src: (a(5), ys as i32), src_size: (w as i32, h as i32), usage: args[11], rop: 0x00CC_0020, dst_size: (w as i32, h as i32), start_scan: start, scans: lines, dib: Some(dib) };
            draw(ctx, hdc, Record::DiBits(Box::new(rec)), Some(bounds));
            ok(lines)
        }
        "ExtTextOutA" | "ExtTextOutW" | "TextOutA" | "TextOutW" => {
            let ext = name.starts_with("Ext");
            let wide = name.ends_with('W');
            let (options, rect_va, text_va, count, dx_va) = if ext { (args[3], arg(4), arg(5), args[6], arg(7)) } else { (0, 0, arg(3), args[4], 0) };
            let count = count.min(1 << 16);
            let chars: Vec<u16> = if wide {
                let b = memory.read_bytes_at(text_va, 2 * count as usize).unwrap_or_default();
                b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else if options & 0x10 != 0 {
                // ETO_GLYPH_INDEX: 16-bit glyphs even for the A call.
                let b = memory.read_bytes_at(text_va, 2 * count as usize).unwrap_or_default();
                b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
            } else {
                unicode::ansi_to_wide(&memory.read_bytes_at(text_va, count as usize).unwrap_or_default())
            };
            let rect = if rect_va != 0 { read_rect(memory, rect_va) } else { None };
            let per = if options & 0x2000 != 0 { 2 } else { 1 };
            let dx = (dx_va != 0).then(|| {
                let b = memory.read_bytes_at(dx_va, 4 * per * chars.len()).unwrap_or_default();
                b.chunks_exact(4).map(|c| emf::i32_at(c, 0)).collect()
            });
            ok(record_text(ctx, memory, hdc, a(1), a(2), options, rect, chars, dx) as u32)
        }
        "GdiComment" => {
            let data = memory.read_bytes_at(arg(2), args[1] as usize).unwrap_or_default();
            record(ctx, hdc, Record::Comment(data));
            ok(1)
        }
        // USER32's rectangles: the brush selected, PatBlt, the old brush
        // back (as Windows' FillRect records).
        "FillRect" | "FrameRect" | "InvertRect" => {
            let Some(r) = read_rect(memory, arg(1)) else { return ok(0) };
            if name == "InvertRect" {
                record_patblt(ctx, hdc, [r[0], r[1], r[2] - r[0], r[3] - r[1]], 0x0055_0009);
                return ok(1);
            }
            let brush = if args[2] != 0 && args[2] <= 31 { gdi::SYSBRUSH_BASE + (args[2] - 1) * 4 } else { args[2] };
            let old = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.brush);
            let (Some(index), Some(back)) = (object_index(ctx, hdc, brush, true), object_index(ctx, hdc, old, true)) else { return ok(0) };
            record(ctx, hdc, Record::Value { kind: emr::SELECTOBJECT, value: index });
            let pieces = if name == "FillRect" {
                vec![[r[0], r[1], r[2] - r[0], r[3] - r[1]]]
            } else {
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                vec![[r[0], r[1], w, 1], [r[0], r[3] - 1, w, 1], [r[0], r[1], 1, h], [r[2] - 1, r[1], 1, h]]
            };
            for p in pieces {
                record_patblt(ctx, hdc, p, 0x00F0_0021);
            }
            record(ctx, hdc, Record::Value { kind: emr::SELECTOBJECT, value: back });
            ok(1)
        }
        // USER32's other drawing goes through GDI32, as on Windows, so
        // the metafile gets the records those calls make (#301).
        "DrawFocusRect" => {
            let Some(r) = read_rect(memory, crate::win32::x64::whole_arg(ctx, args, 1)) else { return ok(0) };
            ok(draw_focus_rect(ctx, memory, hdc, r) as u32)
        }
        "DrawEdge" => {
            let Some(r) = read_rect(memory, crate::win32::x64::whole_arg(ctx, args, 1)) else { return ok(0) };
            ok(draw_edge(ctx, memory, hdc, r, args[2]) as u32)
        }
        "DrawIcon" | "DrawIconEx" => {
            // DrawIcon is DrawIconEx at the system's icon size
            // (DI_DEFAULTSIZE), 32 x 32; DrawIconEx's 0 is the icon's own
            // size, or with DI_DEFAULTSIZE the system's.
            let (size, flags) = if name == "DrawIconEx" {
                let default = |v: i32| if v == 0 && args[8] & 8 != 0 { 32 } else { v };
                ((default(a(4)), default(a(5))), args[8])
            } else {
                ((32, 32), 3)
            };
            ok(draw_icon(ctx, memory, hdc, (a(1), a(2)), args[3], size, flags) as u32)
        }
        _ => None,
    }
}

/// DrawFocusRect on a metafile DC: its four sides PATINVERTed with a
/// brush of alternate pixels (Wine's DrawFocusRect of old), so the
/// metafile has the brush, four PATBLTs and the old brush back.
fn draw_focus_rect(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, r: RectL) -> bool {
    let mut s = Scratch::new();
    // 8 x 8, one bit a pixel, rows a WORD each.
    let rows: Vec<u8> = (0..8).flat_map(|y| [if y % 2 == 0 { 0xAA } else { 0x55 }, 0]).collect();
    let bits = s.put(ctx, memory, &rows);
    let bitmap = call(ctx, memory, "CreateBitmap", &[8, 8, 1, 1, bits]);
    let brush = call(ctx, memory, "CreatePatternBrush", &[bitmap]);
    let old = call(ctx, memory, "SelectObject", &[hdc, brush]);
    let (w, h) = (r[2] - r[0], r[3] - r[1]);
    // Top and bottom whole, the sides between them: a corner inverted
    // twice would be put back.
    for (x, y, cx, cy) in [(r[0], r[1], w, 1), (r[0], r[3] - 1, w, 1), (r[0], r[1] + 1, 1, h - 2), (r[2] - 1, r[1] + 1, 1, h - 2)] {
        call(ctx, memory, "PatBlt", &[hdc, x as u32, y as u32, cx as u32, cy as u32, 0x005A_0049]);
    }
    call(ctx, memory, "SelectObject", &[hdc, old]);
    call(ctx, memory, "DeleteObject", &[brush]);
    call(ctx, memory, "DeleteObject", &[bitmap]);
    s.free(ctx);
    true
}

/// DrawEdge on a metafile DC: the edge's lines as FillRects of the
/// system colours' brushes, the lines OTW's own DrawEdge paints (outer
/// top and left, outer bottom and right, then the inner ones).
fn draw_edge(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, r: RectL, edge: u32) -> bool {
    const COLOR_BTNSHADOW: u32 = 16;
    const COLOR_3DDKSHADOW: u32 = 21;
    const COLOR_3DLIGHT: u32 = 22;
    const COLOR_BTNHIGHLIGHT: u32 = 20;
    let (otl, obr) = if edge & 0x1 != 0 { (COLOR_3DLIGHT, COLOR_3DDKSHADOW) } else { (COLOR_BTNSHADOW, COLOR_BTNHIGHLIGHT) };
    let (itl, ibr) = if edge & 0x4 != 0 { (COLOR_BTNHIGHLIGHT, COLOR_BTNSHADOW) } else { (COLOR_3DDKSHADOW, COLOR_3DLIGHT) };
    let [left, top, right, bottom] = r;
    let lines = [
        ([left, top, right - 1, top + 1], otl),
        ([left, top, left + 1, bottom - 1], otl),
        ([left, bottom - 1, right, bottom], obr),
        ([right - 1, top, right, bottom], obr),
        ([left + 1, top + 1, right - 2, top + 2], itl),
        ([left + 1, top + 1, left + 2, bottom - 2], itl),
        ([left + 1, bottom - 2, right - 1, bottom - 1], ibr),
        ([right - 2, top + 1, right - 1, bottom - 1], ibr),
    ];
    let mut s = Scratch::new();
    for (line, color) in lines {
        if line[2] <= line[0] || line[3] <= line[1] {
            continue;
        }
        let va = s.put(ctx, memory, &words(&line.map(|v| v as u32)));
        let _ = try_call(ctx, memory, "USER32.dll", "FillRect", &[hdc, va, color + 1]);
    }
    s.free(ctx);
    true
}

/// DrawIcon and DrawIconEx on a metafile DC: the icon's mask ANDed and
/// its colours XORed in from a memory DC (Wine's DrawIconEx with
/// DI_NORMAL), so the metafile has two STRETCHBLTs with the bitmaps.
/// A size of 0 is the icon's own.
fn draw_icon(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, at: Point, icon: u32, size: (i32, i32), flags: u32) -> bool {
    let mut s = Scratch::new();
    let info = s.put(ctx, memory, &[0; 20]);
    let drawn = 'draw: {
        if try_call(ctx, memory, "USER32.dll", "GetIconInfo", &[icon, info]).unwrap_or(0) == 0 {
            break 'draw false;
        }
        let (mask, colour) = (memory.read_u32(info + 12).unwrap_or(0), memory.read_u32(info + 16).unwrap_or(0));
        // (A BITMAP: 32 bytes in a 64-bit program, where a shorter
        // buffer gets nothing, #2261.)
        let bm = s.put(ctx, memory, &[0; 32]);
        call(ctx, memory, "GetObjectA", &[mask, 32, bm]);
        let (w, h) = (memory.read_u32(bm + 4).unwrap_or(0) as i32, memory.read_u32(bm + 8).unwrap_or(0) as i32);
        let (cx, cy) = (if size.0 > 0 { size.0 } else { w }, if size.1 > 0 { size.1 } else { h });
        let dc = call(ctx, memory, "CreateCompatibleDC", &[0]);
        let old = call(ctx, memory, "SelectObject", &[dc, mask]);
        let blit = |memory: &mut dyn GuestMemory, rop: u32| {
            call(ctx, memory, "StretchBlt", &[hdc, at.0 as u32, at.1 as u32, cx as u32, cy as u32, dc, 0, 0, w as u32, h as u32, rop]);
        };
        // DI_MASK: the mask, ANDed (SRCAND).
        if flags & 1 != 0 {
            blit(memory, 0x0088_00C6);
        }
        // DI_IMAGE: the colours, XORed (SRCINVERT) or, alone, copied.
        if flags & 2 != 0 {
            call(ctx, memory, "SelectObject", &[dc, colour]);
            blit(memory, if flags & 1 != 0 { 0x0066_0046 } else { 0x00CC_0020 });
        }
        call(ctx, memory, "SelectObject", &[dc, old]);
        call(ctx, memory, "DeleteDC", &[dc]);
        call(ctx, memory, "DeleteObject", &[mask]);
        call(ctx, memory, "DeleteObject", &[colour]);
        true
    };
    s.free(ctx);
    drawn
}

/// One line of DrawText on a metafile DC: EXTTEXTOUTW at (`x`, `y`),
/// clipped to `clip` (ETO_CLIPPED) unless it is None (DT_NOCLIP), as
/// Wine's DrawTextExW writes each line (#301).
pub fn record_text_line(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, clip: Option<RectL>, line: &[u8]) -> bool {
    let options = if clip.is_some() { 4 } else { 0 };
    record_text(ctx, memory, hdc, x, y, options, clip, unicode::ansi_to_wide(line), None)
}

/// DrawText's underline of a prefixed letter on a metafile DC: a line
/// of a pen in the text colour from (`x0`, `y`) to (`x1`, `y`), as
/// Wine's TEXT_DrawUnderscore draws it.
pub fn record_underline(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x0: i32, x1: i32, y: i32) {
    let color = ctx.shared.borrow().gdi.dcs.get(&hdc).map_or(0, |dc| dc.attrs.text_color);
    let pen = call(ctx, memory, "CreatePen", &[0, 1, color]);
    let old = call(ctx, memory, "SelectObject", &[hdc, pen]);
    call(ctx, memory, "MoveToEx", &[hdc, x0 as u32, y as u32, 0]);
    call(ctx, memory, "LineTo", &[hdc, x1 as u32, y as u32]);
    call(ctx, memory, "SelectObject", &[hdc, old]);
    call(ctx, memory, "DeleteObject", &[pen]);
}

/// A blit with no source: BITBLT without a bitmap.
fn record_patblt(ctx: &ApiContext, hdc: u32, dst: [i32; 4], rop: u32) {
    let bounds = [dst[0], dst[1], dst[0] + dst[2] - 1, dst[1] + dst[3] - 1];
    let rec = emf::Blt { kind: emr::BITBLT, bounds, dst, rop, src: (0, 0), src_size: (dst[2], dst[3]), xform: emf::IDENTITY, bk_color: 0, usage: 0, dib: None, mask: None, plg: [(0, 0); 3] };
    draw(ctx, hdc, Record::Blt(Box::new(rec)), Some(bounds));
}

// ── The API ──────────────────────────────────────────────────────────────

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "CloseEnhMetaFile" | "DeleteEnhMetaFile" | "GetEnhMetaFileA" | "GetEnhMetaFileW" => 1,
        "CopyEnhMetaFileA" | "CopyEnhMetaFileW" | "SetEnhMetaFileBits" => 2,
        "GetEnhMetaFileBits" | "GetEnhMetaFileHeader" | "GetEnhMetaFileDescriptionA" | "GetEnhMetaFileDescriptionW" | "GetEnhMetaFilePaletteEntries" | "PlayEnhMetaFile" | "GdiComment" => 3,
        "CreateEnhMetaFileA" | "CreateEnhMetaFileW" | "PlayEnhMetaFileRecord" => 4,
        "EnumEnhMetaFile" => 5,
        _ => return None,
    })
}

fn metafile(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    match ctx.shared.borrow().gdi.objects.get(&handle) {
        Some(GdiObject::EnhMetaFile(file)) => Some(file.clone()),
        _ => None,
    }
}

fn insert(ctx: &ApiContext, file: Vec<u8>) -> u32 {
    ctx.shared.borrow_mut().gdi.insert(GdiObject::EnhMetaFile(file))
}

/// A file name at a whole address (#2064).
fn guest_path(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> Vec<u8> {
    if wide {
        unicode::wide_to_ansi(&unicode::read_wstr_at(memory, va))
    } else {
        crate::win32::read_cstr_at(memory, va)
    }
}

/// A new metafile handle for an EMF file's bytes (None if they are not
/// one): the file up to its header's size.
pub fn from_bits(ctx: &ApiContext, bits: &[u8]) -> Option<u32> {
    let header = emf::Header::parse(bits)?;
    let size = (header.bytes as usize).min(bits.len());
    Some(insert(ctx, bits[..size].to_vec()))
}

pub fn dispatch(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    if args.len() < count {
        return None;
    }
    let ok = |v: u32| Some(ApiOutcome::new(v, count));
    // A 64-bit program's names, structures and buffers whole: they may be
    // above 4 GiB (#2064).
    let arg = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    match name {
        // (reference DC, file name, frame in 0.01 mm, description)
        "CreateEnhMetaFileA" | "CreateEnhMetaFileW" => {
            let wide = name.ends_with('W');
            let file = if arg(1) != 0 {
                let path = guest_path(memory, arg(1), wide);
                match crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write) {
                    Ok(host) => {
                        // Made now, as CreateFile would.
                        if std::fs::write(&host, b"").is_err() {
                            return ok(0);
                        }
                        Some(host)
                    }
                    Err(_) => return ok(0),
                }
            } else {
                None
            };
            let frame = if arg(2) != 0 { read_rect(memory, arg(2)) } else { None };
            // "Program\0Title\0\0", NULs kept.
            let description = if arg(3) != 0 {
                let mut units = Vec::new();
                let mut at = arg(3);
                for _ in 0..2 {
                    let part: Vec<u16> = if wide {
                        unicode::read_wstr_at(memory, at)
                    } else {
                        unicode::ansi_to_wide(&crate::win32::read_cstr_at(memory, at))
                    };
                    let len = if wide { 2 * (part.len() as u64 + 1) } else { crate::win32::read_cstr_at(memory, at).len() as u64 + 1 };
                    at += len;
                    units.extend(part);
                    units.push(0);
                }
                units.push(0);
                units
            } else {
                Vec::new()
            };
            let (device, mm, um) = reference_device(ctx);
            let mut rec = Recorder::new(device, mm, um, frame, description);
            rec.file = file;
            let mut shared = ctx.shared.borrow_mut();
            let hdc = shared.gdi.new_dc(gdi::DcTarget::Info);
            shared.gdi.emf.insert(hdc, rec);
            ok(hdc)
        }
        "CloseEnhMetaFile" => {
            let hdc = args[0];
            let Some(rec) = ctx.shared.borrow_mut().gdi.emf.remove(&hdc) else { return ok(0) };
            let file_path = rec.file.clone();
            let file = rec.finish();
            if let Some(path) = file_path {
                if std::fs::write(path, &file).is_err() {
                    return ok(0);
                }
            }
            ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
            ok(insert(ctx, file))
        }
        "DeleteEnhMetaFile" => {
            let removed = matches!(ctx.shared.borrow_mut().gdi.objects.remove(&args[0]), Some(GdiObject::EnhMetaFile(_)));
            ok(removed as u32)
        }
        "GetEnhMetaFileA" | "GetEnhMetaFileW" => {
            let path = guest_path(memory, arg(0), name.ends_with('W'));
            let bytes = crate::win32::crt::host_path_in(ctx, &path).and_then(|host| std::fs::read(host).ok());
            ok(bytes.and_then(|b| from_bits(ctx, &b)).unwrap_or(0))
        }
        "SetEnhMetaFileBits" => {
            let bytes = memory.read_bytes_at(arg(1), args[0] as usize).unwrap_or_default();
            ok(from_bits(ctx, &bytes).unwrap_or(0))
        }
        "CopyEnhMetaFileA" | "CopyEnhMetaFileW" => {
            let Some(file) = metafile(ctx, args[0]) else { return ok(0) };
            if arg(1) != 0 {
                let path = guest_path(memory, arg(1), name.ends_with('W'));
                let written = crate::win32::crt::resolve(ctx, &path, crate::win32::security::FileOp::Write).ok().is_some_and(|host| std::fs::write(host, &file).is_ok());
                if !written {
                    return ok(0);
                }
            }
            ok(insert(ctx, file))
        }
        // (metafile, buffer size, buffer): the size when there is no
        // buffer, else what fits copied.
        "GetEnhMetaFileBits" => {
            let Some(file) = metafile(ctx, args[0]) else { return ok(0) };
            if arg(2) == 0 {
                return ok(file.len() as u32);
            }
            let n = file.len().min(args[1] as usize);
            ok(if memory.write_bytes_at(arg(2), &file[..n]).is_some() { n as u32 } else { 0 })
        }
        "GetEnhMetaFileHeader" => {
            let Some(file) = metafile(ctx, args[0]) else { return ok(0) };
            let size = (emf::u32_at(&file, 4) as usize).min(file.len());
            if arg(2) == 0 {
                return ok(size as u32);
            }
            let n = size.min(args[1] as usize);
            ok(if memory.write_bytes_at(arg(2), &file[..n]).is_some() { n as u32 } else { 0 })
        }
        "GetEnhMetaFileDescriptionA" | "GetEnhMetaFileDescriptionW" => {
            let Some(header) = metafile(ctx, args[0]).and_then(|f| emf::Header::parse(&f)) else { return ok(u32::MAX) };
            let units = header.description;
            if units.is_empty() {
                return ok(0);
            }
            let wide = name.ends_with('W');
            let bytes: Vec<u8> = if wide { units.iter().flat_map(|c| c.to_le_bytes()).collect() } else { units.split(|&c| c == 0).map(unicode::wide_to_ansi).collect::<Vec<_>>().join(&0u8).into_iter().collect() };
            let length = if wide { units.len() } else { bytes.len() };
            if arg(2) == 0 {
                return ok(length as u32);
            }
            let chars = length.min(args[1] as usize);
            let n = if wide { 2 * chars } else { chars };
            let _ = memory.write_bytes_at(arg(2), &bytes[..n]);
            ok(chars as u32)
        }
        "GetEnhMetaFilePaletteEntries" => {
            let Some(file) = metafile(ctx, args[0]) else { return ok(u32::MAX) };
            let palette = match emf::records(&file).last().map(|(_, r)| Record::parse(r)) {
                Some(Record::Eof { palette }) => palette,
                _ => Vec::new(),
            };
            if arg(2) != 0 {
                let n = palette.len().min(args[1] as usize);
                let _ = memory.write_bytes_at(arg(2), &words(&palette[..n]));
                return ok(n as u32);
            }
            ok(palette.len() as u32)
        }
        "GdiComment" => ok(0),
        "PlayEnhMetaFile" => {
            let Some(file) = metafile(ctx, args[1]) else { return ok(0) };
            let rect = read_rect(memory, arg(2));
            ok(enumerate(ctx, memory, args[0], &file, None, 0, rect) as u32)
        }
        "EnumEnhMetaFile" => {
            let Some(file) = metafile(ctx, args[1]) else { return ok(0) };
            if args[0] != 0 && arg(4) == 0 {
                return ok(0);
            }
            let rect = if arg(4) != 0 { read_rect(memory, arg(4)) } else { None };
            ok(enumerate(ctx, memory, args[0], &file, Some(arg(2)), arg(3), rect) as u32)
        }
        // (DC, handle table, record, handles)
        "PlayEnhMetaFileRecord" => {
            let size = memory.read_u32_at(arg(2) + 4).unwrap_or(0).min(64 << 20);
            let Some(bytes) = memory.read_bytes_at(arg(2), size as usize) else { return ok(0) };
            let table = arg(1);
            let player = ctx.shared.borrow_mut().gdi.emf_play.remove(&table);
            let mut player = player.unwrap_or_else(|| Playback::new(ctx, memory, args[0], None, None, table, args[3]));
            player.hdc = args[0];
            let done = play_record(ctx, memory, &mut player, &Record::parse(&bytes));
            ctx.shared.borrow_mut().gdi.emf_play.insert(table, player);
            ok(done as u32)
        }
        _ => None,
    }
}

// ── Playing ──────────────────────────────────────────────────────────────

impl Playback {
    /// Ready to play a metafile with this header onto `hdc`, its frame
    /// onto `rect` (in the DC's logical units).
    fn new(ctx: &ApiContext, _memory: &mut dyn GuestMemory, hdc: u32, header: Option<&emf::Header>, rect: Option<RectL>, table: u64, handles: u32) -> Playback {
        let attrs = ctx.shared.borrow().gdi.dcs.get(&hdc).map(|dc| dc.attrs.clone());
        let mut init = emf::IDENTITY;
        let mut base_clip = None;
        if let Some(attrs) = &attrs {
            // The DC's own mapping (its window and viewport, then world).
            let (sx, sy) = if attrs.map_mode == 1 {
                (1.0, 1.0)
            } else {
                (attrs.viewport_ext.0 as f32 / if attrs.window_ext.0 == 0 { 1 } else { attrs.window_ext.0 } as f32, attrs.viewport_ext.1 as f32 / if attrs.window_ext.1 == 0 { 1 } else { attrs.window_ext.1 } as f32)
            };
            let page = [sx, 0.0, 0.0, sy, attrs.viewport_org.0 as f32 - sx * attrs.window_org.0 as f32, attrs.viewport_org.1 as f32 - sy * attrs.window_org.1 as f32];
            init = combine(&attrs.world, &page);
            base_clip = attrs.clip.clone();
        }
        if let (Some(h), Some(r)) = (header, rect) {
            let (fw, fh) = ((h.frame[2] - h.frame[0]) as f64, (h.frame[3] - h.frame[1]) as f64);
            if fw != 0.0 && fh != 0.0 {
                let (pw, ph) = (h.millimeters.0 as f64 / h.device.0.max(1) as f64, h.millimeters.1 as f64 / h.device.1.max(1) as f64);
                let (rw, rh) = ((r[2] - r[0]) as f64, (r[3] - r[1]) as f64);
                let (xs, ys) = (rw * 100.0 / fw * pw, rh * 100.0 / fh * ph);
                let (dx, dy) = (r[0] as f64 - rw / fw * h.frame[0] as f64, r[1] as f64 - rh / fh * h.frame[1] as f64);
                // The frame was rounded to 0.01 mm from the bounds, and the
                // rectangle back to pixels: a scale within that rounding of
                // 1 is 1, and the picture comes out as it was recorded.
                let one = |s: f64, f: f64, r: f64| (s - 1.0).abs() <= 0.5 / f.abs() + 0.5 / r.abs().max(1.0) + 1e-9;
                let (xs, dx) = if one(xs, fw, rw) { (1.0, r[0] as f64 - (h.frame[0] as f64 / (100.0 * pw)).round()) } else { (xs, dx) };
                let (ys, dy) = if one(ys, fh, rh) { (1.0, r[1] as f64 - (h.frame[1] as f64 / (100.0 * ph)).round()) } else { (ys, dy) };
                let frame = [xs as f32, 0.0, 0.0, ys as f32, dx as f32, dy as f32];
                init = combine(&frame, &init);
            }
        }
        let (device, millimeters) = header.map_or(((1, 1), (1, 1)), |h| (h.device, h.millimeters));
        Playback { hdc, init, state: MapState::default(), saved: Vec::new(), device, millimeters, base_clip, table, handles }
    }

    /// The metafile's mapping (mode, window, viewport) as a transform.
    fn page(&self) -> Xform {
        let s = &self.state;
        let (we, ve) = match s.mode {
            7 | 8 => (s.window_ext, s.viewport_ext),
            2..=6 => {
                let k = match s.mode {
                    2 => 10.0,
                    3 => 100.0,
                    4 => 1000.0 / 25.4,
                    5 => 10000.0 / 25.4,
                    _ => 14400.0 / 25.4,
                };
                ((self.millimeters.0 as f64 * k, self.millimeters.1 as f64 * k), (self.device.0 as f64, -self.device.1 as f64))
            }
            _ => ((1.0, 1.0), (1.0, 1.0)),
        };
        let (sx, sy) = (ve.0 / if we.0 == 0.0 { 1.0 } else { we.0 }, ve.1 / if we.1 == 0.0 { 1.0 } else { we.1 });
        [sx as f32, 0.0, 0.0, sy as f32, (s.viewport_org.0 - sx * s.window_org.0) as f32, (s.viewport_org.1 - sy * s.window_org.1) as f32]
    }

    /// The whole transform: the record's world, the page, then `init`.
    fn transform(&self) -> Xform {
        combine(&combine(&self.state.world, &self.page()), &self.init)
    }
}

/// Put the playback's transform on the DC.
fn apply_transform(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Playback) {
    let x = p.transform();
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&p.hdc) {
        dc.attrs.advanced = true;
        dc.attrs.compat_shapes = true;
        dc.attrs.world = x;
        dc.attrs.map_mode = 1;
        dc.attrs.window_org = (0, 0);
        dc.attrs.viewport_org = (0, 0);
        return;
    }
    let mut s = Scratch::new();
    let xf = s.put(ctx, memory, &x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    call(ctx, memory, "SetWorldTransform", &[p.hdc, xf]);
    s.free(ctx);
}

/// Play a metafile: each record through `callback` (a guest
/// ENHMFENUMPROC) or, without one, played. The callback and its data are
/// whole (a 64-bit program's, #2064).
fn enumerate(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, file: &[u8], callback: Option<u64>, data: u64, rect: Option<RectL>) -> bool {
    let Some(header) = emf::Header::parse(file) else { return false };
    let n = u32::from(header.handles).max(1);
    let ptr = memory.ptr_size();
    let mut scratch = Scratch::new();
    let table = u64::from(scratch.put(ctx, memory, &vec![0u8; (ptr * n) as usize]));
    if table == 0 {
        return false;
    }
    // The table's first entry is the metafile.
    let _ = memory.write_ptr_at(table, 0);
    // (A Windows metafile DC gets the records in the metafile's own
    // units: no state saved, set or mapped, as Windows does.)
    let playing = hdc != 0 && !crate::win32::wmf::is_recording(ctx, hdc);
    let saved = playing && call(ctx, memory, "SaveDC", &[hdc]) != 0;
    let mut player = Playback::new(ctx, memory, hdc, Some(&header), rect, table, n);
    if playing {
        // As Windows starts: the colours, alignment and modes at their
        // defaults.
        for (api, v) in [("SetTextColor", 0), ("SetBkColor", 0xFF_FFFF), ("SetTextAlign", 0), ("SetROP2", 13), ("SetArcDirection", 1), ("SetPolyFillMode", 1), ("SetStretchBltMode", 1)] {
            call(ctx, memory, api, &[hdc, v]);
        }
        apply_transform(ctx, memory, &player);
    }
    let mut result = true;
    for (_, bytes) in emf::records(file) {
        match callback {
            Some(proc_va) => {
                let rec = scratch.put(ctx, memory, bytes);
                ctx.shared.borrow_mut().gdi.emf_play.insert(table, player.clone());
                let r = memory.call_guest_at(proc_va, &[u64::from(hdc), table, u64::from(rec), u64::from(n), data]).map(|v| v as u32);
                if let Some(p) = ctx.shared.borrow_mut().gdi.emf_play.remove(&table) {
                    player = p;
                }
                if r.unwrap_or(0) == 0 {
                    result = false;
                    break;
                }
            }
            None => {
                play_record(ctx, memory, &mut player, &Record::parse(bytes));
            }
        }
    }
    if playing && saved {
        call(ctx, memory, "RestoreDC", &[hdc, -1i32 as u32]);
    }
    // The objects it made go.
    for i in 1..n {
        if let Some(h) = memory.read_ptr_at(table + u64::from(ptr * i)).filter(|&h| h != 0) {
            call(ctx, memory, "DeleteObject", &[h as u32]);
        }
    }
    scratch.free(ctx);
    result
}

fn table_get(memory: &mut dyn GuestMemory, p: &Playback, index: u32) -> u32 {
    if index == 0 || index >= p.handles {
        return 0;
    }
    memory.read_ptr_at(p.table + u64::from(memory.ptr_size() * index)).unwrap_or(0) as u32
}

fn table_set(memory: &mut dyn GuestMemory, p: &Playback, index: u32, handle: u32) {
    if index > 0 && index < p.handles {
        let at = p.table + u64::from(memory.ptr_size() * index);
        let _ = memory.write_ptr_at(at, handle as u64);
    }
}

/// A record's object made, into the table at `index` (an old one there
/// deleted).
fn table_put(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Playback, index: u32, handle: u32) {
    let old = table_get(memory, p, index);
    if old != 0 {
        call(ctx, memory, "DeleteObject", &[old]);
    }
    table_set(memory, p, index, handle);
}

/// A DIB put in guest memory as a packed DIB: (BITMAPINFO, bits).
fn put_dib(ctx: &ApiContext, memory: &mut dyn GuestMemory, s: &mut Scratch, dib: &Dib) -> (u32, u32) {
    (s.put(ctx, memory, &dib.bmi), s.put(ctx, memory, &dib.bits))
}

/// A memory DC with a record's bitmap selected (a DIB section of it), its
/// background colour set: a blit's source. (DC, bitmap).
fn source_dc(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &Playback, dib: &Dib, usage: u32, bk: u32) -> Option<(u32, u32)> {
    let mut s = Scratch::new();
    let dc = call(ctx, memory, "CreateCompatibleDC", &[p.hdc]);
    let (bmi, _) = put_dib(ctx, memory, &mut s, dib);
    let out = s.put(ctx, memory, &[0; 8]);
    let bitmap = call(ctx, memory, "CreateDIBSection", &[dc, bmi, usage, out, 0, 0]);
    let bits = memory.read_u32(out).unwrap_or(0);
    s.free(ctx);
    if dc == 0 || bitmap == 0 || bits == 0 {
        call(ctx, memory, "DeleteDC", &[dc]);
        return None;
    }
    let _ = memory.write_bytes(bits, &dib.bits);
    call(ctx, memory, "SelectObject", &[dc, bitmap]);
    call(ctx, memory, "SetBkColor", &[dc, bk]);
    Some((dc, bitmap))
}

fn drop_source(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: (u32, u32)) {
    call(ctx, memory, "DeleteDC", &[source.0]);
    call(ctx, memory, "DeleteObject", &[source.1]);
}

/// A monochrome bitmap of a 1-bit DIB (rows to WORD boundaries, top row
/// first), as a mask or a monochrome brush's pattern.
fn mono_bitmap(ctx: &ApiContext, memory: &mut dyn GuestMemory, dib: &Dib) -> u32 {
    let (w, h) = (dib.width().max(0) as usize, dib.height());
    let rows = h.unsigned_abs() as usize;
    // (The record's biWidth and biHeight: no larger than a surface, #350.)
    if !crate::win32::gfx::surface_fits(w.min(i32::MAX as usize) as i32, rows.min(i32::MAX as usize) as i32) {
        return 0;
    }
    let (from, to) = (w.div_ceil(32) * 4, w.div_ceil(16) * 2);
    let mut bits = vec![0u8; to * rows];
    for y in 0..rows {
        let line = if h > 0 { rows - 1 - y } else { y };
        if let Some(src) = dib.bits.get(line * from..line * from + to) {
            bits[y * to..(y + 1) * to].copy_from_slice(src);
        }
    }
    let mut s = Scratch::new();
    let va = s.put(ctx, memory, &bits);
    let bitmap = call(ctx, memory, "CreateBitmap", &[w as u32, rows as u32, 1, 1, va]);
    s.free(ctx);
    bitmap
}

/// A region of a record's RGNDATA (`at` moved through `x` when given).
fn make_region(ctx: &ApiContext, memory: &mut dyn GuestMemory, rgn: &emf::RgnData, x: Option<&Xform>) -> u32 {
    let mut data = emf::Record::ClipRgn { mode: 0, rgn: Some(rgn.clone()) }.bytes();
    data.drain(..16);
    let mut s = Scratch::new();
    let va = s.put(ctx, memory, &data);
    let xf = x.map_or(0, |x| s.put(ctx, memory, &x.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()));
    let h = call(ctx, memory, "ExtCreateRegion", &[xf, data.len() as u32, va]);
    s.free(ctx);
    h
}

/// The metafile's clip, in its device pixels, onto the target: moved
/// through the frame's transform and kept within the target's clip.
fn set_clip(ctx: &ApiContext, p: &Playback, rgn: Option<&emf::RgnData>, mode: u32) {
    let device = rgn.map(|rgn| {
        let mut r = Region::empty();
        for q in &rgn.rects {
            let (a, b) = (apply(&p.init, (q[0] as f32, q[1] as f32)), apply(&p.init, (q[2] as f32, q[3] as f32)));
            let rect = Rect::new(a.0.min(b.0).round() as i32, a.1.min(b.1).round() as i32, a.0.max(b.0).round() as i32, a.1.max(b.1).round() as i32);
            r = r.union(&Region::from_rect(rect));
        }
        r
    });
    let mut shared = ctx.shared.borrow_mut();
    let Some(dc) = shared.gdi.dcs.get_mut(&p.hdc) else { return };
    let current = dc.attrs.clip.clone();
    let next = match (mode, device) {
        (5, None) | (_, None) if mode == 5 => None,
        (_, None) => current,
        (5, Some(r)) => Some(r),
        (m, Some(r)) => {
            let cur = current.unwrap_or_else(|| Region::from_rect(Rect::new(-0x4000, -0x4000, 0x4000, 0x4000)));
            Some(match m {
                1 => cur.intersect(&r),
                2 => cur.union(&r),
                3 => cur.xor(&r),
                _ => cur.subtract(&r),
            })
        }
    };
    dc.attrs.clip = match (next, &p.base_clip) {
        (Some(n), Some(base)) => Some(n.intersect(base)),
        (Some(n), None) => Some(n),
        (None, base) => base.clone(),
    };
}

/// Play one record as its GDI call.
fn play_record(ctx: &ApiContext, memory: &mut dyn GuestMemory, p: &mut Playback, rec: &Record) -> bool {
    use emr::*;
    let hdc = p.hdc;
    let c = |memory: &mut dyn GuestMemory, name: &str, args: &[u32]| call(ctx, memory, name, args);
    let mut s = Scratch::new();
    let mut state_changed = false;
    // Boxes are inclusive; GDI's calls take them exclusive.
    let ex = |r: RectL| [r[0] as u32, r[1] as u32, (r[2] + 1) as u32, (r[3] + 1) as u32];
    match rec {
        Record::Header(_) | Record::Eof { .. } => {}
        Record::Value { kind: SETMAPMODE, value } => {
            p.state.mode = *value;
            state_changed = true;
        }
        Record::Point { kind: kind @ (SETWINDOWEXTEX | SETWINDOWORGEX | SETVIEWPORTEXTEX | SETVIEWPORTORGEX), point } => {
            let v = (point.0 as f64, point.1 as f64);
            match *kind {
                SETWINDOWEXTEX => p.state.window_ext = v,
                SETWINDOWORGEX => p.state.window_org = v,
                SETVIEWPORTEXTEX => p.state.viewport_ext = v,
                _ => p.state.viewport_org = v,
            }
            state_changed = true;
        }
        Record::Scale { kind, values: [xn, xd, yn, yd] } => {
            if *xd != 0 && *yd != 0 {
                let e = if *kind == SCALEVIEWPORTEXTEX { &mut p.state.viewport_ext } else { &mut p.state.window_ext };
                *e = (e.0 * *xn as f64 / *xd as f64, e.1 * *yn as f64 / *yd as f64);
                state_changed = true;
            }
        }
        Record::Transform { kind, xform, mode } => {
            p.state.world = if *kind == SETWORLDTRANSFORM {
                *xform
            } else {
                match mode {
                    1 => emf::IDENTITY,
                    2 => combine(xform, &p.state.world),
                    3 => combine(&p.state.world, xform),
                    _ => *xform,
                }
            };
            state_changed = true;
        }
        Record::Empty { kind: SAVEDC } => {
            p.saved.push(p.state.clone());
            c(memory, "SaveDC", &[hdc]);
        }
        Record::Value { kind: RESTOREDC, value } => {
            let back = *value as i32;
            let keep = if back < 0 { p.saved.len() as i32 + back } else { back - 1 };
            if keep >= 0 && (keep as usize) < p.saved.len() {
                let pops = p.saved.len() - keep as usize;
                p.state = p.saved[keep as usize].clone();
                p.saved.truncate(keep as usize);
                c(memory, "RestoreDC", &[hdc, -(pops as i32) as u32]);
                state_changed = true;
            }
        }
        Record::Value { kind, value } => {
            let api = match *kind {
                SETBKMODE => "SetBkMode",
                SETPOLYFILLMODE => "SetPolyFillMode",
                SETROP2 => "SetROP2",
                SETSTRETCHBLTMODE => "SetStretchBltMode",
                SETTEXTALIGN => "SetTextAlign",
                SETTEXTCOLOR => "SetTextColor",
                SETBKCOLOR => "SetBkColor",
                SETARCDIRECTION => "SetArcDirection",
                SETMAPPERFLAGS => "SetMapperFlags",
                SETICMMODE => "SetICMMode",
                SETLAYOUT => "SetLayout",
                SELECTCLIPPATH => "SelectClipPath",
                SETMITERLIMIT => {
                    // Set on the DC itself: SetMiterLimit's float would come
                    // from a register in a 64-bit program.
                    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                        dc.attrs.miter_limit = f32::from_bits(*value);
                    }
                    ""
                }
                SELECTOBJECT => {
                    let h = if value & emf::STOCK != 0 { c(memory, "GetStockObject", &[value & !emf::STOCK]) } else { table_get(memory, p, *value) };
                    if h != 0 {
                        c(memory, "SelectObject", &[hdc, h]);
                    }
                    ""
                }
                SELECTPALETTE => {
                    let h = if value & emf::STOCK != 0 { c(memory, "GetStockObject", &[value & !emf::STOCK]) } else { table_get(memory, p, *value) };
                    if h != 0 {
                        c(memory, "SelectPalette", &[hdc, h, 1]);
                    }
                    ""
                }
                DELETEOBJECT => {
                    let h = table_get(memory, p, *value);
                    if h != 0 {
                        c(memory, "DeleteObject", &[h]);
                        table_set(memory, p, *value, 0);
                    }
                    ""
                }
                _ => "",
            };
            if !api.is_empty() {
                let _ = try_call(ctx, memory, "GDI32.dll", api, &[hdc, *value]);
            }
        }
        Record::Empty { kind } => {
            let api = match *kind {
                BEGINPATH => "BeginPath",
                ENDPATH => "EndPath",
                CLOSEFIGURE => "CloseFigure",
                FLATTENPATH => "FlattenPath",
                WIDENPATH => "WidenPath",
                ABORTPATH => "AbortPath",
                REALIZEPALETTE => "RealizePalette",
                _ => "",
            };
            if !api.is_empty() {
                let _ = try_call(ctx, memory, "GDI32.dll", api, &[hdc]);
            }
        }
        Record::Point { kind, point } => {
            let (x, y) = (point.0 as u32, point.1 as u32);
            match *kind {
                MOVETOEX => {
                    c(memory, "MoveToEx", &[hdc, x, y, 0]);
                }
                LINETO => {
                    c(memory, "LineTo", &[hdc, x, y]);
                }
                SETBRUSHORGEX => {
                    c(memory, "SetBrushOrgEx", &[hdc, x, y, 0]);
                }
                OFFSETCLIPRGN => {
                    let (dx, dy) = ((point.0 as f32 * p.init[0]).round() as i32, (point.1 as f32 * p.init[3]).round() as i32);
                    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
                        if let Some(clip) = &mut dc.attrs.clip {
                            clip.offset(dx, dy);
                        }
                    }
                }
                _ => {}
            }
        }
        Record::Rect { kind, rect } => match *kind {
            RECTANGLE | ELLIPSE => {
                let mut args = vec![hdc];
                args.extend(ex(*rect));
                c(memory, if *kind == RECTANGLE { "Rectangle" } else { "Ellipse" }, &args);
            }
            INTERSECTCLIPRECT | EXCLUDECLIPRECT => {
                let name = if *kind == INTERSECTCLIPRECT { "IntersectClipRect" } else { "ExcludeClipRect" };
                c(memory, name, &[hdc, rect[0] as u32, rect[1] as u32, rect[2] as u32, rect[3] as u32]);
            }
            FILLPATH => {
                c(memory, "FillPath", &[hdc]);
            }
            STROKEPATH => {
                c(memory, "StrokePath", &[hdc]);
            }
            STROKEANDFILLPATH => {
                c(memory, "StrokeAndFillPath", &[hdc]);
            }
            _ => {}
        },
        Record::RoundRect { rect, corner } => {
            let mut args = vec![hdc];
            args.extend(ex(*rect));
            args.extend([corner.0 as u32, corner.1 as u32]);
            c(memory, "RoundRect", &args);
        }
        Record::Arc { kind, rect, start, end } => {
            let name = match *kind {
                ARC => "Arc",
                CHORD => "Chord",
                PIE => "Pie",
                _ => "ArcTo",
            };
            let mut args = vec![hdc];
            args.extend(ex(*rect));
            args.extend([start.0 as u32, start.1 as u32, end.0 as u32, end.1 as u32]);
            c(memory, name, &args);
        }
        // AngleArc: an ArcTo of the circle (the line to where the arc
        // starts, then the arc), the way round its sweep says, as GDI's
        // own AngleArc (the floats are not passed through the API again:
        // a 64-bit ARM program's would be read from its registers). The
        // box keeps the circle's right and bottom edge, as AngleArc's
        // circle does (#340).
        Record::AngleArc { center, radius, start, sweep } => {
            let r = *radius as i32;
            let (from, to) = gdi::angle_arc_points(*center, *radius, *start, *sweep);
            let old = c(memory, "SetArcDirection", &[hdc, if *sweep >= 0.0 { 1 } else { 2 }]);
            c(memory, "ArcTo", &[hdc, (center.0 - r) as u32, (center.1 - r) as u32, (center.0 + r + 1) as u32, (center.1 + r + 1) as u32, from.0 as u32, from.1 as u32, to.0 as u32, to.1 as u32]);
            if old != 0 {
                c(memory, "SetArcDirection", &[hdc, old]);
            }
            c(memory, "MoveToEx", &[hdc, to.0 as u32, to.1 as u32, 0]);
        }
        Record::SetPixel { point, color } => {
            c(memory, "SetPixelV", &[hdc, point.0 as u32, point.1 as u32, *color]);
        }
        Record::Poly { kind, points, .. } => {
            let name = match emf::wide_kind(*kind) {
                POLYBEZIER => "PolyBezier",
                POLYGON => "Polygon",
                POLYLINE => "Polyline",
                POLYBEZIERTO => "PolyBezierTo",
                _ => "PolylineTo",
            };
            let va = s.put(ctx, memory, &points_bytes(points));
            c(memory, name, &[hdc, va, points.len() as u32]);
        }
        Record::PolyPoly { kind, counts, points, .. } => {
            if emf::wide_kind(*kind) == POLYPOLYGON {
                let (pts, cnt) = (s.put(ctx, memory, &points_bytes(points)), s.put(ctx, memory, &words(counts)));
                c(memory, "PolyPolygon", &[hdc, pts, cnt, counts.len() as u32]);
            } else {
                // Each polyline on its own.
                let mut at = 0usize;
                for &n in counts {
                    let Some(part) = points.get(at..at + n as usize) else { break };
                    at += n as usize;
                    let va = s.put(ctx, memory, &points_bytes(part));
                    c(memory, "Polyline", &[hdc, va, n]);
                }
            }
        }
        Record::PolyDraw { points, types, .. } => {
            let (pts, ty) = (s.put(ctx, memory, &points_bytes(points)), s.put(ctx, memory, types));
            c(memory, "PolyDraw", &[hdc, pts, ty, points.len() as u32]);
        }
        Record::CreatePen { handle, style, width, color } => {
            let va = s.put(ctx, memory, &words(&[*style, width.0 as u32, width.1 as u32, *color]));
            let h = c(memory, "CreatePenIndirect", &[va]);
            table_put(ctx, memory, p, *handle, h);
        }
        Record::CreateBrush { handle, style, color, hatch } => {
            let va = s.put(ctx, memory, &words(&[*style, *color, *hatch]));
            let h = c(memory, "CreateBrushIndirect", &[va]);
            table_put(ctx, memory, p, *handle, h);
        }
        Record::ExtCreatePen { handle, style, width, brush_style, color, hatch, entries, dib } => {
            // A pattern pen's bitmap: a monochrome BS_PATTERN one as a
            // bitmap, else a packed DIB.
            let mut bitmap = 0;
            let hatch = match dib {
                Some(dib) if *brush_style == 3 => {
                    bitmap = mono_bitmap(ctx, memory, dib);
                    bitmap
                }
                Some(dib) => {
                    let mut packed = dib.bmi.clone();
                    packed.extend(&dib.bits);
                    s.put(ctx, memory, &packed)
                }
                None => *hatch,
            };
            let (lb, st) = (s.put(ctx, memory, &words(&[*brush_style, *color, hatch])), s.put(ctx, memory, &words(entries)));
            let h = c(memory, "ExtCreatePen", &[*style, *width, lb, entries.len() as u32, if entries.is_empty() { 0 } else { st }]);
            if bitmap != 0 {
                c(memory, "DeleteObject", &[bitmap]);
            }
            table_put(ctx, memory, p, *handle, h);
        }
        Record::PatternBrush { kind, handle, usage, dib } => {
            let h = if *kind == CREATEMONOBRUSH || *usage == 2 {
                // A monochrome pattern: in the DC's text and background
                // colours when drawn.
                let bitmap = mono_bitmap(ctx, memory, dib);
                let h = c(memory, "CreatePatternBrush", &[bitmap]);
                c(memory, "DeleteObject", &[bitmap]);
                h
            } else {
                let mut packed = dib.bmi.clone();
                packed.extend(&dib.bits);
                let va = s.put(ctx, memory, &packed);
                c(memory, "CreateDIBPatternBrushPt", &[va, *usage])
            };
            table_put(ctx, memory, p, *handle, h);
        }
        Record::CreateFont { handle, logfont } => {
            let va = s.put(ctx, memory, &logfont[..92.min(logfont.len())]);
            let h = c(memory, "CreateFontIndirectW", &[va]);
            table_put(ctx, memory, p, *handle, h);
        }
        Record::CreatePalette { handle, entries } => {
            let mut lp = vec![0x00, 0x03];
            lp.extend((entries.len() as u16).to_le_bytes());
            lp.extend(words(entries));
            let va = s.put(ctx, memory, &lp);
            let h = c(memory, "CreatePalette", &[va]);
            table_put(ctx, memory, p, *handle, h);
        }
        Record::Text(t) => {
            let name = if t.wide { "ExtTextOutW" } else { "ExtTextOutA" };
            let text: Vec<u8> = if t.wide { t.chars.iter().flat_map(|c| c.to_le_bytes()).collect() } else { t.chars.iter().map(|&c| c as u8).collect() };
            let tv = s.put(ctx, memory, &text);
            // The rectangle when it is used (ETO_OPAQUE, ETO_CLIPPED).
            let rv = if t.options & 6 != 0 { s.put(ctx, memory, &words(&t.rect.map(|v| v as u32))) } else { 0 };
            let dv = if t.dx.is_empty() { 0 } else { s.put(ctx, memory, &words(&t.dx.iter().map(|&d| d as u32).collect::<Vec<_>>())) };
            c(memory, name, &[hdc, t.reference.0 as u32, t.reference.1 as u32, t.options, rv, tv, t.chars.len() as u32, dv]);
        }
        Record::Region { kind, brush, stroke, rgn, .. } => {
            let h = make_region(ctx, memory, rgn, None);
            match *kind {
                FILLRGN | FRAMERGN => {
                    let b = if brush & emf::STOCK != 0 { c(memory, "GetStockObject", &[brush & !emf::STOCK]) } else { table_get(memory, p, *brush) };
                    if *kind == FILLRGN {
                        c(memory, "FillRgn", &[hdc, h, b]);
                    } else {
                        c(memory, "FrameRgn", &[hdc, h, b, stroke.0 as u32, stroke.1 as u32]);
                    }
                }
                PAINTRGN => {
                    let b = c(memory, "GetCurrentObject", &[hdc, 2]);
                    c(memory, "FillRgn", &[hdc, h, b]);
                }
                _ => {
                    // InvertRgn: each rectangle inverted.
                    for r in &rgn.rects {
                        c(memory, "PatBlt", &[hdc, r[0] as u32, r[1] as u32, (r[2] - r[0]) as u32, (r[3] - r[1]) as u32, 0x0055_0009]);
                    }
                }
            }
            c(memory, "DeleteObject", &[h]);
        }
        Record::ClipRgn { mode, rgn } => set_clip(ctx, p, rgn.as_ref(), *mode),
        Record::Blt(b) => {
            let [x, y, w, h] = b.dst.map(|v| v as u32);
            let (sx, sy) = (b.src.0 as u32, b.src.1 as u32);
            let (sw, sh) = (b.src_size.0 as u32, b.src_size.1 as u32);
            match &b.dib {
                None if b.kind == BITBLT || b.kind == STRETCHBLT => {
                    c(memory, "PatBlt", &[hdc, x, y, w, h, b.rop]);
                }
                None => {}
                Some(dib) => {
                    if let Some(src) = source_dc(ctx, memory, p, dib, b.usage, b.bk_color) {
                        match b.kind {
                            BITBLT => {
                                c(memory, "BitBlt", &[hdc, x, y, w, h, src.0, sx, sy, b.rop]);
                            }
                            STRETCHBLT => {
                                c(memory, "StretchBlt", &[hdc, x, y, w, h, src.0, sx, sy, sw, sh, b.rop]);
                            }
                            ALPHABLEND => {
                                c(memory, "GdiAlphaBlend", &[hdc, x, y, w, h, src.0, sx, sy, sw, sh, b.rop]);
                            }
                            TRANSPARENTBLT => {
                                c(memory, "GdiTransparentBlt", &[hdc, x, y, w, h, src.0, sx, sy, sw, sh, b.rop]);
                            }
                            MASKBLT | PLGBLT => {
                                let (mask, (mx, my)) = match &b.mask {
                                    Some((origin, _, m)) => (mono_bitmap(ctx, memory, m), *origin),
                                    None => (0, (0, 0)),
                                };
                                if b.kind == MASKBLT {
                                    c(memory, "MaskBlt", &[hdc, x, y, w, h, src.0, sx, sy, mask, mx as u32, my as u32, b.rop]);
                                } else {
                                    let pts = s.put(ctx, memory, &points_bytes(&b.plg));
                                    c(memory, "PlgBlt", &[hdc, pts, src.0, sx, sy, sw, sh, mask, mx as u32, my as u32]);
                                }
                                if mask != 0 {
                                    c(memory, "DeleteObject", &[mask]);
                                }
                            }
                            _ => {}
                        }
                        drop_source(ctx, memory, src);
                    }
                }
            }
        }
        Record::DiBits(d) => {
            if let Some(dib) = &d.dib {
                let (bmi, bits) = put_dib(ctx, memory, &mut s, dib);
                if d.kind == STRETCHDIBITS {
                    c(memory, "StretchDIBits", &[hdc, d.dst.0 as u32, d.dst.1 as u32, d.dst_size.0 as u32, d.dst_size.1 as u32, d.src.0 as u32, d.src.1 as u32, d.src_size.0 as u32, d.src_size.1 as u32, bits, bmi, d.usage, d.rop]);
                } else {
                    c(memory, "SetDIBitsToDevice", &[hdc, d.dst.0 as u32, d.dst.1 as u32, d.src_size.0 as u32, d.src_size.1 as u32, d.src.0 as u32, d.src.1 as u32, d.start_scan, d.scans, bits, bmi, d.usage]);
                }
            }
        }
        Record::GradientFill { mode, vertices, shapes, mesh, .. } => {
            let raw: Vec<u8> = vertices.iter().flat_map(|((x, y), colour)| [words(&[*x as u32, *y as u32]), colour.iter().flat_map(|c| c.to_le_bytes()).collect()].concat()).collect();
            let (vv, mv) = (s.put(ctx, memory, &raw), s.put(ctx, memory, &words(mesh)));
            c(memory, "GdiGradientFill", &[hdc, vv, vertices.len() as u32, mv, *shapes, *mode]);
        }
        Record::Comment(data) => {
            // Into a metafile DC, kept.
            if is_recording(ctx, hdc) {
                record(ctx, hdc, Record::Comment(data.clone()));
            }
        }
        _ => {}
    }
    s.free(ctx);
    if state_changed {
        apply_transform(ctx, memory, p);
    }
    true
}

/// CF_ENHMETAFILE on the clipboard: the metafile's file.
pub fn clipboard_bytes(ctx: &ApiContext, handle: u32) -> Option<Vec<u8>> {
    metafile(ctx, handle)
}

/// A metafile handle of a file kept on the clipboard.
pub fn clipboard_handle(ctx: &ApiContext, bytes: &[u8]) -> Option<u32> {
    from_bits(ctx, bytes)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod high_tests;
#[cfg(test)]
mod wine;
