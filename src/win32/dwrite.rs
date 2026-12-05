//! DirectWrite (`DWrite.dll`): the font and glyph rendering API current
//! Windows programs draw text with, over the host's TrueType fonts
//! (`win32::fonts`). Served: the factory, the system font collection with
//! its families, fonts and localized names, font faces (metrics, glyph
//! lookup, font tables), font files with the local loader and streams,
//! rendering parameters, glyph-run analyses that draw glyphs into alpha
//! textures, glyph outlines, and GDI interop for LOGFONTs. Of the
//! interfaces added after Windows 7, IDWriteFactory2's glyph-run analysis
//! (no colour glyphs) and its system font fallback (IDWriteFontFallback:
//! the fonts a character the asked-for family lacks comes from, as GDI
//! links them, `fontlink`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use crate::win32::{
    fonts::{self, FontDb},
    unicode, ApiContext, ApiOutcome, GuestMemory,
};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;
const E_INVALIDARG: u64 = 0x8007_0057;
const E_FAIL: u64 = 0x8000_4005;
const E_NOT_SUFFICIENT_BUFFER: u64 = 0x8007_007A;
const DWRITE_E_NOCOLOR: u64 = 0x8898_500C;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Factory,
    Collection,
    Family,
    FontList,
    Font,
    Strings,
    Face,
    File,
    Loader,
    Stream,
    Params,
    Analysis,
    Interop,
    Fallback,
}

const UNKNOWN: [&str; 3] = ["QueryInterface", "AddRef", "Release"];

fn methods(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &[
            "GetSystemFontCollection",
            "CreateCustomFontCollection",
            "RegisterFontCollectionLoader",
            "UnregisterFontCollectionLoader",
            "CreateFontFileReference",
            "CreateCustomFontFileReference",
            "CreateFontFace",
            "CreateRenderingParams",
            "CreateMonitorRenderingParams",
            "CreateCustomRenderingParams",
            "RegisterFontFileLoader",
            "UnregisterFontFileLoader",
            "CreateTextFormat",
            "CreateTypography",
            "GetGdiInterop",
            "CreateTextLayout",
            "CreateGdiCompatibleTextLayout",
            "CreateEllipsisTrimmingSign",
            "CreateTextAnalyzer",
            "CreateNumberSubstitution",
            "CreateGlyphRunAnalysis",
            // IDWriteFactory1
            "GetEudcFontCollection",
            "CreateCustomRenderingParams1",
            // IDWriteFactory2 (Qt 6 warns for every glyph it draws
            // without it, and Notepad Next shows each warning in its log,
            // drawing more glyphs: the program never rested).
            "GetSystemFontFallback",
            "CreateFontFallbackBuilder",
            "TranslateColorGlyphRun",
            "CreateCustomRenderingParams2",
            "CreateGlyphRunAnalysis2",
        ],
        Kind::Collection => &["GetFontFamilyCount", "GetFontFamily", "FindFamilyName", "GetFontFromFontFace"],
        Kind::FontList => &["GetFontCollection", "GetFontCount", "GetFont"],
        Kind::Family => {
            &["GetFontCollection", "GetFontCount", "GetFont", "GetFamilyNames", "GetFirstMatchingFont", "GetMatchingFonts"]
        }
        Kind::Font => &[
            "GetFontFamily",
            "GetWeight",
            "GetStretch",
            "GetStyle",
            "IsSymbolFont",
            "GetFaceNames",
            "GetInformationalStrings",
            "GetSimulations",
            "GetMetrics",
            "HasCharacter",
            "CreateFontFace",
            // IDWriteFont1 (Qt 6's DirectWrite font database skips fonts
            // without it).
            "GetMetrics1",
            "GetPanose",
            "GetUnicodeRanges",
            "IsMonospacedFont",
        ],
        Kind::Strings => {
            &["GetCount", "FindLocaleName", "GetLocaleNameLength", "GetLocaleName", "GetStringLength", "GetString"]
        }
        Kind::Face => &[
            "GetType",
            "GetFiles",
            "GetIndex",
            "GetSimulations",
            "IsSymbolFont",
            "GetMetrics",
            "GetGlyphCount",
            "GetDesignGlyphMetrics",
            "GetGlyphIndices",
            "TryGetFontTable",
            "ReleaseFontTable",
            "GetGlyphRunOutline",
            "GetRecommendedRenderingMode",
            "GetGdiCompatibleMetrics",
            "GetGdiCompatibleGlyphMetrics",
        ],
        Kind::File => &["GetReferenceKey", "GetLoader", "Analyze"],
        Kind::Loader => &["CreateStreamFromKey", "GetFilePathLengthFromKey", "GetFilePathFromKey", "GetLastWriteTimeFromKey"],
        Kind::Stream => &["ReadFileFragment", "ReleaseFileFragment", "GetFileSize", "GetLastWriteTime"],
        Kind::Params => &["GetGamma", "GetEnhancedContrast", "GetClearTypeLevel", "GetPixelGeometry", "GetRenderingMode"],
        Kind::Analysis => &["GetAlphaTextureBounds", "CreateAlphaTexture", "GetAlphaBlendParams"],
        Kind::Interop => &[
            "CreateFontFromLOGFONT",
            "ConvertFontToLOGFONT",
            "ConvertFontFaceToLOGFONT",
            "CreateFontFaceFromHdc",
            "CreateBitmapRenderTarget",
        ],
        Kind::Fallback => &["MapCharacters"],
    }
}

const KINDS: [Kind; 14] = [
    Kind::Factory,
    Kind::Collection,
    Kind::Family,
    Kind::FontList,
    Kind::Font,
    Kind::Strings,
    Kind::Face,
    Kind::File,
    Kind::Loader,
    Kind::Stream,
    Kind::Params,
    Kind::Analysis,
    Kind::Interop,
    Kind::Fallback,
];

fn prefix(kind: Kind) -> String {
    format!("DW_{kind:?}_")
}

/// Every method's entry-point name, for the thunk table.
pub fn entry_names() -> Vec<String> {
    let mut names = vec!["DWriteCreateFactory".to_string()];
    for kind in KINDS {
        for method in UNKNOWN.iter().chain(methods(kind)) {
            names.push(format!("{}{method}", prefix(kind)));
        }
    }
    names
}

/// The interfaces each object answers QueryInterface for (beyond
/// IUnknown): GUIDs as written.
fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &[
            "b859ee5a-d838-4b5b-a2e8-1adc7d93db48",
            // IDWriteFactory1, IDWriteFactory2
            "30572f99-dac6-41db-a16e-0486307e606a",
            "0439fc60-ca44-4994-8dee-3a9af7b732ec",
        ],
        Kind::Collection => &["a84cee02-3eea-4eee-a827-87c1a02a0fcc"],
        Kind::Family => &["da20d8ef-812a-4c43-9802-62ec4abd7add", "1a0d8438-1d97-4ec1-aef9-a2fb86ed6acb"],
        Kind::FontList => &["1a0d8438-1d97-4ec1-aef9-a2fb86ed6acb"],
        Kind::Font => &["acd16696-8c14-4f5d-877e-fe3fc1d32737", "acd16696-8c14-4f5d-877e-fe3fc1d32738"],
        Kind::Strings => &["08eb5d8f-0ae8-4d6e-a1b2-2f21b72c7c5b"],
        Kind::Face => &["5f49804d-7024-4d43-bfa9-d25984f53849"],
        Kind::File => &["739d886a-cef5-47dc-8769-1a8b41bebbb0"],
        Kind::Loader => &["b2d9f3ec-c9fe-4a11-a2ec-d86208f7c0a2", "727cad4e-d6af-4c9e-8a08-d695b11caa49"],
        Kind::Stream => &["6d4865fe-0ab8-4d91-8f62-5dd6be34a3e0"],
        Kind::Params => &["2f0da53a-2add-47cd-82ee-d9ec34688e75"],
        Kind::Analysis => &["7d97dbf7-e085-42d4-81e3-6a883bded118"],
        Kind::Interop => &["1edd9491-9853-4299-898f-6432983b6f3a"],
        Kind::Fallback => &["efa008f9-f7a1-48bf-b05c-f224713cc0ff"],
    }
}

fn guid_bytes(text: &str) -> [u8; 16] {
    let hex: String = text.chars().filter(|c| *c != '-').collect();
    let byte = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap_or(0);
    let mut out = [0u8; 16];
    // Data1, Data2, Data3 little-endian; Data4 as written.
    out[..4].copy_from_slice(&[byte(3), byte(2), byte(1), byte(0)]);
    out[4..6].copy_from_slice(&[byte(5), byte(4)]);
    out[6..8].copy_from_slice(&[byte(7), byte(6)]);
    for i in 8..16 {
        out[i] = byte(i);
    }
    out
}

#[derive(Clone, Debug)]
enum Object {
    Factory,
    Collection,
    Family(usize),
    FontList(Vec<usize>),
    Font(usize),
    Strings(Vec<(String, String)>),
    Face(usize, u32),
    File(usize),
    Loader,
    Stream(usize),
    Params { gamma: f32, contrast: f32, cleartype: f32, geometry: u32, mode: u32 },
    Analysis { rendered: fonts::Rendered, aliased: bool },
    Interop,
    Fallback,
}

impl Object {
    fn kind(&self) -> Kind {
        match self {
            Object::Factory => Kind::Factory,
            Object::Collection => Kind::Collection,
            Object::Family(_) => Kind::Family,
            Object::FontList(_) => Kind::FontList,
            Object::Font(_) => Kind::Font,
            Object::Strings(_) => Kind::Strings,
            Object::Face(..) => Kind::Face,
            Object::File(_) => Kind::File,
            Object::Loader => Kind::Loader,
            Object::Stream(_) => Kind::Stream,
            Object::Params { .. } => Kind::Params,
            Object::Analysis { .. } => Kind::Analysis,
            Object::Interop => Kind::Interop,
            Object::Fallback => Kind::Fallback,
        }
    }
}

