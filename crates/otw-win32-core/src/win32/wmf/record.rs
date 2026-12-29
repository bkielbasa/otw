//! A Windows metafile DC (`CreateMetaFile`): every GDI call drawn into it
//! kept as a record, laid out as Windows writes it ([MS-WMF]; Wine's
//! dlls/gdi32/metadc.c and its tests' byte-exact metafiles are the
//! reference, #650).
//!
//! Unlike an enhanced metafile DC, a Windows one keeps no state: a call is
//! recorded, not made, and answers as Windows answers it (TRUE, the
//! previous object for SelectObject; GetPixel and the other getters
//! fail). The objects selected into it are created in the metafile the
//! first time (their slot the first free one of its handle table, which
//! its header counts at its fullest) and deleted from it when the program
//! deletes them; `CloseMetaFile` ends it with META_EOF.
//!
//! Parameters are 16-bit words, written last to first: a point is (y, x),
//! a rectangle (bottom, right, top, left), a COLORREF or ROP its low word
//! then its high.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{meta, HEADER};
use crate::win32::gdi::{self, Brush, GdiObject};
use crate::win32::{unicode, ApiContext, ApiOutcome, GuestMemory};

/// What a metafile DC has recorded so far.
#[derive(Clone, Debug, Default)]
pub struct Recorder {
    /// The records after the header.
    body: Vec<u8>,
    /// mtNoObjects: the most objects in its table at once.
    objects: u16,
    /// mtMaxRecord, in words.
    largest: u32,
    /// The handle table: the GDI object in each slot, 0 a free one.
    handles: Vec<u32>,
    /// The file it is written to on CloseMetaFile.
    pub file: Option<std::path::PathBuf>,
    /// The pen, brush and font selected (not deleted from the metafile
    /// while they are).
    pen: u32,
    brush: u32,
    font: u32,
}

impl Recorder {
    pub fn new(file: Option<std::path::PathBuf>) -> Recorder {
        Recorder {
            file,
            pen: gdi::STOCK_BASE + 7 * 4,
            brush: gdi::STOCK_BASE,
            font: gdi::STOCK_BASE + 14 * 4,
            ..Default::default()
        }
    }

    /// A record of `function` with `params` (in the order they are in the
    /// file).
    pub fn push(&mut self, function: u16, params: &[u16]) {
        let mut bytes = Vec::with_capacity(2 * params.len());
        for p in params {
            bytes.extend_from_slice(&p.to_le_bytes());
        }
        self.push_bytes(function, &bytes);
    }

    /// A record whose parameters are `bytes` (padded to a word).
    pub fn push_bytes(&mut self, function: u16, bytes: &[u8]) {
        let words = 3 + bytes.len().div_ceil(2) as u32;
        self.body.extend_from_slice(&words.to_le_bytes());
        self.body.extend_from_slice(&function.to_le_bytes());
        self.body.extend_from_slice(bytes);
        if bytes.len() % 2 == 1 {
            self.body.push(0);
        }
        self.largest = self.largest.max(words);
    }

    fn find(&self, handle: u32) -> Option<u16> {
        self.handles.iter().position(|&h| h == handle).map(|i| i as u16)
    }

    /// The first free slot for `handle`.
    fn add(&mut self, handle: u32) -> u16 {
        let index = match self.handles.iter().position(|&h| h == 0) {
            Some(i) => i,
            None => {
                self.handles.push(0);
                self.handles.len() - 1
            }
        };
        self.handles[index] = handle;
        let in_use = self.handles.iter().filter(|&&h| h != 0).count() as u16;
        self.objects = self.objects.max(in_use);
        index as u16
    }

    /// META_DELETEOBJECT for an object the program deletes (not while it
    /// is selected, as Windows keeps it then).
    pub fn delete(&mut self, handle: u32) {
        if handle == self.pen || handle == self.brush || handle == self.font {
            return;
        }
        if let Some(index) = self.find(handle) {
            self.push(meta::DELETEOBJECT, &[index]);
            self.handles[index as usize] = 0;
        }
    }

    /// The metafile: its header (in memory, version 3), the records and
    /// META_EOF.
    pub fn finish(mut self) -> Vec<u8> {
        self.push(meta::EOF, &[]);
        let mut file = Vec::with_capacity(HEADER + self.body.len());
        for word in [1u16, 9, 0x300] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        file.extend_from_slice(&(((HEADER + self.body.len()) / 2) as u32).to_le_bytes());
        file.extend_from_slice(&self.objects.to_le_bytes());
        file.extend_from_slice(&self.largest.to_le_bytes());
        file.extend_from_slice(&0u16.to_le_bytes());
        file.extend_from_slice(&self.body);
        file
    }
}

/// Whether `hdc` is a Windows metafile DC.
pub fn is_recording(ctx: &ApiContext, hdc: u32) -> bool {
    ctx.shared.borrow().gdi.wmf.contains_key(&hdc)
}

fn with_rec<R>(ctx: &ApiContext, hdc: u32, f: impl FnOnce(&mut Recorder) -> R) -> Option<R> {
    ctx.shared.borrow_mut().gdi.wmf.get_mut(&hdc).map(f)
}

fn record(ctx: &ApiContext, hdc: u32, function: u16, params: &[u16]) {
    with_rec(ctx, hdc, |r| r.push(function, params));
}

fn w(v: u32) -> u16 {
    v as u16
}

fn hi(v: u32) -> u16 {
    (v >> 16) as u16
}