#[derive(Default)]
pub struct State {
    objects: HashMap<u32, (Object, u32)>,
    vtables: HashMap<Kind, u32>,
    singletons: HashMap<Kind, u32>,
    faces: HashMap<(usize, u32), u32>,
    /// Font files copied into guest memory for streams.
    file_views: HashMap<usize, u32>,
    /// Font tables copied into guest memory (TryGetFontTable), by font
    /// file and the table's place in it: (address, length). Each is copied
    /// once and handed out again on every later call (#110), as Windows
    /// hands out a pointer into the font file; ReleaseFontTable leaves it
    /// there for the next.
    tables: HashMap<(usize, usize, usize), (u32, u32)>,
}

impl std::fmt::Debug for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "dwrite::State({} objects)", self.objects.len())
    }
}

fn trace() -> bool {
    std::env::var_os("OTW_TRACE_DWRITE").is_some()
}

pub fn arg_count(name: &str) -> Option<usize> {
    if name == "DWriteCreateFactory" {
        return Some(3);
    }
    if name == "DW_Fallback_MapCharacters" {
        return Some(12);
    }
    name.starts_with("DW_").then_some(10)
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().dwrite.vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = UNKNOWN.iter().chain(methods(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let table = ctx.shared.borrow_mut().heap.alloc(8 * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let _ = memory.write_u64(table + 8 * index as u32, ctx.builtin_proc(name) as u64);
    }
    ctx.shared.borrow_mut().dwrite.vtables.insert(kind, table);
    table
}

fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let kind = object.kind();
    let table = vtable(ctx, memory, kind);
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_u64(va, table as u64);
    let _ = memory.write_u64(va + 8, 0);
    ctx.shared.borrow_mut().dwrite.objects.insert(va, (object, 1));
    va
}

fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: Object) -> u32 {
    let kind = object.kind();
    if let Some(&va) = ctx.shared.borrow().dwrite.singletons.get(&kind) {
        return va;
    }
    let va = new_object(ctx, memory, object);
    ctx.shared.borrow_mut().dwrite.singletons.insert(kind, va);
    va
}

fn face_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, face: usize, simulations: u32) -> u32 {
    if let Some(&va) = ctx.shared.borrow().dwrite.faces.get(&(face, simulations)) {
        return va;
    }
    let va = new_object(ctx, memory, Object::Face(face, simulations));
    ctx.shared.borrow_mut().dwrite.faces.insert((face, simulations), va);
    va
}

/// A face's tables, cmap and metrics. On a face's first use (by any
/// process: the font cache is shared, and locked on its own) its file is
/// read and parsed, slow work done without the process's lock (#110).
fn face_data(ctx: &ApiContext, db: &FontDb, face: usize) -> std::sync::Arc<fonts::FaceData> {
    db.cached_face_data(face).unwrap_or_else(|| crate::win32::slow::blocking(ctx, || db.face_data(face)))
}

/// Font table `tag` of `face` in guest memory: (address, length), or None
/// when the face has no such table. Copied once per process and font-file
/// place (faces of a collection share tables), then handed out again.
fn font_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, db: &FontDb, face: usize, tag: &[u8; 4]) -> Option<(u32, u32)> {
    let data = face_data(ctx, db, face);
    let &(at, length) = data.tables.get(tag)?;
    let table = data.table(tag)?;
    let key = (db.faces[face].file, at, length);
    if let Some(&copied) = ctx.shared.borrow().dwrite.tables.get(&key) {
        return Some(copied);
    }
    let block = ctx.shared.borrow_mut().heap.alloc((table.len() as u32).max(1)).unwrap_or(0);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, table);
    ctx.shared.borrow_mut().dwrite.tables.insert(key, (block, table.len() as u32));
    Some((block, table.len() as u32))
}

fn object(ctx: &ApiContext, va: u32) -> Option<Object> {
    ctx.shared.borrow().dwrite.objects.get(&va).map(|(o, _)| o.clone())
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    if at != 0 {
        let _ = memory.write_u64(at, value as u64);
    }
}

fn put32(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    if at != 0 {
        let _ = memory.write_u32(at, value);
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn font_metrics(face: &fonts::Face) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(20);
    for value in [
        face.units_per_em,
        face.ascent,
        face.descent,
        face.line_gap as u16,
        face.cap_height,
        face.x_height,
        face.underline_position as u16,
        face.underline_thickness,
        face.strikeout_position as u16,
        face.strikeout_thickness,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// DWRITE_FONT_METRICS1: DWRITE_FONT_METRICS, the font's bounding box
/// (head), sub- and superscript offsets and sizes (OS/2), and whether its
/// typographic metrics are to be used (OS/2 USE_TYPO_METRICS).
fn font_metrics1(face: &fonts::Face, head: Option<&[u8]>, os2: Option<&[u8]>) -> Vec<u8> {
    let mut bytes = font_metrics(face);
    let i16_at = |table: Option<&[u8]>, at: usize| table.and_then(|t| t.get(at..at + 2)).map_or(0, |b| i16::from_be_bytes([b[0], b[1]]));
    // glyphBox left, top, right, bottom: head's xMin, yMax, xMax, yMin.
    for value in [i16_at(head, 36), i16_at(head, 42), i16_at(head, 40), i16_at(head, 38)] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    // Subscript x, y offsets and x, y sizes; then superscript's (DWrite's
    // order: position before size).
    for at in [14, 16, 10, 12, 22, 24, 18, 20] {
        bytes.extend_from_slice(&i16_at(os2, at).to_le_bytes());
    }
    let typographic = os2.and_then(|t| t.get(62..64)).is_some_and(|b| u16::from_be_bytes([b[0], b[1]]) & 0x80 != 0);
    bytes.extend_from_slice(&u32::from(typographic).to_le_bytes());
    bytes
}

/// The first and last characters a font maps.
fn mapped_range(data: &fonts::FaceData) -> (u32, u32) {
    let first = (0x20..0x100).find(|&c| data.glyph_index(c) != 0).unwrap_or(0x20);
    let last = (0x100..=0xFFFF).rev().find(|&c| data.glyph_index(c) != 0).unwrap_or(0xFF);
    (first, last)
}

fn f32_at(value: u64) -> f32 {
    f32::from_bits(value as u32)
}

/// Copy a font file into guest memory once (for streams).
fn file_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, db: &FontDb, file: usize) -> u32 {
    if let Some(&va) = ctx.shared.borrow().dwrite.file_views.get(&file) {
        return va;
    }
    let data = db.file_data(file);
    let va = memory.map_region(crate::kernel::memory::POOL_BASE, (data.len() as u32).max(1)).unwrap_or(0);
    if va != 0 {
        let _ = memory.write_bytes(va, &data);
    }
    ctx.shared.borrow_mut().dwrite.file_views.insert(file, va);
    va
}

/// LOGFONTW for a face: height, width, escapement, orientation, weight,
/// italic, underline, strike out, charset, precisions, quality, pitch,
/// face name.
fn logfont(memory: &mut dyn GuestMemory, at: u32, face: &fonts::Face, family: &str) {
    let mut bytes = vec![0u8; 92];
    bytes[0..4].copy_from_slice(&(-16i32).to_le_bytes());
    bytes[16..20].copy_from_slice(&face.weight.to_le_bytes());
    bytes[20] = u8::from(face.style != 0);
    bytes[23] = 1; // DEFAULT_CHARSET
    for (index, unit) in wide(family).into_iter().take(31).enumerate() {
        bytes[28 + index * 2..30 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    let _ = memory.write_bytes(at, &bytes);
}

/// The family index a face belongs to (its first listing).
fn family_of(db: &FontDb, face: usize) -> usize {
    db.families.iter().position(|f| f.faces.contains(&face)).unwrap_or(0)
}

/// A glyph run analysis: the run's glyphs drawn into coverage.
#[allow(clippy::too_many_arguments)]
fn analyse(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    db: &FontDb,
    run: u32,
    pixels_per_dip: f32,
    transform: u32,
    mode: u32,
    origin: (f32, f32),
) -> Option<Object> {
    // DWRITE_GLYPH_RUN: face, em size, count, indices, advances, offsets.
    let face_va = memory.read_u64(run)? as u32;
    let em = f32::from_bits(memory.read_u32(run + 8)?);
    let count = memory.read_u32(run + 12)? as usize;
    let (indices, advances, offsets) = (memory.read_u64(run + 16)? as u32, memory.read_u64(run + 24)? as u32, memory.read_u64(run + 32)? as u32);
    let Some(Object::Face(face, _)) = object(ctx, face_va) else { return None };
    let data = face_data(ctx, db, face);
    let m: [f32; 6] = if transform != 0 {
        let bytes = memory.read_bytes(transform, 24)?;
        std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4])))
    } else {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    };
    let ppd = if pixels_per_dip > 0.0 { pixels_per_dip } else { 1.0 };
    let scale = em * ppd / data.units_per_em as f32;
    let mut glyphs = Vec::with_capacity(count);
    let mut pen = 0.0f32;
    for i in 0..count.min(4096) {
        let glyph = memory.read_bytes(indices + i as u32 * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        let advance = if advances != 0 {
            f32::from_bits(memory.read_u32(advances + i as u32 * 4).unwrap_or(0))
        } else {
            data.glyph_metrics(glyph)[1] as f32 * em / data.units_per_em as f32
        };
        let (dx, dy) = if offsets != 0 {
            (f32::from_bits(memory.read_u32(offsets + i as u32 * 8).unwrap_or(0)), f32::from_bits(memory.read_u32(offsets + i as u32 * 8 + 4).unwrap_or(0)))
        } else {
            (0.0, 0.0)
        };
        // Position in DIPs, then pixels, then the transform.
        let (x, y) = ((origin.0 + pen + dx) * ppd, (origin.1 - dy) * ppd);
        let (tx, ty) = (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]);
        glyphs.push((glyph, tx, ty));
        pen += advance;
    }
    // Font units to pixels with the transform's 2×2 part (font y is up:
    // the y components are negated in `render`).
    let s = [scale * m[0], -scale * m[1], -scale * m[2], scale * m[3]];
    let rendered = fonts::render(&data, &glyphs, s);
    Some(Object::Analysis { rendered, aliased: mode == 1 })
}