/// A CREATE* record for a GDI object, as Windows writes it: the
/// function and its parameter bytes. None for what a metafile does not
/// take (a bitmap).
fn create_record(object: &GdiObject) -> Option<(u16, Vec<u8>)> {
    let words = |values: &[u16]| values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    Some(match object {
        // LOGPEN16: style, width as a point, colour.
        GdiObject::Pen(p) => (meta::CREATEPENINDIRECT, words(&[w(p.style), w(p.width as u32), 0, w(p.color), hi(p.color)])),
        // LOGBRUSH16: style, colour, hatch.
        GdiObject::Brush(Brush::Solid(c)) => (meta::CREATEBRUSHINDIRECT, words(&[0, w(*c), hi(*c), 0])),
        GdiObject::Brush(Brush::Null) => (meta::CREATEBRUSHINDIRECT, words(&[1, 0, 0, 0])),
        GdiObject::Brush(Brush::Hatch(style, c)) => (meta::CREATEBRUSHINDIRECT, words(&[2, w(*c), hi(*c), w(*style)])),
        // (style, usage, the packed DIB): a monochrome pattern as
        // BS_PATTERN, black and white, any other BS_DIBPATTERNPT.
        GdiObject::Brush(Brush::Pattern(surface)) => {
            let mono = surface.is_mono();
            let mut dib = crate::win32::emfdc::surface_dib(surface, mono);
            if mono {
                dib.bmi.extend_from_slice(&[0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0]);
            }
            let mut bytes = words(&[if mono { 3 } else { 5 }, 0]);
            bytes.extend(dib.bmi);
            bytes.extend(dib.bits);
            (meta::DIBCREATEPATTERNBRUSH, bytes)
        }
        // LOGFONT16: height, width, escapement, orientation, weight, then
        // italic, underline, strike-out, charset, precisions, quality,
        // pitch and family, and the face (32 bytes, zero-padded).
        GdiObject::Font(lf) => {
            let mut bytes = words(&[w(lf.height as u32), w(lf.width as u32), w(lf.escapement as u32), w(lf.orientation as u32), w(lf.weight as u32)]);
            bytes.extend_from_slice(&[u8::from(lf.italic), u8::from(lf.underline), u8::from(lf.strike), lf.charset, lf.out_precision, lf.clip_precision, lf.quality, lf.pitch]);
            let mut face = lf.face.clone();
            face.truncate(31);
            face.resize(32, 0);
            bytes.extend(face);
            (meta::CREATEFONTINDIRECT, bytes)
        }
        // LOGPALETTE: version 0x300, count, PALETTEENTRYs (red first).
        GdiObject::Palette(entries) => {
            let mut bytes = words(&[0x300, entries.len() as u16]);
            for &c in entries {
                bytes.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8, 0]);
            }
            (meta::CREATEPALETTE, bytes)
        }
        GdiObject::Region(region) => (meta::CREATEREGION, region_bytes(region)),
        _ => return None,
    })
}

/// A region as META_CREATEREGION keeps it ([MS-WMF] 2.2.1.5, as Wine
/// writes it): a header, its bounds, then its bands, each its x pairs
/// between its count, top and bottom and the count again.
pub fn region_bytes(region: &crate::win32::gfx::Region) -> Vec<u8> {
    let rects = region.banded();
    let mut scans: Vec<u16> = Vec::new();
    let (mut bands, mut largest) = (0u16, 0u16);
    let mut i = 0;
    while i < rects.len() {
        let (top, bottom) = (rects[i].top, rects[i].bottom);
        let mut xs = Vec::new();
        while i < rects.len() && rects[i].top == top && rects[i].bottom == bottom {
            xs.push(rects[i].left as u16);
            xs.push(rects[i].right as u16);
            i += 1;
        }
        let count = xs.len() as u16;
        scans.push(count);
        scans.push(top as u16);
        scans.push(bottom as u16);
        scans.extend(xs);
        scans.push(count);
        bands += 1;
        largest = largest.max(count);
    }
    let bounds = rects.iter().fold(None, |acc: Option<crate::win32::gfx::Rect>, r| Some(acc.map_or(*r, |a| a.union(r)))).unwrap_or_default();
    // (Words from the record's function on: the region's size in bytes.)
    let size = 2 * (1 + 11 + scans.len()) as u16;
    let mut words = vec![0u16, 6, 0x2F6, 0, size, bands, largest, bounds.left as u16, bounds.top as u16, bounds.right as u16, bounds.bottom as u16];
    words.extend(scans);
    words.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// A slot taken by an object Windows does not follow (a region or
/// palette made for one record): the program deleting it records
/// nothing.
const UNTRACKED: u32 = u32::MAX;

/// The slot of `handle` in the metafile, its CREATE record written first
/// if it is not there yet (`reuse`: else always a new one, as a region,
/// a palette or a FillRgn brush is). None if the metafile cannot take it.
fn object_index(ctx: &ApiContext, hdc: u32, handle: u32, reuse: bool) -> Option<u16> {
    if reuse {
        if let Some(index) = with_rec(ctx, hdc, |r| r.find(handle)).flatten() {
            return Some(index);
        }
    }
    let mut object = ctx.shared.borrow().gdi.objects.get(&handle).cloned()?;
    // Windows' stock pens are 0 wide (drawn 1 pixel wide).
    if let GdiObject::Pen(pen) = &mut object {
        if (crate::win32::gdi::STOCK_BASE..crate::win32::gdi::STOCK_BASE + 20 * 4).contains(&handle) {
            pen.width = 0;
        }
    }
    let (function, bytes) = create_record(&object)?;
    let tracked = !matches!(object, GdiObject::Region(_) | GdiObject::Palette(_));
    with_rec(ctx, hdc, |r| {
        r.push_bytes(function, &bytes);
        r.add(if tracked { handle } else { UNTRACKED })
    })
}

/// A GDI object's kind, for SelectObject: OBJ_PEN 1, OBJ_BRUSH 2,
/// OBJ_FONT 6, OBJ_REGION 8; 0 for anything else.
fn kind_of(ctx: &ApiContext, handle: u32) -> u32 {
    match ctx.shared.borrow().gdi.objects.get(&handle) {
        Some(GdiObject::Pen(_)) => 1,
        Some(GdiObject::Brush(_)) => 2,
        Some(GdiObject::Font(_)) => 6,
        Some(GdiObject::Region(_)) => 8,
        _ => 0,
    }
}

/// SelectObject on a metafile DC: the object created in it (once) and
/// selected; the one selected before returned. A region is the clip.
fn select(ctx: &ApiContext, hdc: u32, handle: u32) -> u32 {
    let kind = kind_of(ctx, handle);
    if kind == 8 {
        return select_clip(ctx, hdc, handle);
    }
    if kind == 0 {
        return 0;
    }
    let Some(index) = object_index(ctx, hdc, handle, true) else { return 0 };
    with_rec(ctx, hdc, |r| {
        r.push(meta::SELECTOBJECT, &[index]);
        let slot = match kind {
            1 => &mut r.pen,
            2 => &mut r.brush,
            _ => &mut r.font,
        };
        std::mem::replace(slot, handle)
    })
    .unwrap_or(0)
}

/// ExtSelectClipRgn(RGN_COPY) as Windows records it: the region created,
/// selected and deleted again. NULLREGION, or ERROR.
fn select_clip(ctx: &ApiContext, hdc: u32, region: u32) -> u32 {
    if region == 0 {
        return 1;
    }
    let Some(index) = object_index(ctx, hdc, region, false) else { return 0 };
    with_rec(ctx, hdc, |r| {
        r.push(meta::SELECTOBJECT, &[index]);
        r.push(meta::DELETEOBJECT, &[index]);
        r.handles[index as usize] = 0;
    });
    1
}

/// A region painted with `function` (and a brush), each made anew in the
/// metafile.
fn region_record(ctx: &ApiContext, hdc: u32, function: u16, region: u32, brush: Option<u32>, extra: &[u16]) -> u32 {
    let Some(rgn) = object_index(ctx, hdc, region, false) else { return 0 };
    let brush = match brush {
        Some(b) => match object_index(ctx, hdc, b, false) {
            Some(i) => Some(i),
            None => return 0,
        },
        None => None,
    };
    // FILLREGION (region, brush); FRAMEREGION (region, brush, x, y),
    // last to first.
    let mut params: Vec<u16> = extra.iter().rev().copied().collect();
    if let Some(b) = brush {
        params.push(b);
    }
    params.push(rgn);
    record(ctx, hdc, function, &params);
    1
}

fn read_points(memory: &mut dyn GuestMemory, va: u64, count: u32) -> Option<Vec<u16>> {
    let bytes = memory.read_bytes_at(va, 8 * count as usize)?;
    Some(bytes.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as u16).collect())
}

/// META_EXTTEXTOUT: (y, x, count, options, [rectangle], the string
/// padded to a word, [advances]).
fn text(ctx: &ApiContext, hdc: u32, x: i32, y: i32, options: u32, rect: Option<[i32; 4]>, string: &[u8], dx: Option<Vec<i32>>) {
    let mut words = vec![y as u16, x as u16, string.len() as u16, options as u16];
    if options & 6 != 0 {
        let r = rect.unwrap_or_default();
        words.extend([r[0] as u16, r[1] as u16, r[2] as u16, r[3] as u16]);
    }
    let mut bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend_from_slice(string);
    if string.len() % 2 == 1 {
        bytes.push(0);
    }
    if let Some(dx) = dx {
        bytes.extend(dx.iter().flat_map(|&d| (d as i16).to_le_bytes()));
    }
    with_rec(ctx, hdc, |r| r.push_bytes(meta::EXTTEXTOUT, &bytes));
}

/// A blit's DIB record: META_DIBBITBLT (rop, ySrc, xSrc, height, width,
/// yDst, xDst, DIB) or META_DIBSTRETCHBLT (rop, srcHeight, srcWidth,
/// ySrc, xSrc, height, width, yDst, xDst, DIB).
#[allow(clippy::too_many_arguments)]
fn blit(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, dst: [i32; 4], src_dc: u32, src: [i32; 4], rop: u32, stretch: bool) -> u32 {
    // A ROP without a source is a pattern blit.
    if (rop ^ (rop >> 2)) & 0x33_0000 == 0 {
        record(ctx, hdc, meta::PATBLT, &[w(rop), hi(rop), dst[3] as u16, dst[2] as u16, dst[1] as u16, dst[0] as u16]);
        return 1;
    }
    let Some((dib, _, _)) = crate::win32::emfdc::source_dib(ctx, memory, src_dc) else { return 0 };
    let mut words = vec![w(rop), hi(rop)];
    if stretch {
        words.extend([src[3] as u16, src[2] as u16]);
    }
    words.extend([src[1] as u16, src[0] as u16, dst[3] as u16, dst[2] as u16, dst[1] as u16, dst[0] as u16]);
    let mut bytes: Vec<u8> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    bytes.extend(dib.bmi);
    bytes.extend(dib.bits);
    with_rec(ctx, hdc, |r| r.push_bytes(if stretch { meta::DIBSTRETCHBLT } else { meta::DIBBITBLT }, &bytes));
    1
}

/// Arguments a recorded call takes.
fn count(name: &str) -> usize {
    match name {
        "SaveDC" | "RealizePalette" | "DeleteDC" | "GetLayout" | "GetBkColor" | "GetTextColor" | "GetPolyFillMode" | "GetMapMode" | "GetBkMode" | "GetROP2" | "GetTextAlign" | "BeginPath" | "EndPath" | "AbortPath" | "CloseFigure" | "FillPath" | "StrokePath" | "StrokeAndFillPath" => 1,
        "SetDCBrushColor" | "SetDCPenColor" | "SelectClipPath" => 2,
        "PolyBezier" | "PolyBezierTo" | "PolylineTo" => 3,
        "PolyDraw" => 4,
        "RestoreDC" | "SetTextAlign" | "SetBkMode" | "SetBkColor" | "SetTextColor" | "SetROP2" | "SetRelAbs" | "SetPolyFillMode" | "SetStretchBltMode" | "SetLayout" | "SetMapMode"
        | "SetTextCharacterExtra" | "SetMapperFlags" | "SelectObject" | "SelectClipRgn" | "PaintRgn" | "InvertRgn" | "GetDeviceCaps" | "GetCurrentPositionEx" | "GetViewportOrgEx" | "GetViewportExtEx" | "GetWindowOrgEx" | "GetWindowExtEx" => 2,
        "OffsetClipRgn" | "SetTextJustification" | "LineTo" | "Polyline" | "Polygon" | "SelectPalette" | "FillRgn" | "ExtSelectClipRgn" | "GetPixel" | "FillRect" => 3,
        "SetViewportExtEx" | "SetViewportOrgEx" | "SetWindowExtEx" | "SetWindowOrgEx" | "OffsetViewportOrgEx" | "OffsetWindowOrgEx" | "MoveToEx" | "SetPixel" | "SetPixelV" | "PolyPolygon" | "FloodFill" => 4,
        "IntersectClipRect" | "ExcludeClipRect" | "Ellipse" | "Rectangle" | "TextOutA" | "TextOutW" | "FrameRgn" | "Escape" | "ExtFloodFill" => 5,
        "ScaleViewportExtEx" | "ScaleWindowExtEx" | "PatBlt" | "ExtEscape" => 6,
        "RoundRect" => 7,
        "ExtTextOutA" | "ExtTextOutW" => 8,
        "Arc" | "Pie" | "Chord" | "BitBlt" | "ArcTo" => 9,
        "StretchBlt" => 11,
        "SetDIBitsToDevice" => 12,
        "StretchDIBits" => 13,
        _ => 0,
    }
}