/// A piece of a glyph's outline, in DIPs (y down).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Segment {
    Line((f32, f32)),
    /// A cubic Bézier: two control points and the end.
    Bezier((f32, f32), (f32, f32), (f32, f32)),
}

/// A closed figure: where it starts, and its segments.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Figure {
    pub start: (f32, f32),
    pub segments: Vec<Segment>,
}

/// TrueType contours (points in font units with an on-curve flag;
/// between two off-curve points an on-curve one is implied) as figures of
/// lines and cubic Béziers, placed by `at` (font units to DIPs).
pub(crate) fn outline_figures(contours: &[Vec<(f32, f32, bool)>], at: impl Fn(f32, f32) -> (f32, f32)) -> Vec<Figure> {
    let mid = |a: (f32, f32), b: (f32, f32)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    // A quadratic Bézier from `from` through control `c` to `end`, as a
    // cubic one.
    let cubic = |from: (f32, f32), c: (f32, f32), end: (f32, f32)| {
        let c1 = (from.0 + 2.0 / 3.0 * (c.0 - from.0), from.1 + 2.0 / 3.0 * (c.1 - from.1));
        let c2 = (end.0 + 2.0 / 3.0 * (c.0 - end.0), end.1 + 2.0 / 3.0 * (c.1 - end.1));
        Segment::Bezier(c1, c2, end)
    };
    let mut figures = Vec::new();
    for contour in contours.iter().filter(|c| !c.is_empty()) {
        let points: Vec<((f32, f32), bool)> = contour.iter().map(|&(x, y, on)| (at(x, y), on)).collect();
        let n = points.len();
        // Start on an on-curve point (implied, between the last and the
        // first, if every point is off the curve).
        let first = points.iter().position(|p| p.1);
        let (start, begin) = match first {
            Some(i) => (points[i].0, i + 1),
            None => (mid(points[n - 1].0, points[0].0), 0),
        };
        let mut segments = Vec::new();
        let mut current = start;
        let mut control: Option<(f32, f32)> = None;
        // Every point after the start, then back to the start.
        let rest = if first.is_some() { n - 1 } else { n };
        let walk = (0..rest).map(|k| points[(begin + k) % n]).chain(core::iter::once((start, true)));
        for (point, on) in walk {
            match (control, on) {
                (None, true) => {
                    if point != current {
                        segments.push(Segment::Line(point));
                    }
                    current = point;
                }
                (None, false) => control = Some(point),
                (Some(c), true) => {
                    segments.push(cubic(current, c, point));
                    current = point;
                    control = None;
                }
                (Some(c), false) => {
                    let end = mid(c, point);
                    segments.push(cubic(current, c, end));
                    current = end;
                    control = Some(point);
                }
            }
        }
        figures.push(Figure { start, segments });
    }
    figures
}

/// Hand figures to a program's ID2D1SimplifiedGeometrySink: SetFillMode,
/// then for each figure BeginFigure, runs of AddLines and AddBeziers, and
/// EndFigure (closed).
fn feed_sink(ctx: &ApiContext, memory: &mut dyn GuestMemory, sink: u32, figures: &[Figure]) {
    const SET_FILL_MODE: u32 = 3;
    const BEGIN_FIGURE: u32 = 5;
    const ADD_LINES: u32 = 6;
    const ADD_BEZIERS: u32 = 7;
    const END_FIGURE: u32 = 8;
    let table = memory.read_u64(sink).unwrap_or(0) as u32;
    if table == 0 {
        return;
    }
    let point = |p: (f32, f32)| p.0.to_bits() as u64 | (p.1.to_bits() as u64) << 32;
    let most = figures.iter().map(|f| f.segments.len()).max().unwrap_or(0) as u32;
    // Room for the longest run of Béziers (three points of 8 bytes each).
    let buffer = ctx.shared.borrow_mut().heap.alloc((most * 24).max(24)).unwrap_or(0);
    if buffer == 0 {
        return;
    }
    let call = |memory: &mut dyn GuestMemory, slot: u32, args: &[u64]| {
        let method = memory.read_u64(table + slot * 8).unwrap_or(0) as u32;
        if method != 0 {
            let mut with_this = vec![sink as u64];
            with_this.extend_from_slice(args);
            memory.call_guest_wide(method, &with_this);
        }
    };
    call(memory, SET_FILL_MODE, &[1]); // D2D1_FILL_MODE_WINDING
    for figure in figures {
        call(memory, BEGIN_FIGURE, &[point(figure.start), 0]); // FILLED
        let mut i = 0;
        while i < figure.segments.len() {
            let lines = matches!(figure.segments[i], Segment::Line(_));
            let mut bytes = Vec::new();
            let mut n = 0u64;
            while i < figure.segments.len() && matches!(figure.segments[i], Segment::Line(_)) == lines {
                match figure.segments[i] {
                    Segment::Line(p) => bytes.extend_from_slice(&point(p).to_le_bytes()),
                    Segment::Bezier(a, b, c) => {
                        for p in [a, b, c] {
                            bytes.extend_from_slice(&point(p).to_le_bytes());
                        }
                    }
                }
                n += 1;
                i += 1;
            }
            let _ = memory.write_bytes(buffer, &bytes);
            call(memory, if lines { ADD_LINES } else { ADD_BEZIERS }, &[buffer as u64, n]);
        }
        call(memory, END_FIGURE, &[1]); // D2D1_FIGURE_END_CLOSED
    }
    ctx.shared.borrow_mut().heap.free(buffer);
}

/// The size of a LOGFONTW.
const LOGFONTW_SIZE: u32 = 92;

/// The face that best matches the LOGFONTW at `at` (its face name, else
/// Arial, else any; its weight and italic).
fn face_for_logfont(memory: &mut dyn GuestMemory, at: u32) -> Option<usize> {
    let db = fonts::db();
    let name: Vec<u16> = memory.read_bytes(at + 28, 64).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    let name = String::from_utf16_lossy(&name);
    let weight = memory.read_u32(at + 16).unwrap_or(400);
    let italic = memory.read_bytes(at + 20, 1).and_then(|b| b.first().copied()).unwrap_or(0) != 0;
    let family = db.family_index(&name).or_else(|| db.family_index("Arial")).or(if db.families.is_empty() { None } else { Some(0) });
    family.and_then(|f| db.best_match(f, if weight == 0 { 400 } else { weight }, 5, if italic { 2 } else { 0 }))
}

/// Up to `length` code units of a program's IDWriteTextAnalysisSource
/// from `position` on: GetTextAtPosition (slot 3) as many times as it
/// takes, each giving a pointer to its text and how many units there are.
fn analysis_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, source: u32, position: u32, length: u32) -> Vec<u16> {
    const GET_TEXT_AT_POSITION: u32 = 3;
    let table = if source == 0 { 0 } else { memory.read_u64(source).unwrap_or(0) as u32 };
    let method = if table == 0 { 0 } else { memory.read_u64(table + GET_TEXT_AT_POSITION * 8).unwrap_or(0) as u32 };
    if method == 0 {
        return Vec::new();
    }
    let out = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    if out == 0 {
        return Vec::new();
    }
    let length = length.min(1 << 16);
    let mut text = Vec::new();
    while (text.len() as u32) < length {
        let at = position + text.len() as u32;
        let _ = memory.write_bytes(out, &[0; 16]);
        memory.call_guest_wide(method, &[source as u64, at as u64, out as u64, out as u64 + 8]);
        let (va, count) = (memory.read_u64(out).unwrap_or(0) as u32, memory.read_u32(out + 8).unwrap_or(0));
        let count = count.min(length - text.len() as u32);
        if va == 0 || count == 0 {
            break;
        }
        let units: Vec<u16> = memory.read_bytes(va, count as usize * 2).unwrap_or_default().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        if units.is_empty() {
            break;
        }
        text.extend(units);
    }
    ctx.shared.borrow_mut().heap.free(out);
    text
}