/// A GDI call on a Windows metafile DC: recorded, and answered as
/// Windows answers it. None for a call that is not on one (or not one a
/// metafile DC takes: it goes on as usual).
pub fn intercept(ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32]) -> Option<ApiOutcome> {
    if ctx.shared.borrow().gdi.wmf.is_empty() || args.is_empty() {
        return None;
    }
    if dll.eq_ignore_ascii_case("user32.dll") && name != "FillRect" {
        return None;
    }
    // A deleted object leaves the metafiles that have it.
    if name == "DeleteObject" {
        for rec in ctx.shared.borrow_mut().gdi.wmf.values_mut() {
            rec.delete(args[0]);
        }
        return None;
    }
    let hdc = args[0];
    if !is_recording(ctx, hdc) {
        return None;
    }
    let n = count(name);
    if n == 0 || args.len() < n {
        return None;
    }
    let ok = |v: u32| Some(ApiOutcome::new(v, n));
    let a = |i: usize| args[i];
    // A pointer, whole: a 64-bit program's may be above 4 GiB (#2246).
    let at = |i: usize| crate::win32::x64::whole_arg(ctx, args, i);
    let s = |i: usize| args[i] as u16;
    let one = |function: u16, params: &[u16]| {
        record(ctx, hdc, function, params);
        Some(ApiOutcome::new(1, n))
    };
    match name {
        "SaveDC" => one(meta::SAVEDC, &[]),
        "RestoreDC" => one(meta::RESTOREDC, &[s(1)]),
        "RealizePalette" => one(meta::REALIZEPALETTE, &[]),
        "SetBkMode" => one(meta::SETBKMODE, &[s(1)]),
        "SetMapMode" => one(meta::SETMAPMODE, &[s(1)]),
        "SetROP2" => one(meta::SETROP2, &[s(1)]),
        "SetRelAbs" => one(meta::SETRELABS, &[s(1)]),
        "SetPolyFillMode" => one(meta::SETPOLYFILLMODE, &[s(1)]),
        "SetStretchBltMode" => one(meta::SETSTRETCHBLTMODE, &[s(1)]),
        "SetTextCharacterExtra" => one(meta::SETTEXTCHAREXTRA, &[s(1)]),
        "SetTextAlign" => one(meta::SETTEXTALIGN, &[w(a(1)), hi(a(1))]),
        "SetBkColor" => one(meta::SETBKCOLOR, &[w(a(1)), hi(a(1))]),
        "SetTextColor" => one(meta::SETTEXTCOLOR, &[w(a(1)), hi(a(1))]),
        "SetLayout" => one(meta::SETLAYOUT, &[w(a(1)), hi(a(1))]),
        "SetMapperFlags" => one(meta::SETMAPPERFLAGS, &[w(a(1)), hi(a(1))]),
        // (x, y) as (y, x).
        "SetWindowOrgEx" => one(meta::SETWINDOWORG, &[s(2), s(1)]),
        "SetWindowExtEx" => one(meta::SETWINDOWEXT, &[s(2), s(1)]),
        "SetViewportOrgEx" => one(meta::SETVIEWPORTORG, &[s(2), s(1)]),
        "SetViewportExtEx" => one(meta::SETVIEWPORTEXT, &[s(2), s(1)]),
        "OffsetWindowOrgEx" => one(meta::OFFSETWINDOWORG, &[s(2), s(1)]),
        "OffsetViewportOrgEx" => one(meta::OFFSETVIEWPORTORG, &[s(2), s(1)]),
        "OffsetClipRgn" => one(meta::OFFSETCLIPRGN, &[s(2), s(1)]),
        "SetTextJustification" => one(meta::SETTEXTJUSTIFICATION, &[s(2), s(1)]),
        "MoveToEx" => one(meta::MOVETO, &[s(2), s(1)]),
        "LineTo" => one(meta::LINETO, &[s(2), s(1)]),
        // (xNum, xDenom, yNum, yDenom) last to first.
        "ScaleWindowExtEx" | "ScaleViewportExtEx" => one(if name == "ScaleWindowExtEx" { meta::SCALEWINDOWEXT } else { meta::SCALEVIEWPORTEXT }, &[s(4), s(3), s(2), s(1)]),
        "IntersectClipRect" => one(meta::INTERSECTCLIPRECT, &[s(4), s(3), s(2), s(1)]),
        "ExcludeClipRect" => one(meta::EXCLUDECLIPRECT, &[s(4), s(3), s(2), s(1)]),
        "Ellipse" => one(meta::ELLIPSE, &[s(4), s(3), s(2), s(1)]),
        "Rectangle" => one(meta::RECTANGLE, &[s(4), s(3), s(2), s(1)]),
        "RoundRect" => one(meta::ROUNDRECT, &[s(6), s(5), s(4), s(3), s(2), s(1)]),
        "Arc" | "Pie" | "Chord" => {
            let function = match name {
                "Arc" => meta::ARC,
                "Pie" => meta::PIE,
                _ => meta::CHORD,
            };
            one(function, &[s(8), s(7), s(6), s(5), s(4), s(3), s(2), s(1)])
        }
        // Not in a Windows metafile: paths, the DC colours, curves and
        // drawing from the current position (which it does not keep).
        "ArcTo" | "PolyDraw" | "PolyBezier" | "PolyBezierTo" | "PolylineTo" | "BeginPath" | "EndPath" | "AbortPath" | "CloseFigure" | "FillPath" | "StrokePath" | "StrokeAndFillPath" | "SelectClipPath" => ok(0),
        "SetDCBrushColor" | "SetDCPenColor" | "GetLayout" => ok(u32::MAX),
        "SetPixel" | "SetPixelV" => one(meta::SETPIXEL, &[w(a(3)), hi(a(3)), s(2), s(1)]),
        "FloodFill" => one(meta::FLOODFILL, &[w(a(3)), hi(a(3)), s(2), s(1)]),
        "ExtFloodFill" => one(meta::EXTFLOODFILL, &[s(4), w(a(3)), hi(a(3)), s(2), s(1)]),
        "PatBlt" => one(meta::PATBLT, &[w(a(5)), hi(a(5)), s(4), s(3), s(2), s(1)]),
        "Polyline" | "Polygon" => {
            let Some(points) = read_points(memory, at(1), a(2).min(0x4000)) else { return ok(0) };
            let mut params = vec![a(2) as u16];
            params.extend(points);
            one(if name == "Polygon" { meta::POLYGON } else { meta::POLYLINE }, &params)
        }
        // (points, counts, polygons)
        "PolyPolygon" => {
            let polygons = a(3).min(0x4000);
            let Some(counts) = memory.read_bytes_at(at(2), 4 * polygons as usize) else { return ok(0) };
            let counts: Vec<u32> = counts.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
            let total: u32 = counts.iter().sum::<u32>().min(0x4000);
            let Some(points) = read_points(memory, at(1), total) else { return ok(0) };
            let mut params = vec![polygons as u16];
            params.extend(counts.iter().map(|&c| c as u16));
            params.extend(points);
            one(meta::POLYPOLYGON, &params)
        }
        "TextOutA" | "TextOutW" | "ExtTextOutA" | "ExtTextOutW" => {
            let ext = name.starts_with("Ext");
            let (x, y) = (a(1) as i32, a(2) as i32);
            let (options, rect_va, text_va, count, dx_va) = if ext { (a(3), at(4), at(5), a(6), at(7)) } else { (0, 0, at(3), a(4), 0) };
            let count = count.min(0x4000) as usize;
            let string = if name.ends_with('W') {
                let units = memory.read_bytes_at(text_va, 2 * count).unwrap_or_default();
                let units: Vec<u16> = units.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                unicode::wide_to_ansi(&units)
            } else {
                memory.read_bytes_at(text_va, count).unwrap_or_default()
            };
            let rect = (rect_va != 0).then(|| memory.read_bytes_at(rect_va, 16)).flatten().map(|b| core::array::from_fn(|i| i32::from_le_bytes([b[4 * i], b[4 * i + 1], b[4 * i + 2], b[4 * i + 3]])));
            let dx = (dx_va != 0).then(|| memory.read_bytes_at(dx_va, 4 * count)).flatten().map(|b| {
                let mut dx: Vec<i32> = b.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                dx.resize(string.len(), 0);
                dx
            });
            text(ctx, hdc, x, y, options, rect, &string, dx);
            ok(1)
        }
        "SelectObject" => ok(select(ctx, hdc, a(1))),
        "SelectClipRgn" => ok(select_clip(ctx, hdc, a(1))),
        // Only RGN_COPY.
        "ExtSelectClipRgn" => ok(if a(2) == 5 { select_clip(ctx, hdc, a(1)) } else { 0 }),
        // The palette created and selected, each time.
        "SelectPalette" => {
            let Some(index) = object_index(ctx, hdc, a(1), false) else { return ok(0) };
            record(ctx, hdc, meta::SELECTPALETTE, &[index]);
            ok(1)
        }
        "PaintRgn" => ok(region_record(ctx, hdc, meta::PAINTREGION, a(1), None, &[])),
        "InvertRgn" => ok(region_record(ctx, hdc, meta::INVERTREGION, a(1), None, &[])),
        "FillRgn" => ok(region_record(ctx, hdc, meta::FILLREGION, a(1), Some(a(2)), &[])),
        // (region, brush, width, height): the width and height last to
        // first.
        "FrameRgn" => ok(region_record(ctx, hdc, meta::FRAMEREGION, a(1), Some(a(2)), &[s(3), s(4)])),
        "BitBlt" => ok(blit(ctx, memory, hdc, [a(1) as i32, a(2) as i32, a(3) as i32, a(4) as i32], a(5), [a(6) as i32, a(7) as i32, a(3) as i32, a(4) as i32], a(8), false)),
        "StretchBlt" => ok(blit(ctx, memory, hdc, [a(1) as i32, a(2) as i32, a(3) as i32, a(4) as i32], a(5), [a(6) as i32, a(7) as i32, a(8) as i32, a(9) as i32], a(10), true)),
        // (x, y, w, h, xSrc, ySrc, wSrc, hSrc, bits, info, usage, rop):
        // the source's height returned.
        "StretchDIBits" => {
            let Some(dib) = crate::win32::emfdc::user_dib(memory, at(10), at(9), a(11), None) else { return ok(0) };
            let rop = a(12);
            let mut bytes: Vec<u8> = [w(rop), hi(rop), s(11), s(8), s(7), s(6), s(5), s(4), s(3), s(2), s(1)].iter().flat_map(|v| v.to_le_bytes()).collect();
            bytes.extend(dib.bmi);
            bytes.extend(dib.bits);
            with_rec(ctx, hdc, |r| r.push_bytes(meta::STRETCHDIB, &bytes));
            ok(a(8))
        }
        // (x, y, w, h, xSrc, ySrc, startScan, lines, bits, info, usage):
        // the lines returned.
        "SetDIBitsToDevice" => {
            let Some(dib) = crate::win32::emfdc::user_dib(memory, at(10), at(9), a(11), Some(a(8))) else { return ok(0) };
            let mut bytes: Vec<u8> = [s(11), s(8), s(7), s(6), s(5), s(4), s(3), s(2), s(1)].iter().flat_map(|v| v.to_le_bytes()).collect();
            bytes.extend(dib.bmi);
            bytes.extend(dib.bits);
            with_rec(ctx, hdc, |r| r.push_bytes(meta::SETDIBTODEV, &bytes));
            ok(a(8))
        }
        // (escape, input size, input, output): META_ESCAPE (escape,
        // size, the bytes); none that answers.
        "Escape" | "ExtEscape" => {
            // (Escape asks for no output size: it is recorded.)
            let (input, size, output_size) = if name == "Escape" { (at(3), a(2), 0) } else { (at(3), a(2), a(4)) };
            if output_size != 0 {
                return ok(0);
            }
            let bytes = if input != 0 { memory.read_bytes_at(input, (size as usize).min(0xFFFF)).unwrap_or_default() } else { Vec::new() };
            let mut params = [s(1), bytes.len() as u16].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
            params.extend(bytes);
            with_rec(ctx, hdc, |r| r.push_bytes(meta::ESCAPE, &params));
            ok(1)
        }
        // FillRect as user32 does it: the brush selected, a PatBlt, the
        // one before selected back. A colour index + 1 is its system
        // brush.
        "FillRect" => {
            let Some(r) = memory.read_bytes_at(at(1), 16) else { return ok(0) };
            let v = |i: usize| i32::from_le_bytes([r[4 * i], r[4 * i + 1], r[4 * i + 2], r[4 * i + 3]]);
            let brush = if (1..=31).contains(&a(2)) { crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &crate::kernel::pe::ImportName::ByName("GetSysColorBrush".into()), &[a(2) - 1], 0).map_or(0, |o| o.value) } else { a(2) };
            let previous = select(ctx, hdc, brush);
            if previous == 0 {
                return ok(0);
            }
            let (x, y) = (v(0), v(1));
            // PATCOPY.
            record(ctx, hdc, meta::PATBLT, &[0x0021, 0x00F0, (v(3) - y) as u16, (v(2) - x) as u16, y as u16, x as u16]);
            select(ctx, hdc, previous);
            ok(1)
        }
        "GetDeviceCaps" => ok(if a(1) == 2 { 5 } else { 0 }),
        // A metafile DC has no state to give.
        "GetPixel" | "GetBkColor" | "GetTextColor" => ok(u32::MAX),
        "GetTextAlign" => ok(u32::MAX),
        "GetPolyFillMode" | "GetMapMode" | "GetBkMode" | "GetROP2" | "GetCurrentPositionEx" | "GetViewportOrgEx" | "GetViewportExtEx" | "GetWindowOrgEx" | "GetWindowExtEx" => ok(0),
        "DeleteDC" => {
            ctx.shared.borrow_mut().gdi.wmf.remove(&hdc);
            None
        }
        _ => None,
    }
}

/// `CreateMetaFile(file)`: a metafile DC; with a file name the file is
/// made now (empty until CloseMetaFile). 0 if it cannot be.
pub fn create(ctx: &ApiContext, file: Option<std::path::PathBuf>) -> u32 {
    if let Some(path) = &file {
        if std::fs::write(path, b"").is_err() {
            return 0;
        }
    }
    let mut shared = ctx.shared.borrow_mut();
    let hdc = shared.gdi.new_dc(gdi::DcTarget::Info);
    shared.gdi.wmf.insert(hdc, Recorder::new(file));
    hdc
}

/// `CloseMetaFile(hdc)`: the metafile (written to its file, if it has
/// one) and the DC gone; None if `hdc` is not a metafile DC.
pub fn close(ctx: &ApiContext, hdc: u32) -> Option<Vec<u8>> {
    let rec = ctx.shared.borrow_mut().gdi.wmf.remove(&hdc)?;
    let file = rec.file.clone();
    let bits = rec.finish();
    ctx.shared.borrow_mut().gdi.dcs.remove(&hdc);
    if let Some(path) = file {
        std::fs::write(path, &bits).ok()?;
    }
    Some(bits)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::*;
    use crate::kernel::pe::ImportName;
    use crate::win32::nt6::testing::Sparse;

    fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
        crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
    }

    /// A metafile's bytes (GetMetaFileBitsEx).
    fn bits(ctx: &ApiContext, memory: &mut Sparse, hmf: u32) -> Vec<u8> {
        let size = gdi(ctx, memory, "GetMetaFileBitsEx", &[hmf, 0, 0]);
        assert!(size > 0, "no metafile");
        assert_eq!(gdi(ctx, memory, "GetMetaFileBitsEx", &[hmf, size, 0x0080_0000]), size);
        memory.read_bytes(0x0080_0000, size as usize).unwrap()
    }

    fn put_words(memory: &mut Sparse, va: u32, values: &[i32]) {
        memory.write_bytes(va, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    }

    // Wine's dlls/gdi32/tests/metafile.c: the metafiles Windows writes.
    const MF_BLANK_BITS: [u8; 24] = [0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x0c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00];
    const MF_GRAPHICS_BITS: [u8; 68] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x22, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x14, 0x02, 0x01, 0x00, 0x01, 0x00, 0x05, 0x00, 0x00, 0x00, 0x13, 0x02, 0x02,
        0x00, 0x02, 0x00, 0x05, 0x00, 0x00, 0x00, 0x14, 0x02, 0x01, 0x00, 0x01, 0x00, 0x07, 0x00, 0x00, 0x00, 0x18, 0x04, 0x02, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const MF_DCBRUSH_BITS: [u8; 84] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x2a, 0x00, 0x00, 0x00, 0x02, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0xfc, 0x02, 0x00, 0x00, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
        0x00, 0x2d, 0x01, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0xfa, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x2d, 0x01, 0x01, 0x00, 0x07, 0x00, 0x00, 0x00, 0x1b, 0x04,
        0x14, 0x00, 0x14, 0x00, 0x0a, 0x00, 0x0a, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const MF_TEXTOUT_ON_PATH_BITS: [u8; 50] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x19, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x32, 0x0a, 0x16, 0x00, 0x0b, 0x00, 0x04, 0x00, 0x00, 0x00, 0x54, 0x65, 0x73,
        0x74, 0x03, 0x00, 0x05, 0x00, 0x08, 0x00, 0x0c, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const MF_CLIP_BITS: [u8; 100] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x32, 0x00, 0x00, 0x00, 0x01, 0x00, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x14, 0x00, 0x00, 0x00, 0xff, 0x06, 0x00, 0x00, 0x06, 0x00, 0xf6, 0x02, 0x00, 0x00, 0x24, 0x00, 0x01,
        0x00, 0x02, 0x00, 0x11, 0x00, 0x22, 0x00, 0x33, 0x00, 0x44, 0x00, 0x02, 0x00, 0x22, 0x00, 0x44, 0x00, 0x11, 0x00, 0x33, 0x00, 0x02, 0x00, 0x04, 0x00, 0x00, 0x00, 0x2d, 0x01, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0xf0, 0x01, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x14, 0x02, 0x30, 0x00, 0x01, 0x00, 0x05, 0x00, 0x00, 0x00, 0x13, 0x02, 0x30, 0x00, 0x20, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const MF_SETLAYOUT_BITS: [u8; 84] = [
        0x01, 0x00, 0x09, 0x00, 0x00, 0x03, 0x2a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x49, 0x01, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x49, 0x01, 0x01,
        0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x49, 0x01, 0x08, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x49, 0x01, 0x00, 0x00, 0x00, 0x80, 0x05, 0x00, 0x00, 0x00, 0x49, 0x01, 0x09, 0x00, 0x00, 0x00, 0x05, 0x00,
        0x00, 0x00, 0x49, 0x01, 0x01, 0x00, 0x00, 0x80, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// MF_PATTERN_BRUSH_BITS' first record: an 8 x 8 monochrome pattern
    /// brush (CreateBitmap's rows 1, 2, ... 8) as BS_PATTERN, black and
    /// white, bottom-up.
    const MF_PATTERN_BRUSH_FIRST: [u8; 90] = [
        0x2d, 0x00, 0x00, 0x00, 0x42, 0x01, 0x03, 0x00, 0x00, 0x00, 0x28, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x20, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0x00, 0x08, 0x00, 0x00, 0x00, 0x07, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00,
        0x05, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
    ];

    #[test]
    fn an_empty_metafile_dc_closes_as_windows_writes_it() {
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        assert_ne!(dc, 0);
        assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[dc]), 4, "OBJ_METADC");
        assert_eq!(gdi(&ctx, &mut m, "GetDeviceCaps", &[dc, 2]), 5, "TECHNOLOGY: DT_METAFILE");
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[mf]), 9, "OBJ_METAFILE");
        assert_eq!(gdi(&ctx, &mut m, "GetObjectType", &[dc]), 0, "the DC is gone");
        assert_eq!(gdi(&ctx, &mut m, "CloseMetaFile", &[dc]), 0, "closed twice");
        assert_eq!(bits(&ctx, &mut m, mf), MF_BLANK_BITS);
    }

    #[test]
    fn lines_and_an_ellipse_record_byte_for_byte_and_nothing_is_kept() {
        // test_mf_Graphics: MoveToEx leaves its old point alone, ArcTo
        // and PolyDraw are not in a metafile, the DC has no position.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileW", &[0]);
        assert_eq!(gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 1, 0]), 1);
        assert_eq!(gdi(&ctx, &mut m, "LineTo", &[dc, 2, 2]), 1);
        put_words(&mut m, 0x3000, &[-0x2153_4111, -0x2153_4111]);
        assert_eq!(gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 1, 0x3000]), 1);
        assert_eq!(m.read_bytes(0x3000, 4).unwrap(), (-0x2153_4111i32).to_le_bytes(), "the old point untouched");
        assert_eq!(gdi(&ctx, &mut m, "Ellipse", &[dc, 0, 0, 2, 2]), 1);
        assert_eq!(gdi(&ctx, &mut m, "ArcTo", &[dc, 1, 2, 30, 40, 11, 12, 23, 24]), 0);
        assert_eq!(gdi(&ctx, &mut m, "PolyDraw", &[dc, 0x3000, 0x3100, 2]), 0);
        assert_eq!(gdi(&ctx, &mut m, "GetCurrentPositionEx", &[dc, 0x3000]), 0);
        assert_eq!(gdi(&ctx, &mut m, "GetPixel", &[dc, 5, 5]), u32::MAX, "CLR_INVALID");
        assert_eq!(gdi(&ctx, &mut m, "GetBkColor", &[dc]), u32::MAX);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(bits(&ctx, &mut m, mf), MF_GRAPHICS_BITS);
    }

    #[test]
    fn text_with_advances_and_no_path_record_as_windows_writes_them() {
        // test_mf_ExtTextOut_on_path: no path on a metafile DC; the
        // string padded to a word, its advances after it.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        assert_eq!(gdi(&ctx, &mut m, "BeginPath", &[dc]), 0);
        m.write_bytes(0x3000, b"Test");
        put_words(&mut m, 0x3100, &[3, 5, 8, 12]);
        assert_eq!(gdi(&ctx, &mut m, "ExtTextOutA", &[dc, 11, 22, 0, 0, 0x3000, 4, 0x3100]), 1);
        assert_eq!(gdi(&ctx, &mut m, "EndPath", &[dc]), 0);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(bits(&ctx, &mut m, mf), MF_TEXTOUT_ON_PATH_BITS);
    }

    #[test]
    fn the_dc_brush_and_pen_record_as_their_colours_and_set_dc_colours_fail() {
        // test_mf_DCBrush.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        let (dc_brush, dc_pen) = (gdi(&ctx, &mut m, "GetStockObject", &[18]), gdi(&ctx, &mut m, "GetStockObject", &[19]));
        assert_eq!(gdi(&ctx, &mut m, "SelectObject", &[dc, dc_brush]), gdi(&ctx, &mut m, "GetStockObject", &[0]), "WHITE_BRUSH before");
        assert_eq!(gdi(&ctx, &mut m, "SelectObject", &[dc, dc_pen]), gdi(&ctx, &mut m, "GetStockObject", &[7]), "BLACK_PEN before");
        assert_eq!(gdi(&ctx, &mut m, "SetDCBrushColor", &[dc, 0x55_5555]), u32::MAX);
        assert_eq!(gdi(&ctx, &mut m, "SetDCPenColor", &[dc, 0x55_4433]), u32::MAX);
        assert_eq!(gdi(&ctx, &mut m, "Rectangle", &[dc, 10, 10, 20, 20]), 1);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(bits(&ctx, &mut m, mf), MF_DCBRUSH_BITS);
    }

    #[test]
    fn a_clip_region_is_created_selected_and_deleted() {
        // test_mf_clipping: SelectClipRgn answers NULLREGION and writes
        // the region, SELECTOBJECT (not SELECTCLIPREGION) and DELETEOBJECT.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        let region = gdi(&ctx, &mut m, "CreateRectRgn", &[0x11, 0x22, 0x33, 0x44]);
        assert_eq!(gdi(&ctx, &mut m, "SelectClipRgn", &[dc, region]), 1);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 0x30, 0]);
        gdi(&ctx, &mut m, "LineTo", &[dc, 0x20, 0x30]);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(bits(&ctx, &mut m, mf), MF_CLIP_BITS);
    }

    #[test]
    fn set_layout_records_its_flags_and_answers_true() {
        // test_mf_SetLayout.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileW", &[0]);
        for layout in [0, 1, 8, 0x8000_0000, 9, 0x8000_0001] {
            assert_eq!(gdi(&ctx, &mut m, "SetLayout", &[dc, layout]), 1);
            assert_eq!(gdi(&ctx, &mut m, "GetLayout", &[dc]), u32::MAX, "GDI_ERROR");
        }
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        assert_eq!(bits(&ctx, &mut m, mf), MF_SETLAYOUT_BITS);
    }

    #[test]
    fn a_monochrome_pattern_brush_records_as_bs_pattern() {
        // test_mf_PatternBrush's first brush.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        m.write_bytes(0x3000, &[1, 0, 2, 0, 3, 0, 4, 0, 5, 0, 6, 0, 7, 0, 8, 0]);
        let bitmap = gdi(&ctx, &mut m, "CreateBitmap", &[8, 8, 1, 1, 0x3000]);
        let brush = gdi(&ctx, &mut m, "CreatePatternBrush", &[bitmap]);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        assert_ne!(gdi(&ctx, &mut m, "SelectObject", &[dc, brush]), 0);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        let file = bits(&ctx, &mut m, mf);
        assert_eq!(&file[18..18 + MF_PATTERN_BRUSH_FIRST.len()], MF_PATTERN_BRUSH_FIRST);
        assert_eq!(&file[18 + 90..18 + 98], [4, 0, 0, 0, 0x2D, 0x01, 0, 0], "selected as object 0");
    }

    #[test]
    fn attributes_answer_true_and_objects_are_made_once_and_deleted_when_freed() {
        // test_mf_attrs, test_mf_SetPixel; an object deleted while not
        // selected leaves the metafile (its slot reused), one selected
        // stays.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        assert_eq!(gdi(&ctx, &mut m, "SetTextAlign", &[dc, 8]), 1);
        assert_eq!(gdi(&ctx, &mut m, "SetBkMode", &[dc, 1]), 1);
        assert_eq!(gdi(&ctx, &mut m, "SetPixel", &[dc, 5, 5, 0x03_0201]), 1);
        assert_eq!(gdi(&ctx, &mut m, "SaveDC", &[dc]), 1);
        let red = gdi(&ctx, &mut m, "CreatePen", &[0, 1, 0xFF]);
        let blue = gdi(&ctx, &mut m, "CreatePen", &[0, 1, 0xFF_0000]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, red]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, blue]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, red]);
        assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[blue]), 1);
        assert_eq!(gdi(&ctx, &mut m, "DeleteObject", &[red]), 1, "deleted, but still in the metafile");
        let green = gdi(&ctx, &mut m, "CreatePen", &[0, 1, 0xFF00]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, green]);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        let file = bits(&ctx, &mut m, mf);
        let mut found = Vec::new();
        for (function, rec) in super::super::records(&file) {
            found.push((function, rec[6..].to_vec()));
        }
        let functions: Vec<u16> = found.iter().map(|(f, _)| *f).collect();
        assert_eq!(
            functions,
            [meta::SETTEXTALIGN, meta::SETBKMODE, meta::SETPIXEL, meta::SAVEDC, meta::CREATEPENINDIRECT, meta::SELECTOBJECT, meta::CREATEPENINDIRECT, meta::SELECTOBJECT, meta::SELECTOBJECT, meta::DELETEOBJECT, meta::CREATEPENINDIRECT, meta::SELECTOBJECT]
        );
        assert_eq!(found[2].1, [0x0201, 0x0003, 5, 5].iter().flat_map(|v: &u16| v.to_le_bytes()).collect::<Vec<u8>>(), "SetPixel: colour, y, x");
        assert_eq!(found[9].1, [1, 0], "the blue pen's slot");
        assert_eq!(found[11].1, [1, 0], "the green pen takes it");
        assert_eq!(u16::from_le_bytes([file[10], file[11]]), 2, "two objects at most");
    }

    /// A 40 x 40 white DIB section selected into a memory DC.
    fn canvas(ctx: &ApiContext, memory: &mut Sparse) -> u32 {
        let dc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
        put_words(memory, 0x00F0_0000, &[40, 40, -40, 0x0020_0001, 0, 0, 0, 0, 0, 0]);
        let bitmap = gdi(ctx, memory, "CreateDIBSection", &[dc, 0x00F0_0000, 0, 0x00F0_0100, 0, 0]);
        gdi(ctx, memory, "SelectObject", &[dc, bitmap]);
        gdi(ctx, memory, "PatBlt", &[dc, 0, 0, 40, 40, 0x00FF_0062]);
        dc
    }

    #[test]
    fn what_a_metafile_dc_records_plays_back_as_it_was_drawn() {
        // Brushes and pens, a filled rectangle, FillRect (user32's
        // select, PatBlt, select back), a polygon, a region painted and
        // a DIB stretched: played onto a DIB section.
        let ctx = ApiContext::default();
        let mut m = Sparse::new(4);
        let dc = gdi(&ctx, &mut m, "CreateMetaFileA", &[0]);
        let red = gdi(&ctx, &mut m, "CreateSolidBrush", &[0xFF]);
        let none = gdi(&ctx, &mut m, "GetStockObject", &[8]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, red]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, none]);
        gdi(&ctx, &mut m, "Rectangle", &[dc, 0, 0, 10, 10]);
        let green = gdi(&ctx, &mut m, "CreateSolidBrush", &[0xFF00]);
        put_words(&mut m, 0x3000, &[10, 0, 20, 10]);
        assert_eq!(user(&ctx, &mut m, "FillRect", &[dc, 0x3000, green]), 1);
        put_words(&mut m, 0x3100, &[20, 0, 30, 0, 30, 10]);
        gdi(&ctx, &mut m, "Polygon", &[dc, 0x3100, 3]);
        let blue = gdi(&ctx, &mut m, "CreateSolidBrush", &[0xFF_0000]);
        let region = gdi(&ctx, &mut m, "CreateRectRgn", &[0, 20, 10, 30]);
        let part = gdi(&ctx, &mut m, "CreateRectRgn", &[20, 25, 30, 30]);
        gdi(&ctx, &mut m, "CombineRgn", &[region, region, part, 2]);
        assert_eq!(gdi(&ctx, &mut m, "FillRgn", &[dc, region, blue]), 1);
        // A 2 x 1 24-bit DIB, yellow then white, stretched to 10 x 5.
        put_words(&mut m, 0x3200, &[40, 2, 1, 0x0018_0001, 0, 0, 0, 0, 0, 0]);
        m.write_bytes(0x3300, &[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
        assert_eq!(gdi(&ctx, &mut m, "StretchDIBits", &[dc, 30, 30, 10, 5, 0, 0, 2, 1, 0x3300, 0x3200, 0, 0x00CC_0020]), 1);
        let mf = gdi(&ctx, &mut m, "CloseMetaFile", &[dc]);
        let target = canvas(&ctx, &mut m);
        assert_eq!(gdi(&ctx, &mut m, "PlayMetaFile", &[target, mf]), 1);
        let pixel = |m: &mut Sparse, x: u32, y: u32| gdi(&ctx, m, "GetPixel", &[target, x, y]);
        assert_eq!(pixel(&mut m, 5, 5), 0xFF, "the red rectangle");
        assert_eq!(pixel(&mut m, 15, 5), 0xFF00, "FillRect's green");
        assert_eq!(pixel(&mut m, 27, 3), 0xFF, "the polygon, with the red brush selected back");
        assert_eq!(pixel(&mut m, 5, 25), 0xFF_0000, "the region's first part");
        assert_eq!(pixel(&mut m, 25, 27), 0xFF_0000, "its second");
        assert_eq!(pixel(&mut m, 25, 22), 0xFF_FFFF, "outside it");
        assert_eq!(pixel(&mut m, 32, 32), 0x00_FFFF, "the DIB's yellow");
        assert_eq!(pixel(&mut m, 38, 32), 0xFF_FFFF, "its white");
    }

    #[test]
    fn a_metafile_dc_writes_its_file_when_closed() {
        // CreateMetaFile(file): the file made empty at once, the
        // metafile in it on CloseMetaFile (test_metafile_file).
        let ctx = ApiContext::default();
        let path = std::env::temp_dir().join(format!("otw-wmf-{}.wmf", std::process::id()));
        let dc = create(&ctx, Some(path.clone()));
        assert_ne!(dc, 0);
        assert_eq!(std::fs::read(&path).unwrap().len(), 0);
        let mut m = Sparse::new(4);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 1, 0]);
        gdi(&ctx, &mut m, "LineTo", &[dc, 2, 2]);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 1, 0]);
        gdi(&ctx, &mut m, "Ellipse", &[dc, 0, 0, 2, 2]);
        assert_eq!(close(&ctx, dc).unwrap(), MF_GRAPHICS_BITS);
        assert_eq!(std::fs::read(&path).unwrap(), MF_GRAPHICS_BITS);
        let _ = std::fs::remove_file(&path);
    }
}