/// IDWriteFontFallback::MapCharacters over `text`: how many code units
/// from its start one font draws, and that font — the base family's face
/// when it has the first character, else the first of the families linked
/// to it (`fontlink`, as GDI links them) that has; None, for the run of
/// characters no font has. No base family (or one not found) is Segoe
/// UI's.
pub(crate) fn map_characters(
    db: &FontDb,
    data: &dyn Fn(usize) -> std::sync::Arc<fonts::FaceData>,
    family: &str,
    weight: u32,
    style: u32,
    stretch: u32,
    text: &[u16],
) -> (u32, Option<usize>) {
    let (weight, stretch) = (if weight == 0 { 400 } else { weight }, if stretch == 0 { 5 } else { stretch });
    let face_of = |name: &str| db.family_index(name).and_then(|f| db.best_match(f, weight, stretch, style));
    let base = face_of(family).or_else(|| face_of("Segoe UI"));
    // The faces to try, in order, with the family each stands for.
    let mut faces: Vec<(String, usize)> = Vec::new();
    if let Some(base) = base {
        let face = &db.faces[base];
        faces.push((face.family.clone(), base));
        for name in crate::win32::fontlink::links(&face.family, face.symbol) {
            if let Some(linked) = face_of(name).filter(|&f| db.faces[f].family.eq_ignore_ascii_case(name)) {
                faces.push((name.to_string(), linked));
            }
        }
    }
    let mut loaded: Vec<Option<std::sync::Arc<fonts::FaceData>>> = vec![None; faces.len()];
    let mut pick = |code: u32| -> Option<usize> {
        (0..faces.len()).find(|&k| {
            let d = loaded[k].get_or_insert_with(|| data(faces[k].1));
            crate::win32::fontlink::covers(&faces[k].0, d, code)
        })
    };
    let points = crate::win32::fontlink::code_points(text);
    let end = |i: usize| points.get(i + 1).map_or(text.len(), |p| p.0) as u32;
    let first = points[0].1;
    let chosen = if crate::win32::fontlink::invisible(first) { Some(0) } else { pick(first) };
    let mut mapped = end(0);
    for (i, &(_, code)) in points.iter().enumerate().skip(1) {
        let this = if crate::win32::fontlink::invisible(code) && chosen.is_some() { chosen } else { pick(code) };
        // A font's run goes on while it is the first to have each
        // character (the base's characters stay the base's); no font's
        // run while no font has them.
        if this != chosen {
            break;
        }
        mapped = end(i);
    }
    (mapped, chosen.and_then(|k| faces.get(k)).map(|f| f.1))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    let count = 10;
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    let db = fonts::db();
    if name == "DWriteCreateFactory" {
        // (type, iid, &factory)
        let factory = singleton(ctx, memory, Object::Factory);
        put_ptr(memory, p(2), factory);
        return ok(S_OK);
    }
    let rest = name.strip_prefix("DW_")?;
    let (kind_name, method) = rest.split_once('_')?;
    let this = p(0);
    let Some(object_here) = object(ctx, this) else {
        return ok(E_INVALIDARG);
    };
    if trace() {
        eprintln!("[dwrite] {kind_name}.{method}");
    }
    let kind = object_here.kind();
    match method {
        "QueryInterface" => {
            let iid = memory.read_bytes(p(1), 16).unwrap_or_default();
            let known = iid == guid_bytes("00000000-0000-0000-c000-000000000046")
                || interfaces(kind).iter().any(|g| iid == guid_bytes(g));
            if known {
                put_ptr(memory, p(2), this);
                return ok(S_OK);
            }
            if trace() {
                eprintln!("[dwrite] {kind_name}.QueryInterface: no {iid:02x?}");
            }
            put_ptr(memory, p(2), 0);
            return ok(E_NOINTERFACE);
        }
        "AddRef" | "Release" => {
            let mut shared = ctx.shared.borrow_mut();
            let refs = shared.dwrite.objects.get_mut(&this).map(|(_, r)| {
                if method == "AddRef" {
                    *r += 1;
                } else {
                    *r = r.saturating_sub(1);
                }
                *r
            });
            return ok(refs.unwrap_or(0).max(1) as u64);
        }
        _ => {}
    }
    match (object_here, method) {
        // ── Factory ──
        (Object::Factory, "GetSystemFontCollection") => {
            let collection = singleton(ctx, memory, Object::Collection);
            put_ptr(memory, p(1), collection);
            ok(S_OK)
        }
        (Object::Factory, "CreateFontFileReference") => {
            // (path, &time, &file): a file of the fonts folder.
            let path = String::from_utf16_lossy(&unicode::read_wstr(memory, p(1)));
            let name = path.rsplit(['\\', '/']).next().unwrap_or("").to_uppercase();
            match db.files.iter().position(|f| f.guest_name == name) {
                Some(file) => {
                    let object = new_object(ctx, memory, Object::File(file));
                    put_ptr(memory, p(3), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, p(3), 0);
                    ok(0x8898_500A) // DWRITE_E_FILENOTFOUND
                }
            }
        }
        (Object::Factory, "CreateFontFace") => {
            // (type, file count, files, index, simulations, &face)
            let first = memory.read_u64(p(3)).unwrap_or(0) as u32;
            let Some(Object::File(file)) = object(ctx, first) else { return ok(E_INVALIDARG) };
            match db.faces.iter().position(|f| f.file == file && f.index == p(4)) {
                Some(face) => {
                    let object = face_object(ctx, memory, face, p(5));
                    put_ptr(memory, p(6), object);
                    ok(S_OK)
                }
                None => ok(0x8898_5004), // DWRITE_E_FILEFORMAT
            }
        }
        (Object::Factory, "CreateRenderingParams" | "CreateMonitorRenderingParams") => {
            let out = if method == "CreateRenderingParams" { p(1) } else { p(2) };
            let params = new_object(ctx, memory, Object::Params { gamma: 1.8, contrast: 0.5, cleartype: 1.0, geometry: 1, mode: 5 });
            put_ptr(memory, out, params);
            ok(S_OK)
        }
        (Object::Factory, "CreateCustomRenderingParams") => {
            // (gamma, contrast, cleartype level: XMM1-3 or S0-2, geometry, mode, &params)
            let arm64 = memory.is_arm64();
            let (g_reg, c_reg, ct_reg) = if arm64 { (0, 1, 2) } else { (1, 2, 3) };
            let (geometry, mode, out) = if arm64 { (p(1), p(2), p(3)) } else { (p(4), p(5), p(6)) };
            let params = Object::Params {
                gamma: f32::from_bits(memory.xmm(g_reg) as u32),
                contrast: f32::from_bits(memory.xmm(c_reg) as u32),
                cleartype: f32::from_bits(memory.xmm(ct_reg) as u32),
                geometry,
                mode,
            };
            let object = new_object(ctx, memory, params);
            put_ptr(memory, out, object);
            ok(S_OK)
        }
        (Object::Factory, "RegisterFontFileLoader" | "UnregisterFontFileLoader" | "RegisterFontCollectionLoader" | "UnregisterFontCollectionLoader") => {
            ok(S_OK)
        }
        (Object::Factory, "GetGdiInterop") => {
            let interop = singleton(ctx, memory, Object::Interop);
            put_ptr(memory, p(1), interop);
            ok(S_OK)
        }
        (Object::Factory, "CreateGlyphRunAnalysis2") => {
            // (run, transform, rendering mode, measuring mode, grid fit
            // mode, antialias mode, origin x, origin y, &analysis): with
            // grayscale antialiasing the coverage is a 1x1 texture.
            let arm64 = memory.is_arm64();
            let origin = if arm64 {
                (f32::from_bits(memory.xmm(0) as u32), f32::from_bits(memory.xmm(1) as u32))
            } else {
                (f32_at(arg(7)), f32_at(arg(8)))
            };
            let out = if arm64 { p(7) } else { p(9) };
            match analyse(ctx, memory, db, p(1), 1.0, p(2), p(3), origin) {
                Some(Object::Analysis { rendered, aliased }) => {
                    let aliased = aliased || p(6) == 1;
                    let object = new_object(ctx, memory, Object::Analysis { rendered, aliased });
                    put_ptr(memory, out, object);
                    ok(S_OK)
                }
                _ => ok(E_INVALIDARG),
            }
        }
        (Object::Factory, "TranslateColorGlyphRun") => {
            // (x, y, run, description, measuring mode, transform, palette,
            // &enumerator): no font here has colour glyphs.
            let out = if memory.is_arm64() { p(6) } else { p(8) };
            put_ptr(memory, out, 0);
            ok(DWRITE_E_NOCOLOR)
        }
        (Object::Factory, "GetSystemFontFallback") => {
            let fallback = singleton(ctx, memory, Object::Fallback);
            put_ptr(memory, p(1), fallback);
            ok(S_OK)
        }
        // ── System font fallback ──
        (Object::Fallback, "MapCharacters") => {
            // (source, position, length, base collection, base family,
            // weight, style, stretch, &mapped length, &font, &scale)
            let family = if p(5) != 0 { String::from_utf16_lossy(&unicode::read_wstr(memory, p(5))) } else { String::new() };
            let text = analysis_text(ctx, memory, p(1), p(2), p(3));
            if text.is_empty() {
                put32(memory, p(9), 0);
                put_ptr(memory, p(10), 0);
                put32(memory, p(11), 1.0f32.to_bits());
                return ok(if p(3) == 0 { S_OK } else { E_INVALIDARG });
            }
            let (mapped, face) = map_characters(db, &|face| face_data(ctx, db, face), &family, p(6), p(7), p(8), &text);
            let font = face.map_or(0, |face| new_object(ctx, memory, Object::Font(face)));
            if trace() {
                eprintln!("[dwrite] MapCharacters {family:?} {:?}: {mapped} to {:?}", String::from_utf16_lossy(&text), face.map(|f| &db.faces[f].full_name));
            }
            put32(memory, p(9), mapped);
            put_ptr(memory, p(10), font);
            put32(memory, p(11), 1.0f32.to_bits());
            ok(S_OK)
        }
        (Object::Factory, "GetEudcFontCollection" | "CreateFontFallbackBuilder") => {
            put_ptr(memory, p(1), 0);
            ok(E_NOTIMPL)
        }
        (Object::Factory, "CreateGlyphRunAnalysis") => {
            // (run, pixels per dip: XMM2/S0, transform, rendering mode,
            // measuring mode, origin x, origin y, &analysis)
            let arm64 = memory.is_arm64();
            let ppd = f32::from_bits(memory.xmm(if arm64 { 0 } else { 2 }) as u32);
            let origin = if arm64 {
                (f32::from_bits(memory.xmm(1) as u32), f32::from_bits(memory.xmm(2) as u32))
            } else {
                (f32_at(arg(6)), f32_at(arg(7)))
            };
            let (transform, mode, out) = if arm64 { (p(2), p(3), p(5)) } else { (p(3), p(4), p(8)) };
            match analyse(ctx, memory, db, p(1), ppd, transform, mode, origin) {
                Some(analysis) => {
                    let object = new_object(ctx, memory, analysis);
                    put_ptr(memory, out, object);
                    ok(S_OK)
                }
                None => ok(E_INVALIDARG),
            }
        }
        // ── Font collection ──
        (Object::Collection, "GetFontFamilyCount") => ok(db.families.len() as u64),
        (Object::Collection, "GetFontFamily") => {
            if p(1) as usize >= db.families.len() {
                return ok(E_INVALIDARG);
            }
            let family = new_object(ctx, memory, Object::Family(p(1) as usize));
            put_ptr(memory, p(2), family);
            ok(S_OK)
        }
        (Object::Collection, "FindFamilyName") => {
            let name = String::from_utf16_lossy(&unicode::read_wstr(memory, p(1)));
            match db.family_index(&name) {
                Some(index) => {
                    put32(memory, p(2), index as u32);
                    put32(memory, p(3), 1);
                }
                None => {
                    put32(memory, p(2), u32::MAX);
                    put32(memory, p(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Collection, "GetFontFromFontFace") => match object(ctx, p(1)) {
            Some(Object::Face(face, _)) => {
                let font = new_object(ctx, memory, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            _ => ok(0x8898_5002), // DWRITE_E_NOFONT
        },
        // ── Families and lists ──
        (Object::Family(_) | Object::FontList(_), "GetFontCollection") => {
            let collection = singleton(ctx, memory, Object::Collection);
            put_ptr(memory, p(1), collection);
            ok(S_OK)
        }
        (Object::Family(family), "GetFontCount") => ok(db.families[family].faces.len() as u64),
        (Object::FontList(faces), "GetFontCount") => ok(faces.len() as u64),
        (Object::Family(family), "GetFont") => match db.families[family].faces.get(p(1) as usize) {
            Some(&face) => {
                let font = new_object(ctx, memory, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::FontList(faces), "GetFont") => match faces.get(p(1) as usize) {
            Some(&face) => {
                let font = new_object(ctx, memory, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::Family(family), "GetFamilyNames") => {
            let strings = new_object(ctx, memory, Object::Strings(vec![("en-us".into(), db.families[family].name.clone())]));
            put_ptr(memory, p(1), strings);
            ok(S_OK)
        }
        (Object::Family(family), "GetFirstMatchingFont") => match db.best_match(family, p(1), p(2), p(3)) {
            Some(face) => {
                let font = new_object(ctx, memory, Object::Font(face));
                put_ptr(memory, p(4), font);
                ok(S_OK)
            }
            None => ok(0x8898_5002),
        },
        (Object::Family(family), "GetMatchingFonts") => {
            let mut faces = db.families[family].faces.clone();
            let best = db.best_match(family, p(1), p(2), p(3));
            faces.sort_by_key(|&f| Some(f) != best);
            let list = new_object(ctx, memory, Object::FontList(faces));
            put_ptr(memory, p(4), list);
            ok(S_OK)
        }
        // ── Fonts ──
        (Object::Font(face), "GetFontFamily") => {
            let family = new_object(ctx, memory, Object::Family(family_of(db, face)));
            put_ptr(memory, p(1), family);
            ok(S_OK)
        }
        (Object::Font(face), "GetWeight") => ok(db.faces[face].weight as u64),
        (Object::Font(face), "GetStretch") => ok(db.faces[face].stretch as u64),
        (Object::Font(face), "GetStyle") => ok(db.faces[face].style as u64),
        (Object::Font(face) | Object::Face(face, _), "IsSymbolFont") => ok(u64::from(db.faces[face].symbol)),
        (Object::Font(face), "GetFaceNames") => {
            let strings = new_object(ctx, memory, Object::Strings(vec![("en-us".into(), db.faces[face].face_name.clone())]));
            put_ptr(memory, p(1), strings);
            ok(S_OK)
        }
        (Object::Font(face), "GetInformationalStrings") => {
            let info = &db.faces[face];
            let text = match p(1) {
                11 => Some(info.win_family.clone()),
                12 => Some(info.win_subfamily.clone()),
                13 => Some(info.family.clone()),
                14 => Some(info.face_name.clone()),
                16 => Some(info.full_name.clone()),
                17 => Some(info.postscript.clone()),
                _ => None,
            };
            match text {
                Some(text) => {
                    let strings = new_object(ctx, memory, Object::Strings(vec![("en-us".into(), text)]));
                    put_ptr(memory, p(2), strings);
                    put32(memory, p(3), 1);
                }
                None => {
                    put_ptr(memory, p(2), 0);
                    put32(memory, p(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Font(_), "GetSimulations") => ok(0),
        (Object::Font(face), "GetMetrics") | (Object::Face(face, _), "GetMetrics") => {
            let _ = memory.write_bytes(p(1), &font_metrics(&db.faces[face]));
            ok(S_OK)
        }
        (Object::Font(face), "GetMetrics1") => {
            let data = face_data(ctx, db, face);
            let _ = memory.write_bytes(p(1), &font_metrics1(&db.faces[face], data.table(b"head"), data.table(b"OS/2")));
            ok(S_OK)
        }
        (Object::Font(face), "GetPanose") => {
            // DWRITE_PANOSE: the OS/2 table's ten bytes.
            let data = face_data(ctx, db, face);
            let panose = data.table(b"OS/2").and_then(|t| t.get(32..42)).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; 10]);
            let _ = memory.write_bytes(p(1), &panose);
            ok(S_OK)
        }
        (Object::Font(face), "GetUnicodeRanges") => {
            // (max, ranges, &count): one range, the characters the font
            // maps (first to last).
            let data = face_data(ctx, db, face);
            let (first, last) = mapped_range(&data);
            put32(memory, p(3), 1);
            if p(1) < 1 {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            put32(memory, p(2), first);
            put32(memory, p(2) + 4, last);
            ok(S_OK)
        }
        (Object::Font(face), "IsMonospacedFont") => {
            // The post table's isFixedPitch.
            let data = face_data(ctx, db, face);
            let fixed = data.table(b"post").and_then(|t| t.get(12..16)).is_some_and(|b| b != [0, 0, 0, 0]);
            ok(u64::from(fixed))
        }
        (Object::Font(face), "HasCharacter") => {
            let data = face_data(ctx, db, face);
            put32(memory, p(2), u32::from(data.glyph_index(p(1)) != 0));
            ok(S_OK)
        }
        (Object::Font(face), "CreateFontFace") => {
            let object = face_object(ctx, memory, face, 0);
            put_ptr(memory, p(1), object);
            ok(S_OK)
        }
        // ── Localized strings ──
        (Object::Strings(list), "GetCount") => ok(list.len() as u64),
        (Object::Strings(list), "FindLocaleName") => {
            let wanted = String::from_utf16_lossy(&unicode::read_wstr(memory, p(1)));
            match list.iter().position(|(l, _)| l.eq_ignore_ascii_case(&wanted)) {
                Some(index) => {
                    put32(memory, p(2), index as u32);
                    put32(memory, p(3), 1);
                }
                None => {
                    put32(memory, p(2), u32::MAX);
                    put32(memory, p(3), 0);
                }
            }
            ok(S_OK)
        }
        (Object::Strings(list), "GetLocaleNameLength" | "GetStringLength") => match list.get(p(1) as usize) {
            Some((locale, text)) => {
                let length = if method == "GetLocaleNameLength" { wide(locale).len() } else { wide(text).len() };
                put32(memory, p(2), length as u32);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::Strings(list), "GetLocaleName" | "GetString") => match list.get(p(1) as usize) {
            Some((locale, text)) => {
                let units = if method == "GetLocaleName" { wide(locale) } else { wide(text) };
                if (p(3) as usize) <= units.len() {
                    if p(3) > 0 {
                        let _ = memory.write_bytes(p(2), &[0, 0]);
                    }
                    return ok(E_NOT_SUFFICIENT_BUFFER);
                }
                unicode::write_wide(memory, p(2), &units, true);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        // ── Font faces ──
        (Object::Face(face, _), "GetType") => ok(if db.files[db.faces[face].file].guest_name.ends_with(".TTC") { 2 } else { 1 }),
        (Object::Face(face, _), "GetFiles") => {
            put32(memory, p(1), 1);
            if p(2) != 0 {
                let file = new_object(ctx, memory, Object::File(db.faces[face].file));
                put_ptr(memory, p(2), file);
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "GetIndex") => ok(db.faces[face].index as u64),
        (Object::Face(_, simulations), "GetSimulations") => ok(simulations as u64),
        (Object::Face(face, _), "GetGlyphCount") => ok(face_data(ctx, db, face).glyph_count() as u64),
        (Object::Face(face, _), "GetDesignGlyphMetrics") | (Object::Face(face, _), "GetGdiCompatibleGlyphMetrics") => {
            // (indices, count, metrics) — after the size arguments for the
            // GDI-compatible form.
            let (indices, count, out) = if method == "GetDesignGlyphMetrics" {
                (p(1), p(2), p(3))
            } else if memory.is_arm64() {
                (p(3), p(4), p(5))
            } else {
                (p(5), p(6), p(7))
            };
            let data = face_data(ctx, db, face);
            let glyphs = memory.read_bytes(indices, count as usize * 2).unwrap_or_default();
            let mut bytes = Vec::with_capacity(count as usize * 28);
            for chunk in glyphs.chunks_exact(2) {
                let metrics = data.glyph_metrics(u16::from_le_bytes([chunk[0], chunk[1]]));
                for value in metrics {
                    bytes.extend_from_slice(&value.to_le_bytes());
                }
            }
            let _ = memory.write_bytes(out, &bytes);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphRunOutline") => {
            // (em size: XMM1/S0, indices, advances, offsets, count, sideways,
            // right to left, sink)
            let arm64 = memory.is_arm64();
            let em = f32::from_bits(memory.xmm(if arm64 { 0 } else { 1 }) as u32);
            let (indices, advances, offsets, count, rtl, sink) = if arm64 {
                (p(1), p(2), p(3), p(4).min(4096), p(6) != 0, p(7))
            } else {
                (p(2), p(3), p(4), p(5).min(4096), p(7) != 0, p(8))
            };
            if sink == 0 || indices == 0 {
                return ok(E_INVALIDARG);
            }
            let data = face_data(ctx, db, face);
            let scale = em / data.units_per_em as f32;
            let mut figures = Vec::new();
            let mut pen = 0.0f32;
            for i in 0..count {
                let glyph = memory.read_bytes(indices + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
                let advance = if advances != 0 {
                    f32::from_bits(memory.read_u32(advances + i * 4).unwrap_or(0))
                } else {
                    data.glyph_metrics(glyph)[1] as f32 * scale
                };
                let (dx, dy) = if offsets != 0 {
                    (f32::from_bits(memory.read_u32(offsets + i * 8).unwrap_or(0)), f32::from_bits(memory.read_u32(offsets + i * 8 + 4).unwrap_or(0)))
                } else {
                    (0.0, 0.0)
                };
                // Right to left, the pen goes left: each glyph is drawn
                // left of where the previous one began.
                let x = if rtl { -(pen + advance) - dx } else { pen + dx };
                figures.extend(outline_figures(&data.outline(glyph), |fx, fy| (x + fx * scale, -dy - fy * scale)));
                pen += advance;
            }
            feed_sink(ctx, memory, sink, &figures);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphIndices") => {
            let data = face_data(ctx, db, face);
            let codes = memory.read_bytes(p(1), p(2) as usize * 4).unwrap_or_default();
            let glyphs: Vec<u8> = codes
                .chunks_exact(4)
                .flat_map(|c| data.glyph_index(u32::from_le_bytes([c[0], c[1], c[2], c[3]])).to_le_bytes())
                .collect();
            let _ = memory.write_bytes(p(3), &glyphs);
            if trace() {
                let codes: Vec<u32> = codes.chunks_exact(4).take(12).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
                let out: Vec<u16> = glyphs.chunks_exact(2).take(12).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                eprintln!("[dwrite] face {face} ({}) GetGlyphIndices {} {codes:x?} -> {out:?}", db.faces[face].family, p(2));
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "TryGetFontTable") => {
            // (tag, &data, &size, &context, &exists): the tag's bytes in order.
            let tag = p(1).to_le_bytes();
            match font_table(ctx, memory, db, face, &tag) {
                Some((block, length)) => {
                    put_ptr(memory, p(2), block);
                    put32(memory, p(3), length);
                    put_ptr(memory, p(4), block);
                    put32(memory, p(5), 1);
                }
                None => {
                    put_ptr(memory, p(2), 0);
                    put32(memory, p(3), 0);
                    put_ptr(memory, p(4), 0);
                    put32(memory, p(5), 0);
                }
            }
            ok(S_OK)
        }
        // (context): the table stays, for the next TryGetFontTable (as the
        // font file Windows' pointer is into stays mapped).
        (Object::Face(..), "ReleaseFontTable") => ok(0),
        (Object::Face(..), "GetRecommendedRenderingMode") => {
            // (em size, pixels per dip, measuring mode, params, &mode)
            let out = if memory.is_arm64() { p(3) } else { p(5) };
            put32(memory, out, 5); // NATURAL_SYMMETRIC
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGdiCompatibleMetrics") => {
            let out = if memory.is_arm64() { p(2) } else { p(4) };
            let _ = memory.write_bytes(out, &font_metrics(&db.faces[face]));
            ok(S_OK)
        }
        // ── Files, the loader, streams ──
        (Object::File(file), "GetReferenceKey") => {
            // The key: the file's index.
            let key = ctx.shared.borrow_mut().heap.alloc(8).unwrap_or(0);
            let _ = memory.write_u32(key, file as u32);
            put_ptr(memory, p(1), key);
            put32(memory, p(2), 4);
            ok(S_OK)
        }
        (Object::File(_), "GetLoader") => {
            let loader = singleton(ctx, memory, Object::Loader);
            put_ptr(memory, p(1), loader);
            ok(S_OK)
        }
        (Object::File(file), "Analyze") => {
            let faces = db.faces.iter().filter(|f| f.file == file).count() as u32;
            let collection = db.files[file].guest_name.ends_with(".TTC");
            put32(memory, p(1), 1);
            put32(memory, p(2), if collection { 3 } else { 2 }); // TRUETYPE(_COLLECTION) file type
            put32(memory, p(3), if collection { 2 } else { 1 });
            put32(memory, p(4), faces);
            ok(S_OK)
        }
        (Object::Loader, _) if p(1) == 0 => ok(E_INVALIDARG),
        (Object::Loader, "CreateStreamFromKey") => {
            let file = memory.read_u32(p(1)).unwrap_or(0) as usize;
            let stream = new_object(ctx, memory, Object::Stream(file));
            put_ptr(memory, p(3), stream);
            ok(S_OK)
        }
        (Object::Loader, "GetFilePathLengthFromKey" | "GetFilePathFromKey") => {
            let file = memory.read_u32(p(1)).unwrap_or(0) as usize;
            let Some(info) = db.files.get(file) else { return ok(E_INVALIDARG) };
            let path = wide(&format!("C:\\WINDOWS\\FONTS\\{}", info.guest_name));
            if method == "GetFilePathLengthFromKey" {
                put32(memory, p(3), path.len() as u32);
                return ok(S_OK);
            }
            if (p(4) as usize) <= path.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            unicode::write_wide(memory, p(3), &path, true);
            ok(S_OK)
        }
        (Object::Loader, "GetLastWriteTimeFromKey") => {
            let _ = memory.write_u64(p(3), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        (Object::Stream(file), "ReadFileFragment") => {
            // (&start, offset, size, &context)
            let base = file_view(ctx, memory, db, file);
            let size = db.files.get(file).map(|f| f.size).unwrap_or(0);
            if base == 0 || arg(2).saturating_add(arg(3)) > size {
                return ok(E_FAIL);
            }
            put_ptr(memory, p(1), base + arg(2) as u32);
            put_ptr(memory, p(4), 0);
            ok(S_OK)
        }
        (Object::Stream(_), "ReleaseFileFragment") => ok(0),
        (Object::Stream(file), "GetFileSize") => {
            let _ = memory.write_u64(p(1), db.files.get(file).map(|f| f.size).unwrap_or(0));
            ok(S_OK)
        }
        (Object::Stream(_), "GetLastWriteTime") => {
            let _ = memory.write_u64(p(1), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        // ── Rendering parameters ──
        (Object::Params { gamma, contrast, cleartype, geometry, mode }, _) => {
            let float = |memory: &mut dyn GuestMemory, value: f32| {
                memory.set_xmm0(value.to_bits() as u64);
                Some(ApiOutcome::wide(0, count))
            };
            match method {
                "GetGamma" => float(memory, gamma),
                "GetEnhancedContrast" => float(memory, contrast),
                "GetClearTypeLevel" => float(memory, cleartype),
                "GetPixelGeometry" => ok(geometry as u64),
                _ => ok(mode as u64),
            }
        }
        // ── Glyph run analyses ──
        (Object::Analysis { rendered, aliased }, "GetAlphaTextureBounds") => {
            // Aliased runs have a 1×1 texture, the others a 3×1 one.
            let wanted = (p(1) == 0) == aliased;
            let rect = if wanted && !rendered.coverage.is_empty() {
                [rendered.left, rendered.top, rendered.right, rendered.bottom]
            } else {
                [0; 4]
            };
            let bytes: Vec<u8> = rect.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes(p(2), &bytes);
            ok(S_OK)
        }
        (Object::Analysis { rendered, aliased }, "CreateAlphaTexture") => {
            // (type, bounds, buffer, size)
            let bounds = memory.read_bytes(p(2), 16).unwrap_or_else(|| vec![0; 16]);
            let field = |i: usize| i32::from_le_bytes(bounds[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4]));
            let (left, top, right, bottom) = (field(0), field(1), field(2), field(3));
            let channels = if p(1) == 0 { 1 } else { 3 };
            let (w, h) = ((right - left).max(0) as usize, (bottom - top).max(0) as usize);
            if w * h * channels > p(4) as usize {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let wanted = (p(1) == 0) == aliased;
            let width = (rendered.right - rendered.left).max(0) as usize;
            let mut out = vec![0u8; w * h * channels];
            if wanted {
                for y in 0..h {
                    let sy = top + y as i32 - rendered.top;
                    if sy < 0 || sy >= rendered.bottom - rendered.top {
                        continue;
                    }
                    for x in 0..w {
                        let sx = left + x as i32 - rendered.left;
                        if sx < 0 || sx as usize >= width {
                            continue;
                        }
                        let mut value = rendered.coverage[sy as usize * width + sx as usize];
                        if aliased {
                            value = if value >= 128 { 255 } else { 0 };
                        }
                        for c in 0..channels {
                            out[(y * w + x) * channels + c] = value;
                        }
                    }
                }
            }
            let _ = memory.write_bytes(p(3), &out);
            ok(S_OK)
        }
        (Object::Analysis { .. }, "GetAlphaBlendParams") => {
            for (index, value) in [(2usize, 1.8f32), (3, 0.5), (4, 1.0)] {
                put32(memory, p(index), value.to_bits());
            }
            ok(S_OK)
        }
        // ── GDI interop ──
        (Object::Interop, "CreateFontFromLOGFONT") => match face_for_logfont(memory, p(1)) {
            Some(face) => {
                let font = new_object(ctx, memory, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(0x8898_5002),
        },
        // (hdc, &face): the face of the font selected into the DC (Qt 6
        // draws its text through it; without it, no text showed).
        (Object::Interop, "CreateFontFaceFromHdc") => {
            let font = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName("GetCurrentObject".into()), &[p(1), 6], 0).map_or(0, |o| o.value);
            let block = ctx.shared.borrow_mut().heap.alloc(LOGFONTW_SIZE).unwrap_or(0);
            let got = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &crate::kernel::pe::ImportName::ByName("GetObjectW".into()), &[font, LOGFONTW_SIZE, block], 0).map_or(0, |o| o.value);
            let face = if got == 0 { None } else { face_for_logfont(memory, block) };
            ctx.shared.borrow_mut().heap.free(block);
            match face {
                Some(face) => {
                    let object = face_object(ctx, memory, face, 0);
                    put_ptr(memory, p(2), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, p(2), 0);
                    ok(E_FAIL)
                }
            }
        }
        (Object::Interop, "ConvertFontToLOGFONT") => match object(ctx, p(1)) {
            Some(Object::Font(face)) => {
                let family = db.families[family_of(db, face)].name.clone();
                logfont(memory, p(2), &db.faces[face], &family);
                put32(memory, p(3), 1);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        (Object::Interop, "ConvertFontFaceToLOGFONT") => match object(ctx, p(1)) {
            Some(Object::Face(face, _)) => {
                let family = db.families[family_of(db, face)].name.clone();
                logfont(memory, p(2), &db.faces[face], &family);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        (_, method) => {
            if trace() || crate::win32::stub_missing() {
                eprintln!("[dwrite] {kind_name}.{method} is not implemented");
            }
            if matches!(method, "CreateCustomFontCollection" | "CreateTextAnalyzer" | "CreateTextFormat" | "CreateTextLayout") {
                put_ptr(memory, p(match method { "CreateCustomFontCollection" => 3, "CreateTextAnalyzer" => 1, _ => 2 }), 0);
            }
            ok(E_NOTIMPL)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_faces_file_is_read_and_parsed_without_the_lock_once() {
        // Firefox's threads waited ~300 ms for its lock behind
        // TryGetFontTable reading and parsing a font file (#110).
        let db = FontDb::caption_only();
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let (_hold, _scope) = crate::win32::slow::testing::enter(&ctx, "DW_Face_TryGetFontTable");
        let (head, length) = font_table(&ctx, &mut memory, &db, 0, b"head").expect("a head table");
        assert_eq!(crate::win32::slow::take_released(), [true], "read and parsed without the lock");
        assert!(crate::kernel::lock::holding());
        assert_eq!(memory.read_bytes(head, length as usize).unwrap(), db.face_data(0).table(b"head").unwrap());
        // Parsed once, for every process: the next table needs no work.
        let (cmap, _) = font_table(&ctx, &mut memory, &db, 0, b"cmap").expect("a cmap table");
        assert_ne!(cmap, head);
        assert!(crate::win32::slow::take_released().is_empty());
        // With the process's state in use, the work keeps the lock.
        let other = FontDb::caption_only();
        let shared = ctx.shared.borrow();
        let data = face_data(&ctx, &other, 0);
        drop(shared);
        assert!(data.table(b"head").is_some());
        assert!(crate::win32::slow::take_released().is_empty());
    }

    #[test]
    fn a_font_table_is_copied_once_and_handed_out_again() {
        // A glyf or CFF table can be megabytes; Windows hands out a
        // pointer into the font file, valid until ReleaseFontTable (#110).
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let db = fonts::db();
        let face = db.files.iter().position(|f| f.embedded.is_some()).and_then(|file| db.faces.iter().position(|f| f.file == file)).expect("the caption font");
        let object = face_object(&ctx, &mut memory, face, 0) as u64;
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
        let get = |memory: &mut crate::win32::nt6::testing::Sparse, tag: &[u8; 4]| {
            // (tag, &data, &size, &context, &exists)
            assert_eq!(call(memory, "DW_Face_TryGetFontTable", &[object, u32::from_le_bytes(*tag) as u64, 0x100, 0x108, 0x110, 0x118]), S_OK);
            let (data, size, context, exists) = (memory.read_u64(0x100).unwrap() as u32, memory.read_u32(0x108).unwrap(), memory.read_u64(0x110).unwrap() as u32, memory.read_u32(0x118).unwrap());
            (data, size, context, exists)
        };
        let (data, size, context, exists) = get(&mut memory, b"head");
        assert_eq!((exists, context), (1, data));
        let table = db.face_data(face).table(b"head").unwrap().to_vec();
        assert_eq!(memory.read_bytes(data, size as usize).unwrap(), table);
        let copies = ctx.shared.borrow().dwrite.tables.len();
        // Released, then asked for again: the same copy, nothing new.
        assert_eq!(call(&mut memory, "DW_Face_ReleaseFontTable", &[object, context as u64]), 0);
        assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
        assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
        assert_eq!(ctx.shared.borrow().dwrite.tables.len(), copies);
        assert_eq!(memory.read_bytes(data, size as usize).unwrap(), table);
        // A table the face has not: none, and nothing copied.
        assert_eq!(get(&mut memory, b"zzzz"), (0, 0, 0, 0));
        assert_eq!(ctx.shared.borrow().dwrite.tables.len(), copies);
    }

    #[test]
    fn font_metrics1_extend_the_metrics_with_the_box_and_scripts() {
        let Some(face) = fonts::db().faces.first() else { return };
        let mut head = vec![0u8; 54];
        head[36..44].copy_from_slice(&[0xFF, 0x9C, 0xFF, 0x38, 0x03, 0xE8, 0x04, 0x00]); // -100, -200, 1000, 1024
        let mut os2 = vec![0u8; 64];
        os2[10..12].copy_from_slice(&650u16.to_be_bytes()); // subscript x size
        os2[62..64].copy_from_slice(&0x80u16.to_be_bytes());
        let bytes = font_metrics1(face, Some(&head), Some(&os2));
        assert_eq!(bytes.len(), 48);
        let i16_at = |at: usize| i16::from_le_bytes([bytes[at], bytes[at + 1]]);
        assert_eq!([i16_at(20), i16_at(22), i16_at(24), i16_at(26)], [-100, 1024, 1000, -200]);
        assert_eq!(i16_at(32), 650, "the subscript's x size after its position");
        assert_eq!(&bytes[44..], &[1, 0, 0, 0]);
    }

    #[test]
    fn a_logfont_finds_the_face_of_its_family() {
        // CreateFontFaceFromHdc and CreateFontFromLOGFONT pick faces so.
        let db = fonts::db();
        // A family known by its own name (some names stand for others).
        let Some(family) = db.families.iter().enumerate().find(|(i, f)| db.family_index(&f.name) == Some(*i)).map(|(_, f)| f) else {
            return; // no fonts on this machine
        };
        let mut memory = crate::win32::nt6::testing::x64().1;
        let name: Vec<u8> = family.name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = memory.write_u32(0x1000 + 16, 400);
        let _ = memory.write_bytes(0x1000 + 28, &name);
        let face = face_for_logfont(&mut memory, 0x1000).expect("a face");
        assert_eq!(db.families[family_of(db, face)].name, family.name);
    }

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    #[test]
    fn straight_contours_become_closed_figures_of_lines() {
        // A square in font units, y up; DIPs have y down.
        let square = vec![(0.0, 0.0, true), (10.0, 0.0, true), (10.0, 10.0, true), (0.0, 10.0, true)];
        let figures = outline_figures(&[square], |x, y| (x, -y));
        assert_eq!(figures.len(), 1);
        assert_eq!(figures[0].start, (0.0, 0.0));
        assert_eq!(
            figures[0].segments,
            [Segment::Line((10.0, 0.0)), Segment::Line((10.0, -10.0)), Segment::Line((0.0, -10.0)), Segment::Line((0.0, 0.0))]
        );
    }

    #[test]
    fn curves_become_cubic_beziers() {
        // A quadratic curve through an off-curve point: the cubic one's
        // controls are two thirds of the way to it from each end.
        let arch = vec![(0.0, 0.0, true), (15.0, 30.0, false), (30.0, 0.0, true)];
        let figures = outline_figures(&[arch], |x, y| (x, y));
        let Segment::Bezier(c1, c2, end) = figures[0].segments[0] else { panic!("{:?}", figures[0].segments) };
        assert!(close(c1, (10.0, 20.0)) && close(c2, (20.0, 20.0)) && close(end, (30.0, 0.0)));
        assert_eq!(figures[0].segments[1], Segment::Line((0.0, 0.0)), "closed back to the start");
    }

    #[test]
    fn an_on_curve_point_is_implied_between_two_off_curve_ones() {
        // Every point off the curve (a TrueType circle can be so): the
        // figure starts between the last and the first, and each curve
        // ends half way between two controls.
        let diamond = vec![(10.0, 0.0, false), (20.0, 10.0, false), (10.0, 20.0, false), (0.0, 10.0, false)];
        let figures = outline_figures(&[diamond], |x, y| (x, y));
        let figure = &figures[0];
        assert!(close(figure.start, (5.0, 5.0)));
        let ends: Vec<(f32, f32)> = figure
            .segments
            .iter()
            .map(|s| match s {
                Segment::Bezier(_, _, end) => *end,
                Segment::Line(p) => panic!("a line to {p:?}"),
            })
            .collect();
        assert_eq!(ends.len(), 4, "{ends:?}");
        for (end, want) in ends.iter().zip([(15.0, 5.0), (15.0, 15.0), (5.0, 15.0), (5.0, 5.0)]) {
            assert!(close(*end, want), "{ends:?}");
        }
    }

    /// Memory that notes the program code called (a geometry sink's
    /// methods), with the points they were given.
    struct Sink {
        memory: crate::win32::nt6::testing::Sparse,
        calls: Vec<(u32, Vec<u64>, Vec<u8>)>,
    }

    impl GuestMemory for Sink {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            // AddLines and AddBeziers: their points, 8 bytes each.
            let points = match func {
                6 => self.memory.read_bytes(args[1] as u32, args[2] as usize * 8).unwrap_or_default(),
                7 => self.memory.read_bytes(args[1] as u32, args[2] as usize * 24).unwrap_or_default(),
                _ => Vec::new(),
            };
            self.calls.push((func, args.to_vec(), points));
            Some(0)
        }
    }

    #[test]
    fn a_geometry_sink_hears_each_figure_with_runs_of_lines_and_beziers() {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let mut sink = Sink { memory, calls: Vec::new() };
        // The sink object at 0x5000; its methods "at" their slot numbers.
        let (object, table) = (0x5000u32, 0x6000u32);
        let _ = sink.write_bytes(object, &(table as u64).to_le_bytes());
        for slot in 0..10u32 {
            let _ = sink.write_bytes(table + slot * 8, &(slot as u64).to_le_bytes());
        }
        let figure = Figure {
            start: (1.0, 2.0),
            segments: vec![Segment::Line((3.0, 4.0)), Segment::Line((5.0, 6.0)), Segment::Bezier((7.0, 8.0), (9.0, 10.0), (1.0, 2.0))],
        };
        feed_sink(&ctx, &mut sink, object, &[figure]);
        let slots: Vec<u32> = sink.calls.iter().map(|c| c.0).collect();
        // SetFillMode, BeginFigure, AddLines (two), AddBeziers (one), EndFigure.
        assert_eq!(slots, [3, 5, 6, 7, 8]);
        assert!(sink.calls.iter().all(|c| c.1[0] == object as u64), "each called on the sink");
        let point = |x: f32, y: f32| x.to_bits() as u64 | (y.to_bits() as u64) << 32;
        assert_eq!(sink.calls[1].1[1], point(1.0, 2.0), "the start point, packed in one argument");
        assert_eq!(sink.calls[2].1[2], 2);
        let lines: Vec<u8> = [point(3.0, 4.0), point(5.0, 6.0)].iter().flat_map(|p| p.to_le_bytes()).collect();
        assert_eq!(sink.calls[2].2, lines);
        assert_eq!(sink.calls[3].1[2], 1);
        assert_eq!(sink.calls[4].1[1], 1, "closed");
    }

    #[test]
    fn the_factory_is_also_an_idwritefactory2() {
        // Qt 6 asks for it before drawing each glyph, and warns (into a
        // program's own log: Notepad Next's) when it is missing.
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let call = |memory: &mut crate::win32::nt6::testing::Sparse, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
        assert_eq!(call(&mut memory, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = memory.read_u64(0x100).unwrap();
        let _ = memory.write_bytes(0x200, &guid_bytes("0439fc60-ca44-4994-8dee-3a9af7b732ec"));
        assert_eq!(call(&mut memory, "DW_Factory_QueryInterface", &[factory, 0x200, 0x300]), S_OK);
        assert_eq!(memory.read_u64(0x300), Some(factory));
        // Its methods where IDWriteFactory2's are: after IUnknown's 3,
        // IDWriteFactory's 21 and IDWriteFactory1's 2.
        let slot = |name: &str| 3 + methods(Kind::Factory).iter().position(|m| *m == name).unwrap();
        assert_eq!(slot("CreateGlyphRunAnalysis"), 23);
        assert_eq!(slot("TranslateColorGlyphRun"), 28);
        assert_eq!(slot("CreateGlyphRunAnalysis2"), 30);
        // No colour glyphs.
        assert_eq!(call(&mut memory, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x400, 0, 0, 0, 0, 0x500]), DWRITE_E_NOCOLOR);
    }

    /// OTW's committed set of fonts.
    fn committed_fonts() -> FontDb {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fonts");
        assert!(dir.join("LICENSES").join("FONTS.TXT").is_file(), "no fonts in {}", dir.display());
        FontDb::load(&[dir])
    }

    /// MapCharacters over the whole text: each run and its font's family.
    fn runs(db: &FontDb, family: &str, text: &str) -> Vec<(String, Option<String>)> {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut at = 0;
        let mut out = Vec::new();
        while at < units.len() {
            let (mapped, face) = map_characters(db, &|f| db.face_data(f), family, 400, 0, 5, &units[at..]);
            assert!(mapped > 0, "progress at {at}");
            out.push((String::from_utf16_lossy(&units[at..at + mapped as usize]), face.map(|f| db.faces[f].family.clone())));
            at += mapped as usize;
        }
        out
    }

    #[test]
    fn system_font_fallback_maps_each_run_to_the_first_font_that_has_it() {
        // The same chain as GDI's SystemLink (#107).
        let db = committed_fonts();
        let some = |s: &str| Some(s.to_string());
        assert_eq!(
            runs(&db, "Segoe UI", "Hi 中文 한국어 😀"),
            [
                ("Hi ".into(), some("Selawik")),
                ("中文".into(), some("Droid Sans Fallback")),
                (" ".into(), some("Selawik")),
                ("한국어".into(), some("NanumGothic")),
                (" ".into(), some("Selawik")),
                ("😀".into(), some("Noto Emoji")),
            ]
        );
        // A CJK family: Latin from Liberation Sans; a run no font has.
        assert_eq!(runs(&db, "MS Gothic", "日本ab")[1], ("ab".into(), some("Liberation Sans")));
        assert_eq!(runs(&db, "Segoe UI", "\u{E123}\u{E124}a"), [("\u{E123}\u{E124}".into(), None), ("a".into(), some("Selawik"))]);
        // No family named, or one not there: Segoe UI's chain.
        assert_eq!(runs(&db, "", "a中"), [("a".into(), some("Selawik")), ("中".into(), some("Droid Sans Fallback"))]);
        assert_eq!(runs(&db, "No Such Font", "中")[0].1, some("Droid Sans Fallback"));
        // A variation selector stays with the character before it.
        assert_eq!(runs(&db, "Segoe UI", "中\u{FE0F}a").len(), 2);
    }

    /// Memory with a program's IDWriteTextAnalysisSource: GetTextAtPosition
    /// gives its text in chunks of at most `chunk` units.
    struct Source {
        memory: crate::win32::nt6::testing::Sparse,
        text: u32,
        length: u32,
        chunk: u32,
        calls: u32,
    }

    impl GuestMemory for Source {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.memory.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.memory.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.memory.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
            // GetTextAtPosition(this, position, &text, &length).
            assert_eq!(func, 0x7003);
            self.calls += 1;
            let position = args[1] as u32;
            let (va, count) = if position < self.length { (self.text + position * 2, (self.length - position).min(self.chunk)) } else { (0, 0) };
            let _ = self.memory.write_bytes(args[2] as u32, &(va as u64).to_le_bytes());
            let _ = self.memory.write_u32(args[3] as u32, count);
            Some(0)
        }
    }

    #[test]
    fn map_characters_reads_the_programs_text_source_and_answers_a_font() {
        let (ctx, memory) = crate::win32::nt6::testing::x64();
        let mut source = Source { memory, text: 0x8000, length: 5, chunk: 2, calls: 0 };
        // The source object at 0x6000, its vtable at 0x7000: slot 3 is
        // GetTextAtPosition ("at" 0x7003).
        let _ = source.write_bytes(0x6000, &0x7000u64.to_le_bytes());
        let _ = source.write_bytes(0x7000 + 3 * 8, &0x7003u64.to_le_bytes());
        let text: Vec<u8> = "ab中cd".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = source.write_bytes(0x8000, &text);
        // From position 1, four units: two calls of two units each.
        assert_eq!(analysis_text(&ctx, &mut source, 0x6000, 1, 4), "b中cd".encode_utf16().collect::<Vec<_>>());
        assert_eq!(source.calls, 2);
        assert_eq!(analysis_text(&ctx, &mut source, 0x6000, 3, 10), "cd".encode_utf16().collect::<Vec<_>>());
        // The factory's system font fallback, an IDWriteFontFallback.
        let call = |memory: &mut Source, name: &str, args: &[u64]| super::call(&ctx, memory, name, args).and_then(|o| o.wide).unwrap();
        assert_eq!(call(&mut source, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = source.read_u64(0x100).unwrap();
        assert_eq!(call(&mut source, "DW_Factory_GetSystemFontFallback", &[factory, 0x108]), S_OK);
        let fallback = source.read_u64(0x108).unwrap();
        assert_ne!(fallback, 0);
        let _ = source.write_bytes(0x200, &guid_bytes("efa008f9-f7a1-48bf-b05c-f224713cc0ff"));
        assert_eq!(call(&mut source, "DW_Fallback_QueryInterface", &[fallback, 0x200, 0x300]), S_OK);
        assert_eq!(arg_count("DW_Fallback_MapCharacters"), Some(12));
        // MapCharacters(source, 0, 5, collection, family, weight, style,
        // stretch, &length, &font, &scale): a run, and the scale 1.
        let family: Vec<u8> = "Segoe UI\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = source.write_bytes(0x400, &family);
        assert_eq!(call(&mut source, "DW_Fallback_MapCharacters", &[fallback, 0x6000, 0, 5, 0, 0x400, 400, 0, 5, 0x500, 0x508, 0x510]), S_OK);
        let mapped = source.read_u32(0x500).unwrap();
        assert!((1..=5).contains(&mapped), "{mapped}");
        assert_eq!(source.read_u32(0x510), Some(1.0f32.to_bits()));
        // Nothing to map: no font.
        assert_eq!(call(&mut source, "DW_Fallback_MapCharacters", &[fallback, 0x6000, 9, 0, 0, 0x400, 400, 0, 5, 0x500, 0x508, 0x510]), S_OK);
        assert_eq!((source.read_u32(0x500), source.read_u64(0x508)), (Some(0), Some(0)));
    }

    #[test]
    fn arm64_custom_rendering_params_reads_s0_through_s2_and_x1_through_x3() {
        struct Arm64Mem {
            inner: crate::win32::nt6::testing::Sparse,
            s: [f32; 4],
            out_s0: u64,
        }
        impl GuestMemory for Arm64Mem {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.inner.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.inner.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.inner.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 { 8 }
            fn is_arm64(&self) -> bool { true }
            fn xmm(&mut self, index: usize) -> u64 {
                self.s.get(index).copied().unwrap_or(0.0).to_bits() as u64
            }
            fn set_xmm0(&mut self, bits: u64) {
                self.out_s0 = bits;
            }
        }

        let (ctx, inner) = crate::win32::nt6::testing::x64();
        let mut m = Arm64Mem { inner, s: [2.2, 0.75, 0.5, 0.0], out_s0: 0 };
        assert_eq!(super::call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]).unwrap().wide, Some(S_OK));
        let factory = m.read_u64(0x100).unwrap();
        // (this=X0, gamma=S0, contrast=S1, cleartype=S2, geometry=X1(2), mode=X2(4), &params=X3(0x200))
        assert_eq!(
            super::call(&ctx, &mut m, "DW_Factory_CreateCustomRenderingParams", &[factory, 2, 4, 0x200]).unwrap().wide,
            Some(S_OK)
        );
        let params = m.read_u64(0x200).unwrap();
        super::call(&ctx, &mut m, "DW_Params_GetGamma", &[params]).unwrap();
        assert_eq!(f32::from_bits(m.out_s0 as u32), 2.2);
        super::call(&ctx, &mut m, "DW_Params_GetClearTypeLevel", &[params]).unwrap();
        assert_eq!(f32::from_bits(m.out_s0 as u32), 0.5);
        assert_eq!(super::call(&ctx, &mut m, "DW_Params_GetPixelGeometry", &[params]).unwrap().wide, Some(2));
        assert_eq!(super::call(&ctx, &mut m, "DW_Params_GetRenderingMode", &[params]).unwrap().wide, Some(4));
    }
}
