//! DirectWrite (`DWrite.dll`): the font and glyph rendering API current
//! Windows programs draw text with, over the host's TrueType fonts
//! (`win32::fonts`). Served: the factory, the system font collection with
//! its families, fonts and localized names, font faces (metrics, glyph
//! lookup, font tables), font files with the local loader and streams,
//! rendering parameters, glyph-run analyses that draw glyphs into alpha
//! textures, glyph outlines, and GDI interop for LOGFONTs. Of the
//! interfaces added after Windows 7, IDWriteFactory2's glyph-run analysis,
//! its colour glyph runs (COLR layers coloured from CPAL palettes,
//! `colr`), and its system font fallback (IDWriteFontFallback: the fonts
//! a character the asked-for family lacks comes from, as GDI links them,
//! `fontlink`); font faces up to IDWriteFontFace5, with their font
//! resources and face references; the text analyzer (IDWriteTextAnalyzer
//! and IDWriteTextAnalyzer1: scripts, bidi levels, line breakpoints,
//! simple shaping and placements, `analyzer`) and number substitutions.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

pub(crate) mod analyzer;
pub mod bidi;
mod brackets;

use crate::win32::{
    colr,
    fonts::{self, FontDb},
    ttfont::{outline_figures, Figure, Segment},
    unicode, ApiContext, ApiOutcome, GuestMemory,
};

const S_OK: u64 = 0;
const E_NOTIMPL: u64 = 0x8000_4001;
const E_NOINTERFACE: u64 = 0x8000_4002;

/// DirectWrite in the DLL registry (#401): a 32-bit program's calls run
/// the 64-bit code, each method popping its own stack slots (#207).
pub struct DirectWrite;

/// What `leaves` registers.
pub static DLL: DirectWrite = DirectWrite;

fn is_dwrite(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("dwrite.dll")
}

impl crate::win32::dlls::Dll for DirectWrite {
    fn name(&self) -> &'static str {
        "dwrite"
    }

    fn order(&self) -> u8 {
        10
    }

    fn wide32_arg_count(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        is_dwrite(dll).then(|| name.as_str().and_then(arg_count32))
    }

    fn wide32_call(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u32]) -> crate::win32::dlls::Answer<ApiOutcome> {
        let text = name.as_str().filter(|_| is_dwrite(dll))?;
        Some(call(ctx, memory, text, &widen32(text, args)))
    }

    fn arg_count64(&self, dll: &str, name: &crate::kernel::pe::ImportName) -> crate::win32::dlls::Answer<usize> {
        is_dwrite(dll).then(|| name.as_str().and_then(arg_count))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &crate::kernel::pe::ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_dwrite(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }

    // Its FLOAT getters' code for 32-bit processes.
    fn native32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<crate::kernel::syscall::Native> {
        is_dwrite(dll).then(|| native32(name))
    }

    fn entry_points(&self, entries: &mut Vec<(String, String)>) {
        entries.extend(entry_names().into_iter().map(|name| ("DWrite.dll".to_owned(), name)));
    }
}
const E_INVALIDARG: u64 = 0x8007_0057;
const E_FAIL: u64 = 0x8000_4005;
const E_NOT_SUFFICIENT_BUFFER: u64 = 0x8007_007A;
const DWRITE_E_FILEFORMAT: u64 = 0x8898_5000;
const DWRITE_E_NOFONT: u64 = 0x8898_5002;
const DWRITE_E_FILENOTFOUND: u64 = 0x8898_5003;
const DWRITE_E_ALREADYREGISTERED: u64 = 0x8898_5006;
const DWRITE_E_NOCOLOR: u64 = 0x8898_500C;
const E_NOT_VALID_STATE: u64 = 0x8007_139F;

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
    Resource,
    Reference,
    ColorRuns,
    Analyzer,
    NumberSubstitution,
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
            // IDWriteFontFace1 (Firefox asks every face for it, #358). Its
            // GetMetrics, GetGdiCompatibleMetrics and
            // GetRecommendedRenderingMode are new slots, not the base
            // interface's: named with the interface's number here.
            "GetMetrics1",
            "GetGdiCompatibleMetrics1",
            "GetCaretMetrics",
            "GetUnicodeRanges",
            "IsMonospacedFont",
            "GetDesignGlyphAdvances",
            "GetGdiCompatibleGlyphAdvances",
            "GetKerningPairAdjustments",
            "HasKerningPairs",
            "GetRecommendedRenderingMode1",
            "GetVerticalGlyphVariants",
            "HasVerticalGlyphVariants",
            // IDWriteFontFace2
            "IsColorFont",
            "GetColorPaletteCount",
            "GetPaletteEntryCount",
            "GetPaletteEntries",
            "GetRecommendedRenderingMode2",
            // IDWriteFontFace3
            "GetFontFaceReference",
            "GetPanose",
            "GetWeight",
            "GetStretch",
            "GetStyle",
            "GetFamilyNames",
            "GetFaceNames",
            "GetInformationalStrings",
            "HasCharacter",
            "GetRecommendedRenderingMode3",
            "IsCharacterLocal",
            "IsGlyphLocal",
            "AreCharactersLocal",
            "AreGlyphsLocal",
            // IDWriteFontFace4. Its two GetGlyphImageFormats are overloads
            // of one class: MSVC puts the later-declared one (no
            // arguments) first, as Wine's dwrite_3.idl has them.
            "GetGlyphImageFormats",
            "GetGlyphImageFormatsOfGlyph",
            "GetGlyphImageData",
            "ReleaseGlyphImageData",
            // IDWriteFontFace5 (Firefox's font variations, #358)
            "GetFontAxisValueCount",
            "GetFontAxisValues",
            "HasVariations",
            "GetFontResource",
            "Equals",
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
        // IDWriteFontResource (#369)
        Kind::Resource => &[
            "GetFontFile",
            "GetFontFaceIndex",
            "GetFontAxisCount",
            "GetDefaultFontAxisValues",
            "GetFontAxisRanges",
            "GetFontAxisAttributes",
            "GetAxisNames",
            "GetAxisValueNameCount",
            "GetAxisValueNames",
            "HasVariations",
            "CreateFontFace",
            "CreateFontFaceReference",
        ],
        // IDWriteFontFaceReference and IDWriteFontFaceReference1, whose
        // CreateFontFace (of an IDWriteFontFace5) is a new slot.
        Kind::Reference => &[
            "CreateFontFace",
            "CreateFontFaceWithSimulations",
            "Equals",
            "GetFontFaceIndex",
            "GetSimulations",
            "GetFontFile",
            "GetLocalFileSize",
            "GetFileSize",
            "GetFileTime",
            "GetLocality",
            "EnqueueFontDownloadRequest",
            "EnqueueCharacterDownloadRequest",
            "EnqueueGlyphDownloadRequest",
            "EnqueueFileFragmentDownloadRequest",
            "CreateFontFace1",
            "GetFontAxisValueCount",
            "GetFontAxisValues",
        ],
        // IDWriteColorGlyphRunEnumerator and ...Enumerator1, whose
        // GetCurrentRun (of a DWRITE_COLOR_GLYPH_RUN1) is a new slot.
        Kind::ColorRuns => &["MoveNext", "GetCurrentRun", "GetCurrentRun1"],
        // IDWriteTextAnalyzer and IDWriteTextAnalyzer1 (#439)
        Kind::Analyzer => &[
            "AnalyzeScript",
            "AnalyzeBidi",
            "AnalyzeNumberSubstitution",
            "AnalyzeLineBreakpoints",
            "GetGlyphs",
            "GetGlyphPlacements",
            "GetGdiCompatibleGlyphPlacements",
            "ApplyCharacterSpacing",
            "GetBaseline",
            "AnalyzeVerticalGlyphOrientation",
            "GetGlyphOrientationTransform",
            "GetScriptProperties",
            "GetTextComplexity",
            "GetJustificationOpportunities",
            "JustifyGlyphAdvances",
            "GetJustifiedGlyphs",
        ],
        // IDWriteNumberSubstitution: IUnknown's methods only.
        Kind::NumberSubstitution => &[],
    }
}

const KINDS: [Kind; 19] = [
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
    Kind::Resource,
    Kind::Reference,
    Kind::ColorRuns,
    Kind::Analyzer,
    Kind::NumberSubstitution,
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
        Kind::Face => &[
            "5f49804d-7024-4d43-bfa9-d25984f53849",
            // IDWriteFontFace1 to IDWriteFontFace5
            "a71efdb4-9fdb-4838-ad90-cfc3be8c3daf",
            "d8b768ff-64bc-4e66-982b-ec8e87f693f7",
            "d37d7598-09be-4222-a236-2081341cc1f2",
            "27f2a904-4eb8-441d-9678-0563f53e3e2f",
            "98eff3a5-b667-479a-b145-e2fa5b9fdc29",
        ],
        Kind::File => &["739d886a-cef5-47dc-8769-1a8b41bebbb0"],
        Kind::Loader => &["b2d9f3ec-c9fe-4a11-a2ec-d86208f7c0a2", "727cad4e-d6af-4c9e-8a08-d695b11caa49"],
        Kind::Stream => &["6d4865fe-0ab8-4d91-8f62-5dd6be34a3e0"],
        Kind::Params => &["2f0da53a-2add-47cd-82ee-d9ec34688e75"],
        Kind::Analysis => &["7d97dbf7-e085-42d4-81e3-6a883bded118"],
        Kind::Interop => &["1edd9491-9853-4299-898f-6432983b6f3a"],
        Kind::Fallback => &["efa008f9-f7a1-48bf-b05c-f224713cc0ff"],
        Kind::Resource => &["1f803a76-6871-48e8-987f-b975551c50f2"],
        Kind::Reference => &["5e7fa7ca-dde3-424c-89f0-9fcd6fed58cd", "c081fe77-2fd1-41ac-a5a3-34983c4ba61a"],
        Kind::ColorRuns => &["d31fbe17-f157-41a2-8d24-cb779e0560e8", "7c5f86da-c7a1-4f05-b8e1-55a179fe5a35"],
        // IDWriteTextAnalyzer, IDWriteTextAnalyzer1
        Kind::Analyzer => &["b7e6163e-7f46-43b4-84b3-e4e6249c365d", "80dad800-e21f-4e83-96ce-bfcce500db7c"],
        Kind::NumberSubstitution => &["14885cc9-bab0-4f90-b6ed-5c366a2cd03d"],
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
    /// A face's font resource: the face of its file, whatever its
    /// simulations.
    Resource(usize),
    /// A reference to a face and its simulations.
    Reference(usize, u32),
    /// A glyph run's colour runs (TranslateColorGlyphRun): `count` of
    /// them, `stride` bytes apart from `block` (the runs' arrays after
    /// them), and the one MoveNext came to (None before the first).
    ColorRuns { block: u32, count: u32, stride: u32, current: Option<u32> },
    /// The text analyzer (one per process).
    Analyzer,
    /// A number substitution: its DWRITE_NUMBER_SUBSTITUTION_METHOD.
    NumberSubstitution { method: u32 },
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
            Object::Resource(_) => Kind::Resource,
            Object::Reference(..) => Kind::Reference,
            Object::ColorRuns { .. } => Kind::ColorRuns,
            Object::Analyzer => Kind::Analyzer,
            Object::NumberSubstitution { .. } => Kind::NumberSubstitution,
        }
    }
}

/// Where a font file of a set came from.
#[derive(Clone, Debug, PartialEq)]
enum Origin {
    /// A file OTW reads itself (the fonts folder, a path the program named):
    /// OTW's local loader's.
    Local,
    /// The program's own IDWriteFontFileLoader, and the file's key with it.
    Program { loader: u64, key: Vec<u8> },
}

/// A set of fonts other than the system's: a custom font collection's
/// files, or one file the program made a reference to.
struct Set {
    db: std::sync::Arc<FontDb>,
    origins: Vec<Origin>,
}

/// The fonts of a set: the system's (set 0) or one of the process's own.
#[derive(Clone)]
enum Db {
    System,
    Custom(std::sync::Arc<FontDb>),
}

impl std::ops::Deref for Db {
    type Target = FontDb;
    fn deref(&self) -> &FontDb {
        match self {
            Db::System => fonts::db(),
            Db::Custom(db) => db,
        }
    }
}

/// The set of the system's fonts.
const SYSTEM: usize = 0;

#[derive(Default)]
pub struct State {
    /// Each object: what it is, its references, and the set of fonts its
    /// indices (family, face, file) are into.
    objects: HashMap<u32, (Object, u32, usize)>,
    vtables: HashMap<Kind, u32>,
    singletons: HashMap<(Kind, usize), u32>,
    /// Faces by set, face, simulations and axis values (the values' bits;
    /// none for a face at its font's defaults).
    faces: HashMap<(usize, usize, u32, Vec<u32>), u32>,
    /// The axis values (user units, one per `fvar` axis) of the faces and
    /// face references of a variable font's instance other than its
    /// default one (#374), by object.
    instances: HashMap<u32, Vec<f32>>,
    /// Font files copied into guest memory for streams, by set and file.
    file_views: HashMap<(usize, usize), u32>,
    /// Font tables copied into guest memory (TryGetFontTable), by font
    /// file and the table's place in it: (address, length). Each is copied
    /// once and handed out again on every later call (#110), as Windows
    /// hands out a pointer into the font file; ReleaseFontTable leaves it
    /// there for the next.
    tables: HashMap<(usize, usize, usize, usize), (u32, u32)>,
    /// The process's own sets: set `n` is `sets[n - 1]`.
    sets: Vec<Set>,
    /// The program's loaders registered with the factory.
    collection_loaders: Vec<u64>,
    file_loaders: Vec<u64>,
    /// The sets of font files read from a path (upper case) the program
    /// named, each read once.
    paths: HashMap<String, usize>,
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
    if matches!(name, "DW_Fallback_MapCharacters" | "DW_Face_GetRecommendedRenderingMode2" | "DW_Face_GetRecommendedRenderingMode3") {
        return Some(12);
    }
    // GetGdiCompatibleGlyphPlacements has 21 arguments after `this`.
    if name.starts_with("DW_Analyzer_") {
        return Some(22);
    }
    name.starts_with("DW_").then_some(10)
}

/// The arguments of `kind`'s `method` after `this`, as Windows' prototypes
/// have them: one each, whatever its width.
fn method_args(kind: Kind, method: &str) -> Option<usize> {
    Some(match (kind, method) {
        (_, "QueryInterface") => 2,
        (_, "AddRef" | "Release") => 0,
        (Kind::Factory, name) => match name {
            "GetSystemFontCollection" | "GetEudcFontCollection" | "CreateMonitorRenderingParams" | "CreateEllipsisTrimmingSign" => 2,
            "CreateCustomFontCollection" | "CreateCustomFontFileReference" | "CreateNumberSubstitution" => 4,
            "RegisterFontCollectionLoader" | "UnregisterFontCollectionLoader" | "RegisterFontFileLoader"
            | "UnregisterFontFileLoader" | "CreateRenderingParams" | "CreateTypography" | "GetGdiInterop"
            | "CreateTextAnalyzer" | "GetSystemFontFallback" | "CreateFontFallbackBuilder" => 1,
            "CreateFontFileReference" => 3,
            "CreateFontFace" | "CreateCustomRenderingParams" | "CreateTextLayout" => 6,
            "CreateCustomRenderingParams1" => 7,
            "CreateTextFormat" | "CreateGlyphRunAnalysis" | "TranslateColorGlyphRun" | "CreateCustomRenderingParams2" => 8,
            "CreateGdiCompatibleTextLayout" | "CreateGlyphRunAnalysis2" => 9,
            _ => return None,
        },
        (Kind::Collection, name) => match name {
            "GetFontFamilyCount" => 0,
            "GetFontFamily" | "GetFontFromFontFace" => 2,
            "FindFamilyName" => 3,
            _ => return None,
        },
        (Kind::Family | Kind::FontList, name) => match name {
            "GetFontCollection" | "GetFamilyNames" => 1,
            "GetFontCount" => 0,
            "GetFont" => 2,
            "GetFirstMatchingFont" | "GetMatchingFonts" => 4,
            _ => return None,
        },
        (Kind::Font, name) => match name {
            "GetWeight" | "GetStretch" | "GetStyle" | "IsSymbolFont" | "GetSimulations" | "IsMonospacedFont" => 0,
            "GetFontFamily" | "GetFaceNames" | "GetMetrics" | "CreateFontFace" | "GetMetrics1" | "GetPanose" => 1,
            "HasCharacter" => 2,
            "GetInformationalStrings" | "GetUnicodeRanges" => 3,
            _ => return None,
        },
        (Kind::Strings, name) => match name {
            "GetCount" => 0,
            "GetLocaleNameLength" | "GetStringLength" => 2,
            "FindLocaleName" | "GetLocaleName" | "GetString" => 3,
            _ => return None,
        },
        (Kind::Face, name) => match name {
            "GetType" | "GetIndex" | "GetSimulations" | "IsSymbolFont" | "GetGlyphCount" | "IsMonospacedFont"
            | "HasKerningPairs" | "HasVerticalGlyphVariants" | "IsColorFont" | "GetColorPaletteCount"
            | "GetPaletteEntryCount" | "GetWeight" | "GetStretch" | "GetStyle" | "GetGlyphImageFormats"
            | "GetFontAxisValueCount" | "HasVariations" => 0,
            "GetMetrics" | "ReleaseFontTable" | "GetMetrics1" | "GetCaretMetrics" | "GetFontFaceReference" | "GetPanose"
            | "GetFamilyNames" | "GetFaceNames" | "HasCharacter" | "IsCharacterLocal" | "IsGlyphLocal"
            | "ReleaseGlyphImageData" | "GetFontResource" | "Equals" => 1,
            "GetFiles" | "GetFontAxisValues" => 2,
            "GetGlyphIndices" | "GetUnicodeRanges" | "GetKerningPairAdjustments" | "GetVerticalGlyphVariants"
            | "GetInformationalStrings" => 3,
            "GetDesignGlyphMetrics" | "GetGdiCompatibleMetrics" | "GetGdiCompatibleMetrics1" | "GetDesignGlyphAdvances"
            | "GetPaletteEntries" | "AreCharactersLocal" | "AreGlyphsLocal" | "GetGlyphImageFormatsOfGlyph" => 4,
            "TryGetFontTable" | "GetRecommendedRenderingMode" | "GetGlyphImageData" => 5,
            "GetGlyphRunOutline" | "GetGdiCompatibleGlyphMetrics" | "GetGdiCompatibleGlyphAdvances"
            | "GetRecommendedRenderingMode1" => 8,
            "GetRecommendedRenderingMode2" | "GetRecommendedRenderingMode3" => 10,
            _ => return None,
        },
        (Kind::File, name) => match name {
            "GetLoader" => 1,
            "GetReferenceKey" => 2,
            "Analyze" => 4,
            _ => return None,
        },
        (Kind::Loader, name) => match name {
            "CreateStreamFromKey" | "GetFilePathLengthFromKey" | "GetLastWriteTimeFromKey" => 3,
            "GetFilePathFromKey" => 4,
            _ => return None,
        },
        (Kind::Stream, name) => match name {
            "ReadFileFragment" => 4,
            "ReleaseFileFragment" | "GetFileSize" | "GetLastWriteTime" => 1,
            _ => return None,
        },
        (Kind::Params, name) => methods(Kind::Params).contains(&name).then_some(0)?,
        (Kind::Analysis, name) => match name {
            "GetAlphaTextureBounds" => 2,
            "CreateAlphaTexture" | "GetAlphaBlendParams" => 4,
            _ => return None,
        },
        (Kind::Interop, name) => match name {
            "CreateFontFromLOGFONT" | "ConvertFontFaceToLOGFONT" | "CreateFontFaceFromHdc" => 2,
            "ConvertFontToLOGFONT" => 3,
            "CreateBitmapRenderTarget" => 4,
            _ => return None,
        },
        (Kind::Fallback, name) => match name {
            "MapCharacters" => 11,
            _ => return None,
        },
        (Kind::Resource, name) => match name {
            "GetFontFaceIndex" | "GetFontAxisCount" | "HasVariations" => 0,
            "GetFontFile" | "GetFontAxisAttributes" | "GetAxisValueNameCount" => 1,
            "GetDefaultFontAxisValues" | "GetFontAxisRanges" | "GetAxisNames" => 2,
            "GetAxisValueNames" | "CreateFontFace" | "CreateFontFaceReference" => 4,
            _ => return None,
        },
        (Kind::Reference, name) => match name {
            "GetFontFaceIndex" | "GetSimulations" | "GetLocalFileSize" | "GetFileSize" | "GetLocality"
            | "EnqueueFontDownloadRequest" | "GetFontAxisValueCount" => 0,
            "CreateFontFace" | "Equals" | "GetFontFile" | "GetFileTime" | "CreateFontFace1" => 1,
            "CreateFontFaceWithSimulations" | "EnqueueCharacterDownloadRequest" | "EnqueueGlyphDownloadRequest"
            | "EnqueueFileFragmentDownloadRequest" | "GetFontAxisValues" => 2,
            _ => return None,
        },
        (Kind::ColorRuns, name) => methods(Kind::ColorRuns).contains(&name).then_some(1)?,
        (Kind::Analyzer, name) => match name {
            "GetScriptProperties" => 2,
            "GetGlyphOrientationTransform" => 3,
            "AnalyzeScript" | "AnalyzeBidi" | "AnalyzeNumberSubstitution" | "AnalyzeLineBreakpoints"
            | "AnalyzeVerticalGlyphOrientation" => 4,
            "GetTextComplexity" => 6,
            "JustifyGlyphAdvances" => 7,
            "GetBaseline" => 8,
            "GetJustificationOpportunities" => 9,
            "ApplyCharacterSpacing" => 11,
            "GetGlyphs" | "GetJustifiedGlyphs" => 17,
            "GetGlyphPlacements" => 18,
            "GetGdiCompatibleGlyphPlacements" => 21,
            _ => return None,
        },
        (Kind::NumberSubstitution, _) => return None,
    })
}

/// The arguments passed by value that are 64 bits wide: two stack slots
/// each in a 32-bit process, low half first.
fn joined(name: &str) -> &'static [usize] {
    match name {
        // (&start, UINT64 offset, UINT64 size, &context)
        "DW_Stream_ReadFileFragment" => &[2, 3],
        // (offset, size)
        "DW_Reference_EnqueueFileFragmentDownloadRequest" => &[1, 2],
        // A DWRITE_SCRIPT_ANALYSIS by value (8 bytes).
        "DW_Analyzer_GetScriptProperties" => &[1],
        "DW_Analyzer_GetBaseline" => &[5],
        "DW_Analyzer_GetJustificationOpportunities" | "DW_Analyzer_GetJustifiedGlyphs" => &[3],
        _ => &[],
    }
}

/// The stack slots a 32-bit program's call of `name` pushes (`this`
/// included), which the callee removes (`stdcall`).
pub fn arg_count32(name: &str) -> Option<usize> {
    if name == "DWriteCreateFactory" {
        return Some(3);
    }
    let (kind, method) = name.strip_prefix("DW_")?.split_once('_')?;
    let kind = KINDS.into_iter().find(|k| format!("{k:?}") == kind)?;
    if !UNKNOWN.contains(&method) && !methods(kind).contains(&method) {
        return None;
    }
    Some(1 + method_args(kind, method)? + joined(name).len())
}

/// A 32-bit caller's stack slots as one argument each (the two slots of
/// a 64-bit one joined), as the shared code reads them.
pub fn widen32(name: &str, slots: &[u32]) -> Vec<u64> {
    let joined = joined(name);
    let slot = |i: usize| u64::from(slots.get(i).copied().unwrap_or(0));
    let (mut wide, mut at) = (Vec::with_capacity(slots.len()), 0);
    while at < slots.len() {
        if joined.contains(&wide.len()) {
            wide.push(slot(at) | slot(at + 1) << 32);
            at += 2;
        } else {
            wide.push(slot(at));
            at += 1;
        }
    }
    wide
}

/// The methods whose result is a FLOAT: in XMM0 for a 64-bit caller, on
/// the x87 stack (ST0) for a 32-bit one.
fn float_result(name: &str) -> bool {
    matches!(name, "DW_Params_GetGamma" | "DW_Params_GetEnhancedContrast" | "DW_Params_GetClearTypeLevel")
}

/// The machine code a 32-bit program's vtable entry of a FLOAT getter
/// runs as: it calls the method's system call with a copy of `this`
/// (which that call removes), loads the result the call left in EAX onto
/// the x87 stack, and removes the caller's `this`.
const RESULT_FLOAT_THIS: &[u8] = &[
    0xFF, 0x74, 0x24, 0x04, // push dword [esp+4]   (this)
    0xE8, 0x08, 0x00, 0x00, 0x00, // call the system call (the jmp below)
    0x50, // push eax
    0xD9, 0x04, 0x24, // fld dword [esp]
    0x58, // pop eax
    0xC2, 0x04, 0x00, // ret 4
    0xE9, 0x00, 0x00, 0x00, 0x00, // jmp the method's system call
];

/// The machine code a 32-bit process runs `name` as, if any.
pub fn native32(name: &str) -> Option<crate::kernel::syscall::Native> {
    float_result(name).then_some(crate::kernel::syscall::Native { code: RESULT_FLOAT_THIS, slow: true })
}

/// A FLOAT argument at position `index` (`this` is 0): from 32-bit code
/// its stack slot, from x64 code XMM register `index`, from ARM64 code S
/// register `arm64`.
fn float_arg(memory: &mut dyn GuestMemory, a: &[u64], index: usize, arm64: usize) -> f32 {
    if memory.ptr_size() == 4 {
        f32::from_bits(a.get(index).copied().unwrap_or(0) as u32)
    } else if memory.is_arm64() {
        f32::from_bits(memory.xmm(arm64) as u32)
    } else {
        f32::from_bits(memory.xmm(index) as u32)
    }
}

fn vtable(ctx: &ApiContext, memory: &mut dyn GuestMemory, kind: Kind) -> u32 {
    if let Some(&table) = ctx.shared.borrow().ext.get::<State>().vtables.get(&kind) {
        return table;
    }
    let names: Vec<String> = UNKNOWN.iter().chain(methods(kind)).map(|m| format!("{}{m}", prefix(kind))).collect();
    let size = memory.ptr_size();
    let table = ctx.shared.borrow_mut().heap.alloc(size * names.len() as u32).unwrap_or(0);
    for (index, name) in names.iter().enumerate() {
        let thunk = ctx.builtin_proc(name);
        // A 32-bit FLOAT getter's result goes on the x87 stack: its entry
        // is machine code that puts it there (`native32`).
        let entry = if size == 4 && thunk != 0 && float_result(name) {
            crate::win32::native::address(ctx, memory, "DWrite.dll", name, || Some(thunk)).unwrap_or(thunk)
        } else {
            thunk
        };
        let _ = memory.write_ptr(table + size * index as u32, u64::from(entry));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().vtables.insert(kind, table);
    table
}

/// A new object of set `set`.
fn new_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, object: Object) -> u32 {
    let kind = object.kind();
    let table = vtable(ctx, memory, kind);
    let va = ctx.shared.borrow_mut().heap.alloc(16).unwrap_or(0);
    let _ = memory.write_bytes(va, &[0; 16]);
    let _ = memory.write_ptr(va, u64::from(table));
    ctx.shared.borrow_mut().ext.get_mut::<State>().objects.insert(va, (object, 1, set));
    va
}

/// The one object of its kind in set `set` (the factory, a set's
/// collection, the local loader).
fn singleton(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, object: Object) -> u32 {
    let kind = object.kind();
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().singletons.get(&(kind, set)) {
        return va;
    }
    let va = new_object(ctx, memory, set, object);
    ctx.shared.borrow_mut().ext.get_mut::<State>().singletons.insert((kind, set), va);
    va
}

fn face_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32) -> u32 {
    instance_object(ctx, memory, set, face, simulations, Vec::new())
}

/// The face of a variable font's instance at axis values `values` (user
/// units, one per axis; none, or the defaults: its default instance).
fn instance_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32, values: Vec<f32>) -> u32 {
    let (face, values) = canonical(ctx, set, face, values);
    let key = (set, face, simulations, values.iter().map(|v| v.to_bits()).collect::<Vec<u32>>());
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().faces.get(&key) {
        return va;
    }
    let va = new_object(ctx, memory, set, Object::Face(face, simulations));
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().faces.insert(key, va);
    if !values.is_empty() {
        shared.ext.get_mut::<State>().instances.insert(va, values);
    }
    va
}

/// A face reference to a variable font's instance at `values`.
fn reference_object(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, face: usize, simulations: u32, values: Vec<f32>) -> u32 {
    let (face, values) = canonical(ctx, set, face, values);
    let va = new_object(ctx, memory, set, Object::Reference(face, simulations));
    if !values.is_empty() {
        ctx.shared.borrow_mut().ext.get_mut::<State>().instances.insert(va, values);
    }
    va
}

/// A face and axis values as an instance keeps them: the values none
/// when they are the font's defaults (none asked for: the face's own
/// named instance's), and the face the named instance's at them, else
/// the font's default one (#392), so that a face made from a resource
/// at Bold's values is the collection's Bold.
fn canonical(ctx: &ApiContext, set: usize, face: usize, values: Vec<f32>) -> (usize, Vec<f32>) {
    let db = db_of(ctx, set);
    let values = if values.is_empty() { db.faces[face].instance.clone() } else { values };
    if values.is_empty() {
        return (face, values);
    }
    let defaults: Vec<f32> = face_data(ctx, &db, face).axes().iter().map(|a| a.default).collect();
    let values = if values == defaults { Vec::new() } else { values };
    (db.instance_face(face, &values), values)
}

/// The description of a face object's font at its instance: the
/// collection's face, or at axis values no named instance has, its
/// font-wide metrics varied there (`MVAR`, #392).
fn described(ctx: &ApiContext, db: &FontDb, object: u32, face: usize) -> fonts::Face {
    let values = ctx.shared.borrow().ext.get::<State>().instances.get(&object).cloned();
    let info = &db.faces[face];
    match values {
        Some(values) if values != info.instance => {
            let data = face_data(ctx, db, face);
            fonts::vary(info, &data.data, &data.tables, &values)
        }
        _ => info.clone(),
    }
}

/// What `MVAR` changes the font-wide value `tag` by at `coords`.
fn metric_delta(data: &fonts::FaceData, coords: &[f32], tag: &[u8; 4]) -> i32 {
    data.table(b"MVAR").map_or(0, |mvar| crate::win32::fontvar::metric_delta(mvar, tag, coords).round() as i32)
}

/// The named values `STAT` has for axis `axis` (of `fvar`'s order).
fn axis_value_names(data: &fonts::FaceData, axis: u32) -> Vec<crate::win32::fontvar::AxisValue> {
    let Some(tag) = data.axes().get(axis as usize).map(|a| a.tag) else { return Vec::new() };
    data.table(b"STAT").map(crate::win32::fontvar::axis_values).unwrap_or_default().into_iter().filter(|v| v.tag == tag).collect()
}

/// The axis values of a face or face reference: its instance's, else
/// its font's defaults (none for a font that does not vary).
fn axis_values(ctx: &ApiContext, object: u32, data: &fonts::FaceData) -> Vec<f32> {
    match ctx.shared.borrow().ext.get::<State>().instances.get(&object) {
        Some(values) => values.clone(),
        None => data.axes().iter().map(|a| a.default).collect(),
    }
}

/// The normalized coordinates a face's glyphs are drawn at: none for
/// its font's default instance (a font's: its named instance's).
fn coords_of(ctx: &ApiContext, object: u32, data: &fonts::FaceData) -> Vec<f32> {
    match ctx.shared.borrow().ext.get::<State>().instances.get(&object) {
        Some(values) => data.normalize(values),
        None => data.coords.clone(),
    }
}

/// A DWRITE_FONT_AXIS_TAG: the tag's four characters, the first in the
/// low byte.
fn axis_tag(tag: [u8; 4]) -> u32 {
    u32::from_le_bytes(tag)
}

/// The axis values a program asks for (`count` DWRITE_FONT_AXIS_VALUEs:
/// a tag and a FLOAT) over the font's defaults, each in its axis's
/// range; tags of no axis are left out.
fn asked_values(memory: &mut dyn GuestMemory, at: u32, count: u32, axes: &[fonts::Axis]) -> Vec<f32> {
    let mut values: Vec<f32> = axes.iter().map(|a| a.default).collect();
    if at == 0 || axes.is_empty() {
        return values;
    }
    let bytes = memory.read_bytes(at, count.min(256) as usize * 8).unwrap_or_default();
    for pair in bytes.chunks_exact(8) {
        let tag = u32::from_le_bytes([pair[0], pair[1], pair[2], pair[3]]);
        let value = f32::from_le_bytes([pair[4], pair[5], pair[6], pair[7]]);
        if let Some(i) = axes.iter().position(|a| axis_tag(a.tag) == tag) {
            if value.is_finite() {
                values[i] = value.clamp(axes[i].min, axes[i].max);
            }
        }
    }
    values
}

/// Whether two faces or references are of the same instance.
fn same_instance(ctx: &ApiContext, a: u32, b: u32) -> bool {
    let shared = ctx.shared.borrow();
    shared.ext.get::<State>().instances.get(&a) == shared.ext.get::<State>().instances.get(&b)
}

/// The fonts of set `set`.
fn db_of(ctx: &ApiContext, set: usize) -> Db {
    match set.checked_sub(1).and_then(|i| ctx.shared.borrow().ext.get::<State>().sets.get(i).map(|s| s.db.clone())) {
        Some(db) => Db::Custom(db),
        None => Db::System,
    }
}

/// Where file `file` of set `set` came from.
fn origin(ctx: &ApiContext, set: usize, file: usize) -> Origin {
    set.checked_sub(1)
        .and_then(|i| ctx.shared.borrow().ext.get::<State>().sets.get(i).and_then(|s| s.origins.get(file).cloned()))
        .unwrap_or(Origin::Local)
}

/// A new set of these files (name, bytes, origin): its number.
fn add_set(ctx: &ApiContext, files: Vec<(String, std::sync::Arc<Vec<u8>>, Origin)>) -> usize {
    let origins = files.iter().map(|f| f.2.clone()).collect();
    let db = FontDb::from_bytes(files.into_iter().map(|(name, data, _)| (name, data)).collect());
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().sets.push(Set { db: std::sync::Arc::new(db), origins });
    shared.ext.get_mut::<State>().sets.len()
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
fn font_table(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, db: &FontDb, face: usize, tag: &[u8; 4]) -> Option<(u32, u32)> {
    let data = face_data(ctx, db, face);
    let &(at, length) = data.tables.get(tag)?;
    let table = data.table(tag)?;
    let key = (set, db.faces[face].file, at, length);
    if let Some(&copied) = ctx.shared.borrow().ext.get::<State>().tables.get(&key) {
        return Some(copied);
    }
    let block = ctx.shared.borrow_mut().heap.alloc((table.len() as u32).max(1)).unwrap_or(0);
    if block == 0 {
        return None;
    }
    let _ = memory.write_bytes(block, table);
    ctx.shared.borrow_mut().ext.get_mut::<State>().tables.insert(key, (block, table.len() as u32));
    Some((block, table.len() as u32))
}

/// An object of OTW's and the set it is of.
fn object_in(ctx: &ApiContext, va: u64) -> Option<(Object, usize)> {
    let va = u32::try_from(va).ok()?;
    ctx.shared.borrow().ext.get::<State>().objects.get(&va).map(|(o, _, set)| (o.clone(), *set))
}

fn put_ptr(memory: &mut dyn GuestMemory, at: u32, value: u32) {
    if at != 0 {
        let _ = memory.write_ptr(at, u64::from(value));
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
/// (head), sub- and superscript offsets and sizes (OS/2, changed by
/// `vary`: what `MVAR` adds to the value of a tag at the instance), and
/// whether its typographic metrics are to be used (OS/2
/// USE_TYPO_METRICS).
fn font_metrics1(face: &fonts::Face, head: Option<&[u8]>, os2: Option<&[u8]>, vary: impl Fn(&[u8; 4]) -> i32) -> Vec<u8> {
    let mut bytes = font_metrics(face);
    let i16_at = |table: Option<&[u8]>, at: usize| table.and_then(|t| t.get(at..at + 2)).map_or(0, |b| i16::from_be_bytes([b[0], b[1]]));
    // glyphBox left, top, right, bottom: head's xMin, yMax, xMax, yMin.
    for value in [i16_at(head, 36), i16_at(head, 42), i16_at(head, 40), i16_at(head, 38)] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    // Subscript x, y offsets and x, y sizes; then superscript's (DWrite's
    // order: position before size).
    for (at, tag) in [(14, b"sbxo"), (16, b"sbyo"), (10, b"sbxs"), (12, b"sbys"), (22, b"spxo"), (24, b"spyo"), (18, b"spxs"), (20, b"spys")] {
        let value = (i32::from(i16_at(os2, at)) + if os2.is_some() { vary(tag) } else { 0 }).clamp(-0x8000, 0x7FFF) as i16;
        bytes.extend_from_slice(&value.to_le_bytes());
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

/// The position of an integer or pointer argument that follows `floats`
/// FLOAT ones (`this` is 0): its own slot in 32-bit and x64 code, its
/// integer register in ARM64 code, which counts the FLOATs (S registers)
/// apart.
fn int_at(memory: &dyn GuestMemory, position: usize, floats: usize) -> usize {
    if memory.is_arm64() {
        position - floats
    } else {
        position
    }
}

fn be16(table: &[u8], at: usize) -> u16 {
    table.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

fn be32(table: &[u8], at: usize) -> u32 {
    table.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// The `kern` table's horizontal format-0 subtables (the only kerning
/// IDWriteFontFace1 reports; GPOS is the text layout's): each one's pairs
/// as (offset of the first pair, count).
fn kern_subtables(kern: &[u8]) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    if be16(kern, 0) != 0 {
        return found; // Apple's version 1 table
    }
    let mut at = 4;
    for _ in 0..be16(kern, 2) {
        let (length, coverage) = (be16(kern, at + 2) as usize, be16(kern, at + 4));
        if coverage >> 8 == 0 && coverage & 7 == 1 {
            let count = (be16(kern, at + 6) as usize).min(kern.len().saturating_sub(at + 14) / 6);
            found.push((at + 14, count));
        }
        if length == 0 {
            break;
        }
        at += length;
    }
    found
}

/// The kerning of the pair (`left`, `right`) in design units: the sum of
/// the subtables' values (pairs are sorted by the two glyphs together).
fn kern_adjustment(kern: &[u8], left: u16, right: u16) -> i32 {
    let wanted = u32::from(left) << 16 | u32::from(right);
    let mut sum = 0;
    for (first, count) in kern_subtables(kern) {
        let pair = |i: usize| be32(kern, first + i * 6);
        let (mut low, mut high) = (0, count);
        while low < high {
            let middle = (low + high) / 2;
            match pair(middle).cmp(&wanted) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => {
                    sum += i32::from(be16(kern, first + middle * 6 + 4) as i16);
                    break;
                }
            }
        }
    }
    sum
}

/// DWRITE_CARET_METRICS: the hhea table's caret slope rise, run and
/// offset; upright (1, 0, 0) without one.
fn caret_metrics(hhea: Option<&[u8]>) -> [i16; 3] {
    match hhea.filter(|t| t.len() >= 24) {
        Some(t) => [be16(t, 18) as i16, be16(t, 20) as i16, be16(t, 22) as i16],
        None => [1, 0, 0],
    }
}

/// DWRITE_GLYPH_IMAGE_FORMATS' TRUETYPE, CFF, COLR and SVG.
const FORMAT_TRUETYPE: u32 = 1;
const FORMAT_CFF: u32 = 2;
const FORMAT_COLR: u32 = 4;
const FORMAT_SVG: u32 = 8;

/// The outline format of a face's glyphs: TrueType or CFF.
fn outline_format(data: &fonts::FaceData) -> u32 {
    let has = |tag: &[u8; 4]| data.tables.contains_key(tag);
    if has(b"glyf") {
        FORMAT_TRUETYPE
    } else if has(b"CFF ") || has(b"CFF2") {
        FORMAT_CFF
    } else {
        0
    }
}

/// Whether a face has colour layers and a palette (IsColorFont).
fn is_colour(data: &fonts::FaceData) -> bool {
    colr::is_colour_font(data.table(b"COLR"), data.table(b"CPAL"))
}

/// DWRITE_GLYPH_IMAGE_FORMATS of a face: its outlines, TrueType 1 or CFF
/// 2; COLR layers 4 (#369); SVG documents 8. No bitmaps (sbix, CBDT):
/// OTW hands none out.
fn image_formats(data: &fonts::FaceData) -> u32 {
    let has = |tag: &[u8; 4]| data.tables.contains_key(tag);
    let outlines = u32::from(has(b"glyf")) | if has(b"CFF ") || has(b"CFF2") { FORMAT_CFF } else { 0 };
    outlines | if is_colour(data) { FORMAT_COLR } else { 0 } | if has(b"SVG ") { FORMAT_SVG } else { 0 }
}

/// The formats of one glyph: the face's outlines, and its layers and SVG
/// document when it has them.
fn glyph_image_formats(data: &fonts::FaceData, glyph: u16) -> u32 {
    let formats = image_formats(data);
    let colour = is_colour(data) && data.table(b"COLR").and_then(|t| colr::layers(t, glyph)).is_some();
    let svg = data.table(b"SVG ").and_then(|t| colr::svg_document(t, glyph)).is_some();
    (formats & (FORMAT_TRUETYPE | FORMAT_CFF)) | if colour { FORMAT_COLR } else { 0 } | if svg { FORMAT_SVG } else { 0 }
}

/// A glyph's advance in design units as GDI-compatible measuring has
/// it (GetGdiCompatibleGlyphMetrics, GetGdiCompatibleGlyphAdvances and
/// the placements): GDI's width in whole pixels at the whole number of
/// pixels per em nearest `ppem` (12.5: 13), back in design units of that
/// size. GDI's width is the one the font's instructions leave
/// (`FaceData::device_advance`: DejaVu Sans at 16 gives T 9 pixels for
/// its 9.77 and m 15 for 15.59), which is what Windows answers for each
/// of OTW's fonts at every size measured, whole or not (#905,
/// windows-oracle run 50471923468: `dwrite/testdata/dwgdi-windows.txt`).
/// `design`: the advance the size-independent measuring has (a variable
/// font's instance's, or a height), used scaled and rounded where
/// `fitted` is false. GDI_NATURAL's is the design width scaled to 64ths
/// of a pixel and rounded up from 30 64ths, as GDI's
/// CLEARTYPE_NATURAL_QUALITY rounds a font with instructions
/// (`FaceData::natural_advance`, #903), but in every font: Selawik, which
/// has none and which GDI rounds from 32, too (#967; the same run's `n`
/// lines: all 50065 but DejaVu Sans' X at 24, 17 for its 16.44, as GDI).
pub(super) fn gdi_advance(data: &fonts::FaceData, glyph: u16, design: i32, ppem: f32, natural: bool, fitted: bool) -> i32 {
    match gdi_advance_pixels(data, glyph, design, ppem, natural, fitted) {
        Some((pixels, whole)) => (pixels as f32 * f32::from(data.units_per_em) / whole as f32 + 0.5).floor() as i32,
        None => design,
    }
}

/// `gdi_advance` in whole pixels, with the whole number of pixels per
/// em it is at (None: no such size).
fn gdi_advance_pixels(data: &fonts::FaceData, glyph: u16, design: i32, ppem: f32, natural: bool, fitted: bool) -> Option<(i32, i32)> {
    let whole = (ppem + 0.5).floor();
    if ppem.is_nan() || !(1.0..=32767.0).contains(&whole) || data.units_per_em == 0 {
        return None;
    }
    let units = f32::from(data.units_per_em);
    let pixels = match (fitted, natural) {
        (true, false) => data.device_advance(whole as i32, glyph),
        (true, true) => {
            let sixty_fourths = (f64::from(data.horizontal(glyph).0) * f64::from(whole) * 64.0 / f64::from(data.units_per_em) + 0.5).floor() as i64;
            ((sixty_fourths + 34) >> 6) as i32
        }
        (false, _) => (design as f32 * whole / units).round() as i32,
    };
    Some((pixels, whole as i32))
}

/// GetGdiCompatibleGlyphMetrics' side bearings and heights: left, top,
/// right and bottom, in design units of the whole number of pixels per
/// em `whole` (#967; scripts/windows-oracle/dwgdi.cpp `boxes`, run
/// 50496470681, `dwrite/testdata/dwgdi-boxes-windows.txt`). Across,
/// Windows measures in sixths of a pixel: the glyph's points at the
/// whole em, each to the nearest 64th as GDI scales them but not fitted,
/// from the first sixth whose middle is at or right of the leftmost
/// point to one past the last whose middle is at or left of the
/// rightmost (the advance's `advance` pixels the other end); down, in
/// whole pixels: the rows of GDI's black-and-white pixels of the glyph
/// (fitted where the font's instructions fit it), from a vertical
/// origin at OS/2's typographic ascent to a bottom at its descent, in
/// whole pixels as below. A glyph without an outline is a point at its
/// origin. Across, this is the rule of fonts whose instructions leave x
/// alone (Caladea all of it; Carlito, Gelasio, Inconsolata and Selawik
/// all but a sixth here and there); DejaVu's and Liberation's are
/// fitted across in a way ClearType has and OTW does not. Down, the
/// rows are those of every font but where Carlito, Caladea, Gelasio and
/// Inconsolata draw a pixel higher or lower than GDI's black and white
/// (Carlito's `[` at 9 pixels a row lower, its `,` at 14 a row lower):
/// pinned in the tests, with 100130 boxes 12477, 714, 25025 and 496
/// sides wrong for the design's 92484, 99974, 98074 and 98294.
fn gdi_box(data: &fonts::FaceData, glyph: u16, whole: i32, advance: i32) -> Option<[i32; 4]> {
    let units = i64::from(data.units_per_em);
    if !(1..=4096).contains(&whole) || units == 0 {
        return None;
    }
    let whole64 = i64::from(whole);
    // Whole pixels and sixths of one in design units, halves up.
    let pixels = |p: i32| (2 * i64::from(p) * units + whole64).div_euclid(2 * whole64) as i32;
    let sixths = |k: i64| (2 * k * units + 6 * whole64).div_euclid(12 * whole64) as i32;
    let word = |table: &[u8], at: usize| table.get(at..at + 2).map_or(0, |b| i64::from(i16::from_be_bytes([b[0], b[1]])));
    let (os2, hhea) = (data.table(b"OS/2").unwrap_or(&[]), data.table(b"hhea").unwrap_or(&[]));
    let (ascent, descent) = if os2.len() >= 72 { (word(os2, 68), -word(os2, 70)) } else { (word(hhea, 4), -word(hhea, 6)) };
    // The ascent and the descent in 64ths of a pixel, at a 16.16 scale
    // rounded and each product cut down; the ascent to the nearest pixel,
    // the descent what the two together round to less that (Caladea at
    // 10 pixels: 9 and 2 for its 9 and 2.5, Liberation Sans at 8: 6 and
    // 1 for its 5.82 and 1.68; all 527 sizes measured).
    let scale = (whole64 * 64 * 65536 * 2 + units).div_euclid(2 * units);
    let (ascent, descent) = ((ascent * scale) >> 16, (descent * scale) >> 16);
    let origin = ((ascent + 32) >> 6) as i32;
    let bottom = ((ascent + descent + 32) >> 6) as i32 - origin;
    let points = data.outline_in_64ths(glyph, whole);
    let xs = points.iter().flatten().map(|p| p.0 as i64);
    let (Some(min), Some(max)) = (xs.clone().min(), xs.max()) else {
        return Some([0, pixels(origin), pixels(advance), pixels(bottom)]);
    };
    let (first, end) = ((min * 6 - 32 + 63).div_euclid(64), (max * 6 - 32).div_euclid(64) + 1);
    let (contours, rule) = match data.hinted_outline(whole, glyph, false).filter(|o| !o.points.is_empty()) {
        Some(outline) => (outline.contours(), outline.dropout),
        None => (points.iter().map(|c| c.iter().map(|&(x, y, on)| (x as i32, y as i32, on)).collect()).collect(), Some(0)),
    };
    let rows = crate::win32::ttscan::scan(&contours, rule)?;
    let (top, low) = (rows.top, rows.top - rows.height as i32);
    Some([sixths(first), pixels(origin - top), sixths(i64::from(advance) * 6 - end), pixels(low + bottom)])
}

/// Each of the program's `count` glyphs at `indices` with the one after it
/// (None after the last), a piece at a time (#350: its count, up to 4 Gi,
/// sized nothing up front), its `width` bytes of answer written in turn
/// at `out`.
fn per_glyph(memory: &mut dyn GuestMemory, indices: u32, count: u32, out: u32, width: u32, answer: impl Fn(u16, Option<u16>) -> Vec<u8>) {
    const PIECE: u32 = 4096;
    for first in (0..count).step_by(PIECE as usize) {
        let n = (count - first).min(PIECE);
        // One glyph more where there is one, for the last pair's right.
        let more = u32::from(first + n < count);
        let Some(bytes) = memory.read_bytes(indices.wrapping_add(first * 2), (n + more) as usize * 2) else { break };
        let glyphs: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let mut written = Vec::with_capacity((n * width) as usize);
        for i in 0..n as usize {
            written.extend(answer(glyphs[i], glyphs.get(i + 1).copied()));
        }
        if memory.write_bytes(out.wrapping_add(first * width), &written).is_none() {
            break;
        }
    }
}

fn f32_at(value: u64) -> f32 {
    f32::from_bits(value as u32)
}

/// Copy a font file into guest memory once (for streams).
fn file_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, db: &FontDb, file: usize) -> u32 {
    if let Some(&va) = ctx.shared.borrow().ext.get::<State>().file_views.get(&(set, file)) {
        return va;
    }
    let data = db.file_data(file);
    let va = memory.map_region(crate::kernel::memory::POOL_BASE, (data.len() as u32).max(1)).unwrap_or(0);
    if va != 0 {
        let _ = memory.write_bytes(va, &data);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().file_views.insert((set, file), va);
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
    run: u32,
    pixels_per_dip: f32,
    transform: u32,
    mode: u32,
    origin: (f32, f32),
) -> Option<Object> {
    // DWRITE_GLYPH_RUN: face, em size, count, indices, advances, offsets
    // (pointers of the process's size).
    let size = memory.ptr_size();
    let face_va = memory.read_ptr(run)? as u32;
    let em = f32::from_bits(memory.read_u32(run + size)?);
    let count = memory.read_u32(run + size + 4)? as usize;
    let (indices, advances, offsets) =
        (memory.read_ptr(run + size + 8)? as u32, memory.read_ptr(run + 2 * size + 8)? as u32, memory.read_ptr(run + 3 * size + 8)? as u32);
    let Some((Object::Face(face, _), set)) = object_in(ctx, face_va.into()) else { return None };
    let db = db_of(ctx, set);
    let data = face_data(ctx, &db, face);
    let coords = coords_of(ctx, face_va, &data);
    let m: [f32; 6] = if transform != 0 {
        let bytes = memory.read_bytes(transform, 24)?;
        std::array::from_fn(|i| f32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap_or([0; 4])))
    } else {
        [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
    };
    let ppd = if pixels_per_dip > 0.0 { pixels_per_dip } else { 1.0 };
    let scale = em * ppd / data.units_per_em as f32;
    let mut glyphs = Vec::with_capacity(count.min(4096));
    let mut pen = 0.0f32;
    for i in 0..count.min(4096) {
        let glyph = memory.read_bytes(indices + i as u32 * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
        let advance = if advances != 0 {
            f32::from_bits(memory.read_u32(advances + i as u32 * 4).unwrap_or(0))
        } else {
            data.advance_at(glyph, &coords) as f32 * em / data.units_per_em as f32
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
    let rendered = fonts::render_at(&data, &glyphs, s, &coords);
    Some(Object::Analysis { rendered, aliased: mode == 1 })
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
    let table = memory.read_ptr(sink).unwrap_or(0) as u32;
    if table == 0 {
        return;
    }
    let size = memory.ptr_size();
    let point = |p: (f32, f32)| p.0.to_bits() as u64 | (p.1.to_bits() as u64) << 32;
    let most = figures.iter().map(|f| f.segments.len()).max().unwrap_or(0) as u32;
    // Room for the longest run of Béziers (three points of 8 bytes each).
    let buffer = ctx.shared.borrow_mut().heap.alloc((most * 24).max(24)).unwrap_or(0);
    if buffer == 0 {
        return;
    }
    let call = |memory: &mut dyn GuestMemory, slot: u32, args: &[u64]| {
        let method = memory.read_ptr(table + slot * size).unwrap_or(0);
        if method != 0 {
            let mut with_this = vec![sink as u64];
            with_this.extend_from_slice(args);
            memory.call_guest_at(method, &with_this);
        }
    };
    call(memory, SET_FILL_MODE, &[1]); // D2D1_FILL_MODE_WINDING
    for figure in figures {
        // The start point, a D2D1_POINT_2F by value: one register for x64
        // code, two stack slots for 32-bit code.
        let (x, y) = (u64::from(figure.start.0.to_bits()), u64::from(figure.start.1.to_bits()));
        let start: &[u64] = if size == 4 { &[x, y, 0] } else { &[point(figure.start), 0] };
        call(memory, BEGIN_FIGURE, start); // FILLED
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

// ── The program's own loaders (custom font collections and files) ──────

/// IUnknown's AddRef and Release, in every COM vtable.
const ADD_REF: u32 = 1;
const RELEASE: u32 = 2;
/// IDWriteFontCollectionLoader::CreateEnumeratorFromKey,
/// IDWriteFontFileLoader::CreateStreamFromKey, IDWriteFontFileEnumerator::
/// MoveNext, IDWriteFontFile::GetReferenceKey, IDWriteFontFileStream::
/// ReadFileFragment: each its interface's first method.
const FIRST_METHOD: u32 = 3;
/// IDWriteFontFileEnumerator::GetCurrentFontFile, IDWriteFontFile::
/// GetLoader, IDWriteFontFileStream::ReleaseFileFragment.
const SECOND_METHOD: u32 = 4;
/// IDWriteFontFileStream::GetFileSize.
const GET_FILE_SIZE: u32 = 5;
/// The most of a font file read through a program's stream.
const MOST_FILE: u64 = 64 << 20;

/// Call method `slot` of the program's COM object at `object` (an
/// address of any width) with `args` after `this`, the program's way
/// (stdcall for 32-bit code, its own convention for 64-bit code): the
/// HRESULT, or None when there is no method to call.
fn program_call(memory: &mut dyn GuestMemory, object: u64, slot: u32, args: &[u64]) -> Option<u32> {
    let size = memory.ptr_size();
    let pointer = |memory: &mut dyn GuestMemory, at: u64| -> Option<u64> {
        let bytes = memory.read_bytes_at(at, size as usize)?;
        Some(if size == 8 { u64::from_le_bytes(bytes.try_into().ok()?) } else { u64::from(u32::from_le_bytes(bytes.try_into().ok()?)) })
    };
    let table = pointer(memory, object).filter(|&t| t != 0)?;
    let method = pointer(memory, table + u64::from(slot * size)).filter(|&m| m != 0)?;
    let mut with_this = vec![object];
    with_this.extend_from_slice(args);
    memory.call_guest_at(method, &with_this).map(|value| value as u32)
}

/// A call's HRESULT a success.
fn succeeded(result: Option<u32>) -> bool {
    result.is_some_and(|hr| hr & 0x8000_0000 == 0)
}

/// Release an object, OTW's own or the program's.
fn release(ctx: &ApiContext, memory: &mut dyn GuestMemory, object: u64) {
    if object == 0 {
        return;
    }
    if let Ok(ours) = u32::try_from(object) {
        if let Some(entry) = ctx.shared.borrow_mut().ext.get_mut::<State>().objects.get_mut(&ours) {
            entry.1 = entry.1.saturating_sub(1);
            return;
        }
    }
    program_call(memory, object, RELEASE, &[]);
}

/// The file and set a key of OTW's local loader names: the file's index,
/// then its set's (a 4-byte key is the system's).
fn local_key(key: &[u8]) -> (usize, usize) {
    let word = |at: usize| key.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    (word(0), word(4))
}

/// A name for a font file the program's loader gave.
fn file_name(bytes: &[u8], index: usize) -> String {
    format!("FONT{index}.{}", if bytes.starts_with(b"ttcf") { "TTC" } else { "TTF" })
}

/// A font file of a set a TrueType collection (several faces).
fn is_collection_file(db: &FontDb, file: usize) -> bool {
    match db.files.get(file) {
        Some(info) if info.embedded.is_none() && info.path.as_os_str().is_empty() => db.file_data(file).starts_with(b"ttcf"),
        Some(info) => info.guest_name.to_uppercase().ends_with(".TTC"),
        None => false,
    }
}

/// The bytes of the file the program's IDWriteFontFileLoader `loader`
/// has under `key`: CreateStreamFromKey, then the stream's GetFileSize,
/// one ReadFileFragment of the whole file (its 64-bit offset and size in
/// two stack slots each for 32-bit code), ReleaseFileFragment and
/// Release.
fn read_through_loader(ctx: &ApiContext, memory: &mut dyn GuestMemory, loader: u64, key: &[u8]) -> Option<Vec<u8>> {
    // Out slots: stream (0), size (8), fragment start (16), context (24);
    // the key from 32 on.
    let scratch = ctx.shared.borrow_mut().heap.alloc(32 + key.len() as u32)?;
    let _ = memory.write_bytes(scratch, &[0; 32]);
    let _ = memory.write_bytes(scratch + 32, key);
    let bytes = (|| {
        if !succeeded(program_call(memory, loader, FIRST_METHOD, &[u64::from(scratch + 32), key.len() as u64, u64::from(scratch)])) {
            return None;
        }
        let stream = memory.read_ptr(scratch).filter(|&s| s != 0)?;
        let bytes = (|| {
            if !succeeded(program_call(memory, stream, GET_FILE_SIZE, &[u64::from(scratch + 8)])) {
                return None;
            }
            let size = memory.read_u64(scratch + 8)?;
            if size == 0 || size > MOST_FILE {
                return None;
            }
            let args: Vec<u64> = if memory.ptr_size() == 4 {
                vec![u64::from(scratch + 16), 0, 0, size & 0xFFFF_FFFF, size >> 32, u64::from(scratch + 24)]
            } else {
                vec![u64::from(scratch + 16), 0, size, u64::from(scratch + 24)]
            };
            if !succeeded(program_call(memory, stream, FIRST_METHOD, &args)) {
                return None;
            }
            let (start, context) = (memory.read_ptr(scratch + 16)?, memory.read_ptr(scratch + 24).unwrap_or(0));
            let bytes = memory.read_bytes_at(start, size as usize);
            program_call(memory, stream, SECOND_METHOD, &[context]);
            bytes
        })();
        program_call(memory, stream, RELEASE, &[]);
        bytes
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    if trace() {
        eprintln!("[dwrite] loader {loader:#x} key {key:02x?}: {:?} bytes", bytes.as_ref().map(Vec::len));
    }
    bytes
}

/// A font file an enumerator gave: its name, bytes and origin. OTW's own
/// file objects are their set's file; a file object of the program's is
/// read through its loader (its GetReferenceKey and GetLoader).
/// A program's file already among `seen` (the same loader and key, as
/// Windows compares them) is not read again: None.
fn file_of(
    ctx: &ApiContext,
    memory: &mut dyn GuestMemory,
    file: u64,
    index: usize,
    seen: &[(String, std::sync::Arc<Vec<u8>>, Origin)],
) -> Option<(String, std::sync::Arc<Vec<u8>>, Origin)> {
    if let Some((object, set)) = object_in(ctx, file) {
        let Object::File(file) = object else { return None };
        let db = db_of(ctx, set);
        let info = db.files.get(file)?;
        return Some((info.guest_name.clone(), db.file_data(file), origin(ctx, set, file)));
    }
    let scratch = ctx.shared.borrow_mut().heap.alloc(24)?;
    let _ = memory.write_bytes(scratch, &[0; 24]);
    let found = (|| {
        if !succeeded(program_call(memory, file, FIRST_METHOD, &[u64::from(scratch), u64::from(scratch + 8)])) {
            return None;
        }
        let (at, length) = (memory.read_ptr(scratch)?, memory.read_u32(scratch + 8)?.min(1 << 16));
        let key = if length == 0 { Vec::new() } else { memory.read_bytes_at(at, length as usize)? };
        if !succeeded(program_call(memory, file, SECOND_METHOD, &[u64::from(scratch + 16)])) {
            return None;
        }
        let loader = memory.read_ptr(scratch + 16).filter(|&l| l != 0)?;
        let found = if let Some((Object::Loader, _)) = object_in(ctx, loader) {
            let (file, set) = local_key(&key);
            let db = db_of(ctx, set);
            db.files.get(file).map(|info| (info.guest_name.clone(), db.file_data(file), Origin::Local))
        } else if seen.iter().any(|f| matches!(&f.2, Origin::Program { loader: l, key: k } if *l == loader && *k == key)) {
            None
        } else {
            read_through_loader(ctx, memory, loader, &key).map(|bytes| (file_name(&bytes, index), std::sync::Arc::new(bytes), Origin::Program { loader, key }))
        };
        release(ctx, memory, loader);
        found
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    found
}

/// IDWriteFactory::CreateCustomFontCollection's work: the program's
/// collection loader's enumerator for `key` (CreateEnumeratorFromKey),
/// each file it gives (MoveNext, GetCurrentFontFile) read once, and a new
/// set of them all. The set's number, or the program's failure.
fn custom_collection(ctx: &ApiContext, memory: &mut dyn GuestMemory, factory: u32, loader: u64, key: u64, size: u32) -> Result<usize, u64> {
    const MOST_FILES: usize = 4096;
    let scratch = ctx.shared.borrow_mut().heap.alloc(16).ok_or(E_FAIL)?;
    let _ = memory.write_bytes(scratch, &[0; 16]);
    let result = (|| {
        let made = program_call(memory, loader, FIRST_METHOD, &[u64::from(factory), key, u64::from(size), u64::from(scratch)]);
        if !succeeded(made) {
            return Err(made.map_or(E_FAIL, u64::from));
        }
        let enumerator = memory.read_ptr(scratch).filter(|&e| e != 0).ok_or(E_FAIL)?;
        let mut files: Vec<(String, std::sync::Arc<Vec<u8>>, Origin)> = Vec::new();
        let mut failed = None;
        while files.len() < MOST_FILES {
            let _ = memory.write_bytes(scratch + 8, &[0; 8]);
            if !succeeded(program_call(memory, enumerator, FIRST_METHOD, &[u64::from(scratch + 8)])) || memory.read_u32(scratch + 8) == Some(0) {
                break;
            }
            let _ = memory.write_bytes(scratch, &[0; 8]);
            let got = program_call(memory, enumerator, SECOND_METHOD, &[u64::from(scratch)]);
            if !succeeded(got) {
                failed = Some(got.map_or(E_FAIL, u64::from));
                break;
            }
            let file = memory.read_ptr(scratch).unwrap_or(0);
            if file == 0 {
                continue;
            }
            if let Some(found) = file_of(ctx, memory, file, files.len(), &files) {
                // A file given twice is read once.
                let same = files.iter().any(|f| std::sync::Arc::ptr_eq(&f.1, &found.1) || (found.2 != Origin::Local && f.2 == found.2));
                if !same {
                    files.push(found);
                }
            }
            release(ctx, memory, file);
        }
        release(ctx, memory, enumerator);
        if let Some(error) = failed {
            return Err(error);
        }
        if trace() {
            eprintln!("[dwrite] custom collection of {} files: {:?}", files.len(), files.iter().map(|f| (&f.0, f.1.len())).collect::<Vec<_>>());
        }
        Ok(add_set(ctx, files))
    })();
    ctx.shared.borrow_mut().heap.free(scratch);
    result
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
    let size = memory.ptr_size();
    let table = if source == 0 { 0 } else { memory.read_ptr(source).unwrap_or(0) as u32 };
    let method = if table == 0 { 0 } else { memory.read_ptr(table + GET_TEXT_AT_POSITION * size).unwrap_or(0) };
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
        memory.call_guest_at(method, &[source as u64, at as u64, out as u64, out as u64 + 8]);
        let (va, count) = (memory.read_ptr(out).unwrap_or(0) as u32, memory.read_u32(out + 8).unwrap_or(0));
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

/// The size of DWRITE_COLOR_GLYPH_RUN1 (DWRITE_COLOR_GLYPH_RUN and the
/// format and measuring mode after it) for pointers of `ps` bytes: 96
/// for 64-bit programs, 72 for 32-bit ones.
fn colour_run_size(ps: u32) -> u32 {
    colour_run_base(ps) + 8
}

/// The size of DWRITE_COLOR_GLYPH_RUN: a DWRITE_GLYPH_RUN, the
/// description's pointer, the origin, a DWRITE_COLOR_F and a UINT16
/// palette index, padded to a pointer: 88 or 64.
fn colour_run_base(ps: u32) -> u32 {
    (glyph_run_size(ps) + ps + 26).div_ceil(ps) * ps
}

/// The size of DWRITE_GLYPH_RUN: the face, a FLOAT, a count, three
/// pointers, two UINT32s: 48 or 32.
fn glyph_run_size(ps: u32) -> u32 {
    4 * ps + 16
}

/// IDWriteFactory2::TranslateColorGlyphRun (#369): (x, y, run,
/// description, measuring mode, transform, palette, &enumerator). The
/// run's glyphs broken into colour runs (`colr::translate`), laid out in
/// one block as DWRITE_COLOR_GLYPH_RUN1s with their arrays after them,
/// for an enumerator to hand out. Glyphs go at their natural places (the
/// transform is not applied: it changes only GDI-measured ones).
fn translate_colour_run(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u64 {
    let origin = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
    let arm64 = memory.is_arm64();
    let at = |position: usize| a.get(if arm64 { position - 2 } else { position }).copied().unwrap_or(0) as u32;
    let (run, measuring, palette, out) = (at(3), at(5), at(7), at(8));
    put_ptr(memory, out, 0);
    let ps = memory.ptr_size();
    let field = |memory: &mut dyn GuestMemory, offset: u32| memory.read_u32(run.wrapping_add(offset)).unwrap_or(0);
    let face_va = memory.read_ptr(run).unwrap_or(0);
    let em = f32::from_bits(field(memory, ps));
    let count = field(memory, ps + 4).min(1 << 16);
    let pointer = |memory: &mut dyn GuestMemory, offset: u32| memory.read_ptr(run.wrapping_add(offset)).unwrap_or(0) as u32;
    let (indices, advances_at, offsets_at) = (pointer(memory, ps + 8), pointer(memory, 2 * ps + 8), pointer(memory, 3 * ps + 8));
    let (sideways, bidi) = (field(memory, 4 * ps + 8), field(memory, 4 * ps + 12));
    let Some((Object::Face(face, _), set)) = object_in(ctx, face_va) else { return E_INVALIDARG };
    if run == 0 || (count > 0 && indices == 0) {
        return E_INVALIDARG;
    }
    let db = db_of(ctx, set);
    let data = face_data(ctx, &db, face);
    let (Some(colr_table), Some(cpal)) = (data.table(b"COLR"), data.table(b"CPAL")) else { return DWRITE_E_NOCOLOR };
    if !is_colour(&data) {
        return DWRITE_E_NOCOLOR;
    }
    if palette >= u32::from(colr::palettes(cpal).map_or(0, |p| p.0)) {
        return E_INVALIDARG;
    }
    let bytes = memory.read_bytes(indices, count as usize * 2).unwrap_or_default();
    let glyphs: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let floats = |memory: &mut dyn GuestMemory, at: u32, n: usize| -> Vec<f32> {
        memory.read_bytes(at, n * 4).unwrap_or_default().chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
    };
    let advances: Vec<f32> = if advances_at != 0 {
        floats(memory, advances_at, glyphs.len())
    } else {
        let scale = em / f32::from(data.units_per_em.max(1));
        let coords = coords_of(ctx, face_va as u32, &data);
        glyphs.iter().map(|&g| data.glyph_metrics_at(g, &coords)[if sideways != 0 { 4 } else { 1 }] as f32 * scale).collect()
    };
    let offsets: Vec<(f32, f32)> = if offsets_at != 0 { floats(memory, offsets_at, glyphs.len() * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect() } else { Vec::new() };
    let Some(runs) = colr::translate(&glyphs, &advances, &offsets, bidi & 1 != 0, sideways != 0, |g| colr::layers(colr_table, g)) else {
        if trace() {
            eprintln!("[dwrite] TranslateColorGlyphRun {glyphs:?}: no colour glyphs");
        }
        return DWRITE_E_NOCOLOR;
    };
    // The runs, then each one's advances, offsets and glyphs.
    let stride = colour_run_size(ps);
    let arrays: u32 = runs.iter().map(|r| (r.glyphs.len() as u32 * 14).next_multiple_of(4)).sum();
    let size = stride * runs.len() as u32 + arrays;
    let block = ctx.shared.borrow_mut().heap.alloc(size.max(1)).unwrap_or(0);
    if block == 0 {
        return 0x8007_000E; // E_OUTOFMEMORY
    }
    let mut bytes = vec![0u8; size as usize];
    let mut array = stride * runs.len() as u32;
    let base = colour_run_base(ps);
    let outline = outline_format(&data);
    for (i, r) in runs.iter().enumerate() {
        let n = r.glyphs.len() as u32;
        let (advances, offsets, glyphs) = (array, array + 4 * n, array + 12 * n);
        let mut put = |offset: u32, value: &[u8]| {
            let at = offset as usize;
            bytes[at..at + value.len()].copy_from_slice(value);
        };
        for (j, &advance) in r.advances.iter().enumerate() {
            put(advances + 4 * j as u32, &advance.to_le_bytes());
        }
        for (j, &(x, y)) in r.offsets.iter().enumerate() {
            put(offsets + 8 * j as u32, &[x.to_le_bytes(), y.to_le_bytes()].concat());
        }
        for (j, &glyph) in r.glyphs.iter().enumerate() {
            put(glyphs + 2 * j as u32, &glyph.to_le_bytes());
        }
        array += (n * 14).next_multiple_of(4);
        let s = i as u32 * stride;
        let pointer = |value: u64| if ps == 8 { value.to_le_bytes().to_vec() } else { (value as u32).to_le_bytes().to_vec() };
        put(s, &pointer(face_va));
        put(s + ps, &em.to_le_bytes());
        put(s + ps + 4, &n.to_le_bytes());
        put(s + ps + 8, &pointer(u64::from(block + glyphs)));
        put(s + 2 * ps + 8, &pointer(u64::from(block + advances)));
        put(s + 3 * ps + 8, &pointer(u64::from(block + offsets)));
        put(s + 4 * ps + 8, &sideways.to_le_bytes());
        put(s + 4 * ps + 12, &bidi.to_le_bytes());
        // No description: it would be of the original run's text.
        let g = s + glyph_run_size(ps) + ps;
        put(g, &(origin.0 + r.origin.0).to_le_bytes());
        put(g + 4, &(origin.1 + r.origin.1).to_le_bytes());
        let colour = if r.entry == colr::FOREGROUND { None } else { colr::colour(cpal, palette as u16, r.entry) };
        let colour: Vec<u8> = colour.unwrap_or_default().iter().flat_map(|v| v.to_le_bytes()).collect();
        put(g + 8, &colour);
        put(g + 24, &r.entry.to_le_bytes());
        put(s + base, &(if r.layer { FORMAT_COLR } else { outline }).to_le_bytes());
        put(s + base + 4, &measuring.to_le_bytes());
    }
    let _ = memory.write_bytes(block, &bytes);
    if trace() {
        eprintln!("[dwrite] TranslateColorGlyphRun {} glyphs: {} colour runs", glyphs.len(), runs.len());
    }
    let enumerator = new_object(ctx, memory, set, Object::ColorRuns { block, count: runs.len() as u32, stride, current: None });
    put_ptr(memory, out, enumerator);
    S_OK
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<ApiOutcome> {
    // What the callee removes: nothing for x64 and ARM64 code, the stack
    // slots for 32-bit code (`stdcall`).
    let count = if memory.ptr_size() == 4 { arg_count32(name).unwrap_or(0) } else { 10 };
    let arg = |i: usize| a.get(i).copied().unwrap_or(0);
    let p = |i: usize| arg(i) as u32;
    let ok = |value: u64| Some(ApiOutcome::wide(value, count));
    if name == "DWriteCreateFactory" {
        // (type, iid, &factory)
        let factory = singleton(ctx, memory, SYSTEM, Object::Factory);
        put_ptr(memory, p(2), factory);
        return ok(S_OK);
    }
    let rest = name.strip_prefix("DW_")?;
    let (kind_name, method) = rest.split_once('_')?;
    let this = p(0);
    let Some((object_here, set)) = object_in(ctx, this.into()) else {
        return ok(E_INVALIDARG);
    };
    // The fonts this object's indices are into.
    let fonts_of_set = db_of(ctx, set);
    let db: &FontDb = &fonts_of_set;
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
            let refs = shared.ext.get_mut::<State>().objects.get_mut(&this).map(|(_, r, _)| {
                if method == "AddRef" {
                    *r += 1;
                } else {
                    *r = r.saturating_sub(1);
                }
                *r
            });
            // A colour run enumerator's runs go with its last reference
            // (a program translates a run for each colour glyph it draws).
            if let (Some(0), Object::ColorRuns { block, .. }) = (refs, &object_here) {
                shared.ext.get_mut::<State>().objects.remove(&this);
                shared.heap.free(*block);
                shared.heap.free(this);
                return ok(0);
            }
            return ok(refs.unwrap_or(0).max(1) as u64);
        }
        _ => {}
    }
    match (object_here, method) {
        // ── Factory ──
        (Object::Factory, "GetSystemFontCollection") => {
            let collection = singleton(ctx, memory, set, Object::Collection);
            put_ptr(memory, p(1), collection);
            ok(S_OK)
        }
        (Object::Factory, "CreateFontFileReference") => {
            // (path, &time, &file): a file of the fonts folder, else the
            // file at the path (a program's own fonts: Firefox's bundled
            // Twemoji Mozilla), read once into a set of its own.
            let path = String::from_utf16_lossy(&unicode::read_wstr(memory, p(1)));
            let name = path.rsplit(['\\', '/']).next().unwrap_or("").to_uppercase();
            if let Some(file) = db.files.iter().position(|f| f.guest_name == name) {
                let object = new_object(ctx, memory, SYSTEM, Object::File(file));
                put_ptr(memory, p(3), object);
                return ok(S_OK);
            }
            // Firefox makes its bundled-fonts collection again and again
            // (nine times in a minute): the file is read once.
            let known = ctx.shared.borrow().ext.get::<State>().paths.get(&path.to_uppercase()).copied();
            if let Some(known) = known {
                let object = new_object(ctx, memory, known, Object::File(0));
                put_ptr(memory, p(3), object);
                return ok(S_OK);
            }
            let bytes = crate::win32::crt::host_path_in(ctx, path.as_bytes())
                .and_then(|host| crate::win32::slow::blocking(ctx, || std::fs::read(host).ok()));
            match bytes {
                Some(bytes) => {
                    let key = path.to_uppercase();
                    let added = add_set(ctx, vec![(path, std::sync::Arc::new(bytes), Origin::Local)]);
                    ctx.shared.borrow_mut().ext.get_mut::<State>().paths.insert(key, added);
                    let object = new_object(ctx, memory, added, Object::File(0));
                    put_ptr(memory, p(3), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, p(3), 0);
                    ok(DWRITE_E_FILENOTFOUND)
                }
            }
        }
        (Object::Factory, "CreateCustomFontFileReference") => {
            // (key, key size, loader, &file): the program's loader must be
            // registered (or be OTW's local one). Its file is read through
            // it now, into a set of its own.
            let (key, size, loader, out) = (arg(1), p(2).min(1 << 16), arg(3), p(4));
            put_ptr(memory, out, 0);
            let key = if size == 0 { Vec::new() } else { memory.read_bytes_at(key, size as usize).unwrap_or_default() };
            if let Some((Object::Loader, _)) = object_in(ctx, loader) {
                let (file, of) = local_key(&key);
                let object = new_object(ctx, memory, of, Object::File(file));
                put_ptr(memory, out, object);
                return ok(S_OK);
            }
            if loader == 0 || !ctx.shared.borrow().ext.get::<State>().file_loaders.contains(&loader) {
                return ok(E_INVALIDARG);
            }
            let bytes = read_through_loader(ctx, memory, loader, &key).unwrap_or_default();
            let added = add_set(ctx, vec![(file_name(&bytes, 0), std::sync::Arc::new(bytes), Origin::Program { loader, key })]);
            let object = new_object(ctx, memory, added, Object::File(0));
            put_ptr(memory, out, object);
            ok(S_OK)
        }
        (Object::Factory, "CreateCustomFontCollection") => {
            // (loader, key, key size, &collection)
            let (loader, key, size, out) = (arg(1), arg(2), p(3).min(1 << 16), p(4));
            put_ptr(memory, out, 0);
            if loader == 0 || !ctx.shared.borrow().ext.get::<State>().collection_loaders.contains(&loader) {
                return ok(E_INVALIDARG);
            }
            match custom_collection(ctx, memory, this, loader, key, size) {
                Ok(added) => {
                    let collection = singleton(ctx, memory, added, Object::Collection);
                    put_ptr(memory, out, collection);
                    ok(S_OK)
                }
                Err(error) => ok(error),
            }
        }
        (Object::Factory, "CreateFontFace") => {
            // (type, file count, files, index, simulations, &face): the
            // face of the file's set.
            let first = memory.read_ptr(p(3)).unwrap_or(0);
            let Some((Object::File(file), of)) = object_in(ctx, first) else { return ok(E_INVALIDARG) };
            let fonts = db_of(ctx, of);
            match fonts.faces.iter().position(|f| f.file == file && f.index == p(4)) {
                Some(face) => {
                    let object = face_object(ctx, memory, of, face, p(5));
                    put_ptr(memory, p(6), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, p(6), 0);
                    ok(DWRITE_E_FILEFORMAT)
                }
            }
        }
        (Object::Factory, "CreateRenderingParams" | "CreateMonitorRenderingParams") => {
            let out = if method == "CreateRenderingParams" { p(1) } else { p(2) };
            let params = new_object(ctx, memory, set, Object::Params { gamma: 1.8, contrast: 0.5, cleartype: 1.0, geometry: 1, mode: 5 });
            put_ptr(memory, out, params);
            ok(S_OK)
        }
        (Object::Factory, "CreateCustomRenderingParams") => {
            // (gamma, contrast, cleartype level: XMM1-3, S0-2 or stack
            // slots, geometry, mode, &params)
            let arm64 = memory.is_arm64();
            let (geometry, mode, out) = if arm64 { (p(1), p(2), p(3)) } else { (p(4), p(5), p(6)) };
            let params = Object::Params {
                gamma: float_arg(memory, a, 1, 0),
                contrast: float_arg(memory, a, 2, 1),
                cleartype: float_arg(memory, a, 3, 2),
                geometry,
                mode,
            };
            let object = new_object(ctx, memory, set, params);
            put_ptr(memory, out, object);
            ok(S_OK)
        }
        (Object::Factory, "RegisterFontFileLoader" | "UnregisterFontFileLoader" | "RegisterFontCollectionLoader" | "UnregisterFontCollectionLoader") => {
            // (loader): kept, with a reference, until unregistered. OTW's
            // own local loader is registered already.
            let loader = arg(1);
            if loader == 0 {
                return ok(E_INVALIDARG);
            }
            let ours = object_in(ctx, loader).is_some();
            let files = method.ends_with("FontFileLoader");
            let registered = {
                let shared = ctx.shared.borrow();
                let state = shared.ext.get::<State>();
                ours || (if files { &state.file_loaders } else { &state.collection_loaders }).contains(&loader)
            };
            if method.starts_with("Register") {
                if registered {
                    return ok(DWRITE_E_ALREADYREGISTERED);
                }
                program_call(memory, loader, ADD_REF, &[]);
                let mut shared = ctx.shared.borrow_mut();
                let list = if files { &mut shared.ext.get_mut::<State>().file_loaders } else { &mut shared.ext.get_mut::<State>().collection_loaders };
                list.push(loader);
                return ok(S_OK);
            }
            if !registered || ours {
                return ok(E_INVALIDARG);
            }
            {
                let mut shared = ctx.shared.borrow_mut();
                let list = if files { &mut shared.ext.get_mut::<State>().file_loaders } else { &mut shared.ext.get_mut::<State>().collection_loaders };
                list.retain(|&l| l != loader);
            }
            program_call(memory, loader, RELEASE, &[]);
            ok(S_OK)
        }
        (Object::Factory, "GetGdiInterop") => {
            let interop = singleton(ctx, memory, SYSTEM, Object::Interop);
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
            match analyse(ctx, memory, p(1), 1.0, p(2), p(3), origin) {
                Some(Object::Analysis { rendered, aliased }) => {
                    let aliased = aliased || p(6) == 1;
                    let object = new_object(ctx, memory, set, Object::Analysis { rendered, aliased });
                    put_ptr(memory, out, object);
                    ok(S_OK)
                }
                _ => ok(E_INVALIDARG),
            }
        }
        (Object::Factory, "TranslateColorGlyphRun") => ok(translate_colour_run(ctx, memory, a)),
        (Object::Factory, "GetSystemFontFallback") => {
            let fallback = singleton(ctx, memory, SYSTEM, Object::Fallback);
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
            let font = face.map_or(0, |face| new_object(ctx, memory, set, Object::Font(face)));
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
            let ppd = float_arg(memory, a, 2, 0);
            let origin = if arm64 {
                (f32::from_bits(memory.xmm(1) as u32), f32::from_bits(memory.xmm(2) as u32))
            } else {
                (f32_at(arg(6)), f32_at(arg(7)))
            };
            let (transform, mode, out) = if arm64 { (p(2), p(3), p(5)) } else { (p(3), p(4), p(8)) };
            match analyse(ctx, memory, p(1), ppd, transform, mode, origin) {
                Some(analysis) => {
                    let object = new_object(ctx, memory, set, analysis);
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
            let family = new_object(ctx, memory, set, Object::Family(p(1) as usize));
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
        (Object::Collection, "GetFontFromFontFace") => match object_in(ctx, arg(1)) {
            Some((Object::Face(face, _), of)) if of == set => {
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            _ => {
                put_ptr(memory, p(2), 0);
                ok(DWRITE_E_NOFONT)
            }
        },
        // ── Families and lists ──
        (Object::Family(_) | Object::FontList(_), "GetFontCollection") => {
            let collection = singleton(ctx, memory, set, Object::Collection);
            put_ptr(memory, p(1), collection);
            ok(S_OK)
        }
        (Object::Family(family), "GetFontCount") => ok(db.families[family].faces.len() as u64),
        (Object::FontList(faces), "GetFontCount") => ok(faces.len() as u64),
        (Object::Family(family), "GetFont") => match db.families[family].faces.get(p(1) as usize) {
            Some(&face) => {
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::FontList(faces), "GetFont") => match faces.get(p(1) as usize) {
            Some(&face) => {
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(E_INVALIDARG),
        },
        (Object::Family(family), "GetFamilyNames") => {
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), db.families[family].name.clone())]));
            put_ptr(memory, p(1), strings);
            ok(S_OK)
        }
        (Object::Family(family), "GetFirstMatchingFont") => match db.best_match(family, p(1), p(2), p(3)) {
            Some(face) => {
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, p(4), font);
                ok(S_OK)
            }
            None => ok(DWRITE_E_NOFONT),
        },
        (Object::Family(family), "GetMatchingFonts") => {
            let mut faces = db.families[family].faces.clone();
            let best = db.best_match(family, p(1), p(2), p(3));
            faces.sort_by_key(|&f| Some(f) != best);
            let list = new_object(ctx, memory, set, Object::FontList(faces));
            put_ptr(memory, p(4), list);
            ok(S_OK)
        }
        // ── Fonts ──
        (Object::Font(face), "GetFontFamily") => {
            let family = new_object(ctx, memory, set, Object::Family(family_of(db, face)));
            put_ptr(memory, p(1), family);
            ok(S_OK)
        }
        // A variable font's instance: its weight and width axes' values.
        (Object::Face(face, _), "GetWeight" | "GetStretch") if ctx.shared.borrow().ext.get::<State>().instances.contains_key(&this) => {
            let data = face_data(ctx, db, face);
            let values = axis_values(ctx, this, &data);
            let tag = if method == "GetWeight" { b"wght" } else { b"wdth" };
            let value = data.axes().iter().zip(&values).find(|(a, _)| &a.tag == tag).map(|(_, &v)| v);
            ok(match (method, value) {
                ("GetWeight", Some(weight)) => weight.round().clamp(1.0, 999.0) as u64,
                (_, Some(width)) => u64::from(crate::win32::fontvar::stretch_of_width(width)),
                ("GetWeight", None) => db.faces[face].weight as u64,
                _ => db.faces[face].stretch as u64,
            })
        }
        (Object::Font(face) | Object::Face(face, _), "GetWeight") => ok(db.faces[face].weight as u64),
        (Object::Font(face) | Object::Face(face, _), "GetStretch") => ok(db.faces[face].stretch as u64),
        (Object::Font(face) | Object::Face(face, _), "GetStyle") => ok(db.faces[face].style as u64),
        (Object::Font(face) | Object::Face(face, _), "IsSymbolFont") => ok(u64::from(db.faces[face].symbol)),
        (Object::Font(face) | Object::Face(face, _), "GetFaceNames") => {
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), db.faces[face].face_name.clone())]));
            put_ptr(memory, p(1), strings);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetInformationalStrings") => {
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
                    let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), text)]));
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
            let _ = memory.write_bytes(p(1), &font_metrics(&described(ctx, db, this, face)));
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetMetrics1") => {
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let bytes = font_metrics1(&described(ctx, db, this, face), data.table(b"head"), data.table(b"OS/2"), |tag| metric_delta(&data, &coords, tag));
            let _ = memory.write_bytes(p(1), &bytes);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetPanose") => {
            // DWRITE_PANOSE: the OS/2 table's ten bytes.
            let data = face_data(ctx, db, face);
            let panose = data.table(b"OS/2").and_then(|t| t.get(32..42)).map(<[u8]>::to_vec).unwrap_or_else(|| vec![0; 10]);
            let _ = memory.write_bytes(p(1), &panose);
            ok(S_OK)
        }
        (Object::Font(face) | Object::Face(face, _), "GetUnicodeRanges") => {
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
        (Object::Font(face) | Object::Face(face, _), "IsMonospacedFont") => {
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
            let object = face_object(ctx, memory, set, face, 0);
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
        (Object::Face(face, _), "GetType") => ok(if is_collection_file(db, db.faces[face].file) { 2 } else { 1 }),
        (Object::Face(face, _), "GetFiles") => {
            put32(memory, p(1), 1);
            if p(2) != 0 {
                let file = new_object(ctx, memory, set, Object::File(db.faces[face].file));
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
            let coords = coords_of(ctx, this, &data);
            // The GDI-compatible form's advance widths are GDI's (its
            // heights and side bearings are still the design's).
            let gdi = (method != "GetDesignGlyphMetrics").then(|| {
                let (em, ppd) = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
                (em * if ppd > 0.0 { ppd } else { 1.0 }, p(int_at(memory, 4, 2)) != 0, coords.iter().all(|&c| c == 0.0))
            });
            // A piece of the program's glyphs at a time: its count, up to
            // 4 Gi, made 28 bytes each before anything was read (#350).
            const PIECE: u32 = 4096;
            for first in (0..count).step_by(PIECE as usize) {
                let n = (count - first).min(PIECE);
                let Some(glyphs) = memory.read_bytes(indices.wrapping_add(first * 2), n as usize * 2) else { break };
                let mut bytes = Vec::with_capacity(n as usize * 28);
                for chunk in glyphs.chunks_exact(2) {
                    let glyph = u16::from_le_bytes([chunk[0], chunk[1]]);
                    let mut metrics = data.glyph_metrics_at(glyph, &coords);
                    if let Some((ppem, natural, fitted)) = gdi {
                        let design = metrics[1];
                        metrics[1] = gdi_advance(&data, glyph, design, ppem, natural, fitted);
                        // The side bearings and heights as Windows
                        // measures them at that size (#967), at the
                        // font's own instance.
                        let gdi_box = gdi_advance_pixels(&data, glyph, design, ppem, natural, fitted).filter(|_| fitted).and_then(|(pixels, whole)| gdi_box(&data, glyph, whole, pixels));
                        if let Some([left, top, right, bottom]) = gdi_box {
                            (metrics[0], metrics[2], metrics[3], metrics[5]) = (left, right, top, bottom);
                        }
                    }
                    for value in metrics {
                        bytes.extend_from_slice(&value.to_le_bytes());
                    }
                }
                if memory.write_bytes(out.wrapping_add(first * 28), &bytes).is_none() {
                    break;
                }
            }
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphRunOutline") => {
            // (em size: XMM1/S0, indices, advances, offsets, count, sideways,
            // right to left, sink)
            let arm64 = memory.is_arm64();
            let em = float_arg(memory, a, 1, 0);
            let (indices, advances, offsets, count, rtl, sink) = if arm64 {
                (p(1), p(2), p(3), p(4).min(4096), p(6) != 0, p(7))
            } else {
                (p(2), p(3), p(4), p(5).min(4096), p(7) != 0, p(8))
            };
            if sink == 0 || indices == 0 {
                return ok(E_INVALIDARG);
            }
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let scale = em / data.units_per_em as f32;
            let mut figures = Vec::new();
            let mut pen = 0.0f32;
            for i in 0..count {
                let glyph = memory.read_bytes(indices + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap_or(0);
                let advance = if advances != 0 {
                    f32::from_bits(memory.read_u32(advances + i * 4).unwrap_or(0))
                } else {
                    data.advance_at(glyph, &coords) as f32 * scale
                };
                let (dx, dy) = if offsets != 0 {
                    (f32::from_bits(memory.read_u32(offsets + i * 8).unwrap_or(0)), f32::from_bits(memory.read_u32(offsets + i * 8 + 4).unwrap_or(0)))
                } else {
                    (0.0, 0.0)
                };
                // Right to left, the pen goes left: each glyph is drawn
                // left of where the previous one began.
                let x = if rtl { -(pen + advance) - dx } else { pen + dx };
                figures.extend(outline_figures(&data.outline_at(glyph, &coords), |fx, fy| (x + fx * scale, -dy - fy * scale)));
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
            match font_table(ctx, memory, set, db, face, &tag) {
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
            let _ = memory.write_bytes(out, &font_metrics(&described(ctx, db, this, face)));
            ok(S_OK)
        }
        // ── IDWriteFontFace1 to IDWriteFontFace5 (#358) ──
        (Object::Face(face, _), "GetGdiCompatibleMetrics1") => {
            // (em size, pixels per dip, transform, &metrics1)
            let out = p(int_at(memory, 4, 2));
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let bytes = font_metrics1(&described(ctx, db, this, face), data.table(b"head"), data.table(b"OS/2"), |tag| metric_delta(&data, &coords, tag));
            let _ = memory.write_bytes(out, &bytes);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetCaretMetrics") => {
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let mut caret = caret_metrics(data.table(b"hhea"));
            if data.table(b"hhea").is_some_and(|t| t.len() >= 24) {
                for (value, tag) in caret.iter_mut().zip([b"hcrs", b"hcrn", b"hcof"]) {
                    *value = (i32::from(*value) + metric_delta(&data, &coords, tag)).clamp(-0x8000, 0x7FFF) as i16;
                }
            }
            let bytes: Vec<u8> = caret.iter().flat_map(|v| v.to_le_bytes()).collect();
            let _ = memory.write_bytes(p(1), &bytes);
            ok(0)
        }
        (Object::Face(face, _), "GetDesignGlyphAdvances") => {
            // (count, indices, &advances, sideways): advance widths, or
            // heights sideways, in design units.
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let at = if p(4) != 0 { 4 } else { 1 };
            per_glyph(memory, p(2), p(1), p(3), 4, |g, _| data.glyph_metrics_at(g, &coords)[at].to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGdiCompatibleGlyphAdvances") => {
            // (em size, pixels per dip, transform, natural, sideways,
            // count, indices, &advances)
            let (em, ppd) = (float_arg(memory, a, 1, 0), float_arg(memory, a, 2, 1));
            let at = |position: usize| p(int_at(memory, position, 2));
            let (natural, sideways, count, indices, out) = (at(4) != 0, at(5) != 0, at(6), at(7), at(8));
            let data = face_data(ctx, db, face);
            let coords = coords_of(ctx, this, &data);
            let (metric, ppem) = (if sideways { 4 } else { 1 }, em * if ppd > 0.0 { ppd } else { 1.0 });
            let fitted = !sideways && coords.iter().all(|&c| c == 0.0);
            per_glyph(memory, indices, count, out, 4, |g, _| {
                gdi_advance(&data, g, data.glyph_metrics_at(g, &coords)[metric], ppem, natural, fitted).to_le_bytes().to_vec()
            });
            ok(S_OK)
        }
        (Object::Face(face, _), "GetKerningPairAdjustments") => {
            // (count, indices, &adjustments): each glyph's kerning with the
            // next; the last's 0.
            let data = face_data(ctx, db, face);
            let kern = data.table(b"kern").unwrap_or(&[]);
            per_glyph(memory, p(2), p(1), p(3), 4, |g, next| next.map_or(0, |n| kern_adjustment(kern, g, n)).to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(face, _), "HasKerningPairs") => {
            let data = face_data(ctx, db, face);
            let kern = data.table(b"kern").unwrap_or(&[]);
            ok(u64::from(kern_subtables(kern).iter().any(|&(_, count)| count > 0)))
        }
        (Object::Face(..), "GetRecommendedRenderingMode1") => {
            // (em size, dpi x, dpi y, transform, sideways, threshold,
            // measuring mode, &mode)
            let out = p(int_at(memory, 8, 3));
            put32(memory, out, 5); // NATURAL_SYMMETRIC
            ok(S_OK)
        }
        (Object::Face(..), "GetRecommendedRenderingMode2" | "GetRecommendedRenderingMode3") => {
            // (em size, dpi x, dpi y, transform, sideways, threshold,
            // measuring mode, params, &mode, &grid fit): grid fitting
            // for the GDI measuring modes only.
            let at = |position: usize| p(int_at(memory, position, 3));
            let (measuring, mode, grid) = (at(7), at(9), at(10));
            put32(memory, mode, 5); // NATURAL_SYMMETRIC
            put32(memory, grid, if measuring == 0 { 1 } else { 2 }); // DISABLED, ENABLED
            ok(S_OK)
        }
        (Object::Face(..), "GetVerticalGlyphVariants") => {
            // (count, nominal, &vertical): no vertical forms (no GSUB
            // 'vert' lookups are applied): each glyph is its own.
            per_glyph(memory, p(2), p(1), p(3), 2, |g, _| g.to_le_bytes().to_vec());
            ok(S_OK)
        }
        (Object::Face(..), "HasVerticalGlyphVariants") => ok(0),
        // Colour glyphs (#369): COLR layers coloured from CPAL palettes.
        (Object::Face(face, _), "IsColorFont") => ok(u64::from(is_colour(&face_data(ctx, db, face)))),
        (Object::Face(face, _), "GetColorPaletteCount" | "GetPaletteEntryCount") => {
            let data = face_data(ctx, db, face);
            let (palettes, entries) = data.table(b"CPAL").and_then(colr::palettes).unwrap_or((0, 0));
            ok(u64::from(if method == "GetColorPaletteCount" { palettes } else { entries }))
        }
        (Object::Face(face, _), "GetPaletteEntries") => {
            // (palette, first entry, count, &DWRITE_COLOR_F entries)
            let data = face_data(ctx, db, face);
            let Some(cpal) = data.table(b"CPAL") else { return ok(DWRITE_E_NOCOLOR) };
            let (palettes, entries) = colr::palettes(cpal).unwrap_or((0, 0));
            if p(1) >= u32::from(palettes) {
                return ok(DWRITE_E_NOCOLOR);
            }
            if u64::from(p(2)) + u64::from(p(3)) > u64::from(entries) {
                return ok(E_INVALIDARG);
            }
            let bytes: Vec<u8> = (p(2)..p(2) + p(3))
                .flat_map(|e| colr::colour(cpal, p(1) as u16, e as u16).unwrap_or_default())
                .flat_map(f32::to_le_bytes)
                .collect();
            let _ = memory.write_bytes(p(4), &bytes);
            ok(S_OK)
        }
        // A reference to the face (and its instance), and its font
        // resource.
        (Object::Face(face, simulations), "GetFontFaceReference") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let reference = reference_object(ctx, memory, set, face, simulations, values);
            put_ptr(memory, p(1), reference);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetFontResource") => {
            let resource = new_object(ctx, memory, set, Object::Resource(face));
            put_ptr(memory, p(1), resource);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetFamilyNames") => {
            let name = db.families.get(family_of(db, face)).map_or_else(|| db.faces[face].family.clone(), |f| f.name.clone());
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, p(1), strings);
            ok(S_OK)
        }
        (Object::Face(face, _), "HasCharacter") => ok(u64::from(face_data(ctx, db, face).glyph_index(p(1)) != 0)),
        // Every font is on the machine: nothing is downloaded.
        (Object::Face(..), "IsCharacterLocal" | "IsGlyphLocal") => ok(1),
        (Object::Face(..), "AreCharactersLocal" | "AreGlyphsLocal") => {
            put32(memory, p(4), 1);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphImageFormats") => ok(u64::from(image_formats(&face_data(ctx, db, face)))),
        (Object::Face(face, _), "GetGlyphImageFormatsOfGlyph") => {
            // (glyph, first ppem, last ppem, &formats)
            let formats = glyph_image_formats(&face_data(ctx, db, face), p(1) as u16);
            put32(memory, p(4), formats);
            ok(S_OK)
        }
        (Object::Face(face, _), "GetGlyphImageData") => {
            // (glyph, ppem, format, &data, &context). Only SVG and bitmap
            // data: outlines and COLR layers are E_INVALIDARG, as is more
            // than one format; a glyph without the format has empty data.
            // DWRITE_GLYPH_IMAGE_DATA: a pointer, three UINT32s, a size
            // and four points.
            let size = if memory.ptr_size() == 8 { 64 } else { 56 };
            if p(4) != 0 {
                let _ = memory.write_bytes(p(4), &vec![0; size]);
            }
            put_ptr(memory, p(5), 0);
            let format = p(3);
            if format.count_ones() != 1 || format & (FORMAT_TRUETYPE | FORMAT_CFF | FORMAT_COLR) != 0 {
                return ok(E_INVALIDARG);
            }
            let data = face_data(ctx, db, face);
            let document = data.table(b"SVG ").and_then(|t| colr::svg_document(t, p(1) as u16));
            if let (FORMAT_SVG, Some((offset, length, id)), true) = (format, document, p(4) != 0) {
                if let Some((table, _)) = font_table(ctx, memory, set, db, face, b"SVG ") {
                    // The document, in design units: its em is the font's.
                    let ps = memory.ptr_size();
                    let upem = u32::from(data.units_per_em);
                    put_ptr(memory, p(4), table + offset as u32);
                    for (at, value) in [(0, length as u32), (4, id as u32), (8, upem), (12, upem), (16, upem)] {
                        put32(memory, p(4) + ps + at, value);
                    }
                    put_ptr(memory, p(5), table + offset as u32);
                }
            }
            ok(S_OK)
        }
        (Object::Face(..), "ReleaseGlyphImageData") => ok(0),
        // ── Variable fonts' axes and instances (#374) ──
        (Object::Face(face, _) | Object::Reference(face, _) | Object::Resource(face), "GetFontAxisValueCount" | "GetFontAxisCount") => {
            ok(face_data(ctx, db, face).axes().len() as u64)
        }
        (Object::Face(face, _) | Object::Resource(face), "HasVariations") => {
            ok(u64::from(face_data(ctx, db, face).axes().iter().any(|a| a.min < a.max)))
        }
        (Object::Face(face, _) | Object::Reference(face, _) | Object::Resource(face), "GetFontAxisValues" | "GetDefaultFontAxisValues") => {
            // (&values, count): DWRITE_FONT_AXIS_VALUEs, a tag and a FLOAT,
            // in the font's axis order: the face's own (a resource's:
            // its defaults).
            let data = face_data(ctx, db, face);
            let axes = data.axes();
            if (p(2) as usize) < axes.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let values = if kind == Kind::Resource { axes.iter().map(|a| a.default).collect() } else { axis_values(ctx, this, &data) };
            let bytes: Vec<u8> = axes.iter().zip(&values).flat_map(|(a, v)| [axis_tag(a.tag).to_le_bytes(), v.to_le_bytes()].concat()).collect();
            let _ = memory.write_bytes(p(1), &bytes);
            ok(S_OK)
        }
        (Object::Resource(face), "GetFontAxisRanges") => {
            // (&ranges, count): DWRITE_FONT_AXIS_RANGEs, a tag, the
            // minimum and the maximum.
            let axes = face_data(ctx, db, face).axes();
            if (p(2) as usize) < axes.len() {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let bytes: Vec<u8> = axes.iter().flat_map(|a| [axis_tag(a.tag).to_le_bytes(), a.min.to_le_bytes(), a.max.to_le_bytes()].concat()).collect();
            let _ = memory.write_bytes(p(1), &bytes);
            ok(S_OK)
        }
        (Object::Resource(face), "GetFontAxisAttributes") => {
            // DWRITE_FONT_AXIS_ATTRIBUTES_VARIABLE (1) for an axis with a
            // range, HIDDEN (2) for one fvar hides.
            let axes = face_data(ctx, db, face).axes();
            ok(axes.get(p(1) as usize).map_or(0, |a| u64::from(a.min < a.max) | if a.hidden { 2 } else { 0 }))
        }
        // Named values of an axis: STAT's (#392).
        (Object::Resource(face), "GetAxisValueNameCount") => ok(axis_value_names(&face_data(ctx, db, face), p(1)).len() as u64),
        (Object::Resource(face), "GetAxisNames") => {
            // (axis, &names): the axis's name from the font's name table.
            let data = face_data(ctx, db, face);
            let axes = data.axes();
            let Some(axis) = axes.get(p(1) as usize) else {
                put_ptr(memory, p(2), 0);
                return ok(E_INVALIDARG);
            };
            let name = data
                .tables
                .get(b"name")
                .and_then(|&table| fonts::name_string(&data.data, table, axis.name_id))
                .unwrap_or_else(|| String::from_utf8_lossy(&axis.tag).into_owned());
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, p(2), strings);
            ok(S_OK)
        }
        (Object::Resource(face), "GetAxisValueNames") => {
            // (axis, value, &range, &names): the value's range
            // (DWRITE_FONT_AXIS_RANGE: the axis's tag, the minimum and
            // the maximum; one value's from it to it) and its name.
            let data = face_data(ctx, db, face);
            let Some(value) = axis_value_names(&data, p(1)).into_iter().nth(p(2) as usize) else {
                if p(3) != 0 {
                    let _ = memory.write_bytes(p(3), &[0; 12]);
                }
                put_ptr(memory, p(4), 0);
                return ok(E_INVALIDARG);
            };
            if p(3) != 0 {
                let range = [axis_tag(value.tag).to_le_bytes(), value.min.to_le_bytes(), value.max.to_le_bytes()].concat();
                let _ = memory.write_bytes(p(3), &range);
            }
            let name = data.tables.get(b"name").and_then(|&table| fonts::name_string(&data.data, table, value.name_id)).unwrap_or_default();
            let strings = new_object(ctx, memory, set, Object::Strings(vec![("en-us".into(), name)]));
            put_ptr(memory, p(4), strings);
            ok(S_OK)
        }
        // ── Font resources and face references (#369) ──
        (Object::Resource(face) | Object::Reference(face, _), "GetFontFile") => {
            let file = new_object(ctx, memory, set, Object::File(db.faces[face].file));
            put_ptr(memory, p(1), file);
            ok(S_OK)
        }
        (Object::Resource(face) | Object::Reference(face, _), "GetFontFaceIndex") => ok(db.faces[face].index as u64),
        (Object::Resource(face), "CreateFontFace" | "CreateFontFaceReference") => {
            // (simulations, axis values, count, &face or &reference): the
            // instance at the values asked for, the rest the defaults.
            let axes = face_data(ctx, db, face).axes();
            let values = asked_values(memory, p(2), p(3), &axes);
            let object = if method == "CreateFontFace" {
                instance_object(ctx, memory, set, face, p(1), values)
            } else {
                reference_object(ctx, memory, set, face, p(1), values)
            };
            put_ptr(memory, p(4), object);
            ok(S_OK)
        }
        (Object::Reference(face, simulations), "CreateFontFace" | "CreateFontFace1") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let object = instance_object(ctx, memory, set, face, simulations, values);
            put_ptr(memory, p(1), object);
            ok(S_OK)
        }
        (Object::Reference(face, _), "CreateFontFaceWithSimulations") => {
            let values = ctx.shared.borrow().ext.get::<State>().instances.get(&this).cloned().unwrap_or_default();
            let object = instance_object(ctx, memory, set, face, p(1), values);
            put_ptr(memory, p(2), object);
            ok(S_OK)
        }
        (Object::Reference(face, simulations), "Equals") => {
            let same = matches!(object_in(ctx, arg(1)), Some((Object::Reference(f, s), of)) if f == face && s == simulations && of == set)
                && same_instance(ctx, this, p(1));
            ok(u64::from(same))
        }
        (Object::Reference(_, simulations), "GetSimulations") => ok(u64::from(simulations)),
        (Object::Reference(face, _), "GetLocalFileSize" | "GetFileSize") => ok(db.files.get(db.faces[face].file).map_or(0, |f| f.size)),
        (Object::Reference(..), "GetFileTime") => {
            let _ = memory.write_u64(p(1), 0x01D0_0000_0000_0000);
            ok(S_OK)
        }
        // Every font is on the machine: DWRITE_LOCALITY_LOCAL, nothing to
        // download.
        (Object::Reference(..), "GetLocality") => ok(2),
        (Object::Reference(..), "EnqueueFontDownloadRequest" | "EnqueueCharacterDownloadRequest" | "EnqueueGlyphDownloadRequest" | "EnqueueFileFragmentDownloadRequest") => ok(S_OK),
        // ── Colour glyph runs (#369) ──
        (Object::ColorRuns { count, .. }, "MoveNext") => {
            let mut shared = ctx.shared.borrow_mut();
            let next = match shared.ext.get_mut::<State>().objects.get_mut(&this) {
                Some((Object::ColorRuns { current, .. }, ..)) => {
                    let next = current.map_or(0, |c| c.saturating_add(1)).min(count);
                    *current = Some(next);
                    next
                }
                _ => count,
            };
            drop(shared);
            put32(memory, p(1), u32::from(next < count));
            ok(S_OK)
        }
        (Object::ColorRuns { block, count, stride, current }, "GetCurrentRun" | "GetCurrentRun1") => match current {
            Some(index) if index < count => {
                put_ptr(memory, p(1), block + index * stride);
                ok(S_OK)
            }
            _ => {
                put_ptr(memory, p(1), 0);
                ok(E_NOT_VALID_STATE)
            }
        },
        (Object::Face(face, simulations), "Equals") => {
            let same = matches!(object_in(ctx, arg(1)), Some((Object::Face(f, s), of)) if f == face && s == simulations && of == set)
                && same_instance(ctx, this, p(1));
            ok(u64::from(same))
        }
        // ── Files, the loader, streams ──
        (Object::File(file), "GetReferenceKey") => {
            // The program's key for a file of its loader's; else the local
            // loader's: the file's index and its set's.
            let key = match origin(ctx, set, file) {
                Origin::Program { key, .. } => key,
                Origin::Local => [(file as u32).to_le_bytes(), (set as u32).to_le_bytes()].concat(),
            };
            let block = ctx.shared.borrow_mut().heap.alloc((key.len() as u32).max(1)).unwrap_or(0);
            let _ = memory.write_bytes(block, &key);
            put_ptr(memory, p(1), block);
            put32(memory, p(2), key.len() as u32);
            ok(S_OK)
        }
        (Object::File(file), "GetLoader") => {
            let loader = match origin(ctx, set, file) {
                Origin::Program { loader, .. } => {
                    program_call(memory, loader, ADD_REF, &[]);
                    loader
                }
                Origin::Local => u64::from(singleton(ctx, memory, SYSTEM, Object::Loader)),
            };
            let _ = memory.write_ptr(p(1), loader);
            ok(S_OK)
        }
        (Object::File(file), "Analyze") => {
            // Faces of the file, not its variable fonts' named instances.
            let faces = db.faces.iter().filter(|f| f.file == file && f.instance.is_empty()).count() as u32;
            let collection = is_collection_file(db, file);
            put32(memory, p(1), u32::from(faces > 0));
            put32(memory, p(2), if collection { 3 } else { 2 }); // TRUETYPE(_COLLECTION) file type
            put32(memory, p(3), if collection { 2 } else { 1 });
            put32(memory, p(4), faces);
            ok(S_OK)
        }
        (Object::Loader, _) if p(1) == 0 => ok(E_INVALIDARG),
        (Object::Loader, "CreateStreamFromKey") => {
            let key = memory.read_bytes(p(1), p(2).min(8) as usize).unwrap_or_default();
            let (file, of) = local_key(&key);
            let stream = new_object(ctx, memory, of, Object::Stream(file));
            put_ptr(memory, p(3), stream);
            ok(S_OK)
        }
        (Object::Loader, "GetFilePathLengthFromKey" | "GetFilePathFromKey") => {
            let key = memory.read_bytes(p(1), p(2).min(8) as usize).unwrap_or_default();
            let (file, of) = local_key(&key);
            let fonts = db_of(ctx, of);
            let Some(info) = fonts.files.get(file) else { return ok(E_INVALIDARG) };
            // A file of a path the program named has that path.
            let path = if of == SYSTEM { wide(&format!("C:\\WINDOWS\\FONTS\\{}", info.guest_name)) } else { wide(&info.guest_name) };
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
            let base = file_view(ctx, memory, set, db, file);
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
                if memory.ptr_size() == 4 {
                    // In EAX, for the vtable entry's code to put on the
                    // x87 stack (`RESULT_FLOAT_THIS`).
                    return Some(ApiOutcome::new(value.to_bits(), count));
                }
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
            let side = |a: i32, b: i32| (i64::from(b) - i64::from(a)).max(0) as usize;
            let (w, h) = (side(left, right), side(top, bottom));
            if w.saturating_mul(h).saturating_mul(channels) > p(4) as usize {
                return ok(E_NOT_SUFFICIENT_BUFFER);
            }
            let wanted = (p(1) == 0) == aliased;
            let width = (rendered.right - rendered.left).max(0) as usize;
            // The program's buffer zeroed in place, then the rendered
            // rows written into it one at a time: the bounds are the
            // program's, up to its buffer of 4 GiB (#350).
            if memory.fill_bytes(p(3), 0, w * h * channels).is_none() {
                return ok(E_INVALIDARG);
            }
            if wanted {
                let two_level = if aliased { aliased_coverage(&rendered.coverage, width) } else { Vec::new() };
                let (left, top) = (i64::from(left), i64::from(top));
                let (r_left, r_top) = (i64::from(rendered.left), i64::from(rendered.top));
                let rows = i64::from(rendered.bottom - rendered.top).max(0);
                // The columns of the bounds the rendered ones cover.
                let x_from = (r_left - left).max(0);
                let x_to = (r_left + width as i64 - left).min(w as i64);
                for sy in 0..rows {
                    let y = sy + r_top - top;
                    if y < 0 || y >= h as i64 || x_from >= x_to {
                        continue;
                    }
                    let mut row = Vec::with_capacity((x_to - x_from) as usize * channels);
                    for x in x_from..x_to {
                        let sx = (left + x - r_left) as usize;
                        let at = sy as usize * width + sx;
                        let value = if aliased { two_level[at] } else { rendered.coverage[at] };
                        row.extend(core::iter::repeat_n(value, channels));
                    }
                    let at = (y as usize * w + x_from as usize) * channels;
                    let _ = memory.write_bytes(p(3).wrapping_add(at as u32), &row);
                }
            }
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
                let font = new_object(ctx, memory, set, Object::Font(face));
                put_ptr(memory, p(2), font);
                ok(S_OK)
            }
            None => ok(DWRITE_E_NOFONT),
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
                    let object = face_object(ctx, memory, set, face, 0);
                    put_ptr(memory, p(2), object);
                    ok(S_OK)
                }
                None => {
                    put_ptr(memory, p(2), 0);
                    ok(E_FAIL)
                }
            }
        }
        (Object::Interop, "ConvertFontToLOGFONT") => match object_in(ctx, arg(1)) {
            Some((Object::Font(face), of)) => {
                let db = db_of(ctx, of);
                let family = db.families[family_of(&db, face)].name.clone();
                logfont(memory, p(2), &db.faces[face], &family);
                put32(memory, p(3), 1);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        (Object::Interop, "ConvertFontFaceToLOGFONT") => match object_in(ctx, arg(1)) {
            Some((Object::Face(face, _), of)) => {
                let db = db_of(ctx, of);
                let family = db.families[family_of(&db, face)].name.clone();
                logfont(memory, p(2), &db.faces[face], &family);
                ok(S_OK)
            }
            _ => ok(E_INVALIDARG),
        },
        // ── Text analysis (#439) ──
        (Object::Factory, "CreateTextAnalyzer") => {
            let analyzer = singleton(ctx, memory, SYSTEM, Object::Analyzer);
            put_ptr(memory, p(1), analyzer);
            ok(S_OK)
        }
        (Object::Factory, "CreateNumberSubstitution") => {
            // (method, locale, ignore user override, &substitution)
            if p(1) > 4 || p(2) == 0 {
                put_ptr(memory, p(4), 0);
                return ok(E_INVALIDARG);
            }
            let substitution = new_object(ctx, memory, SYSTEM, Object::NumberSubstitution { method: p(1) });
            put_ptr(memory, p(4), substitution);
            ok(S_OK)
        }
        (Object::Analyzer, method) if analyzer::implemented(method) => ok(analyzer::call(ctx, memory, method, a)),
        (_, method) => {
            if trace() || crate::win32::stub_missing() {
                eprintln!("[dwrite] {kind_name}.{method} is not implemented");
            }
            if matches!(method, "CreateTextAnalyzer" | "CreateTextFormat" | "CreateTextLayout") {
                put_ptr(memory, p(if method == "CreateTextAnalyzer" { 1 } else { 2 }), 0);
            }
            ok(E_NOTIMPL)
        }
    }
}

/// Coverage made two-level for an aliased texture (DWRITE_TEXTURE_ALIASED_1x1):
/// a pixel half covered or more is on. Outlines are not hinted, so a stem
/// thinner than a pixel can fall across two rows (or columns) and cover
/// neither's half: Segoe UI's crossbar of "T" at 9 points (Selawik's, 0.94
/// of a pixel) vanished, and Firefox's "New Tab" read "New 1ab". As a
/// rasterizer's dropout control does, the pixel of such a pair that holds
/// more of the stem (the first of two equal ones) is on.
fn aliased_coverage(coverage: &[u8], width: usize) -> Vec<u8> {
    let height = if width == 0 { 0 } else { coverage.len() / width };
    let at = |x: usize, y: usize, dx: isize, dy: isize| -> u32 {
        let (x, y) = (x as isize + dx, y as isize + dy);
        if x < 0 || y < 0 || x >= width as isize || y >= height as isize {
            0
        } else {
            u32::from(coverage[y as usize * width + x as usize])
        }
    };
    // `v` in a line of five (above to below, or left to right): the
    // stronger of a pair neither of which is half covered, that together
    // cover three quarters of a pixel or more, with little on either side
    // (a thin stem across the line, not a run along it).
    let thin = |v: u32, other: u32, outside: [u32; 2]| other < 128 && v + other >= 192 && outside.iter().all(|&o| o < 64);
    let dropout = |[b2, b1, v, a1, a2]: [u32; 5]| (thin(v, a1, [b1, a2]) && v >= a1) || (thin(v, b1, [b2, a1]) && v > b1);
    (0..height * width)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let v = u32::from(coverage[i]);
            let column = [-2, -1, 0, 1, 2].map(|d| at(x, y, 0, d));
            let row = [-2, -1, 0, 1, 2].map(|d| at(x, y, d, 0));
            let on = v >= 128 || (v >= 64 && (dropout(column) || dropout(row)));
            if on { 255 } else { 0 }
        })
        .collect()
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
        let (head, length) = font_table(&ctx, &mut memory, SYSTEM, &db, 0, b"head").expect("a head table");
        assert_eq!(crate::win32::slow::take_released(), [true], "read and parsed without the lock");
        assert!(crate::kernel::lock::holding());
        assert_eq!(memory.read_bytes(head, length as usize).unwrap(), db.face_data(0).table(b"head").unwrap());
        // Parsed once, for every process: the next table needs no work.
        let (cmap, _) = font_table(&ctx, &mut memory, SYSTEM, &db, 0, b"cmap").expect("a cmap table");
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
        let object = face_object(&ctx, &mut memory, SYSTEM, face, 0) as u64;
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
        let copies = ctx.shared.borrow().ext.get::<State>().tables.len();
        // Released, then asked for again: the same copy, nothing new.
        assert_eq!(call(&mut memory, "DW_Face_ReleaseFontTable", &[object, context as u64]), 0);
        assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
        assert_eq!(get(&mut memory, b"head"), (data, size, context, 1));
        assert_eq!(ctx.shared.borrow().ext.get::<State>().tables.len(), copies);
        assert_eq!(memory.read_bytes(data, size as usize).unwrap(), table);
        // A table the face has not: none, and nothing copied.
        assert_eq!(get(&mut memory, b"zzzz"), (0, 0, 0, 0));
        assert_eq!(ctx.shared.borrow().ext.get::<State>().tables.len(), copies);
    }

    #[test]
    fn glyph_metrics_are_made_a_piece_at_a_time() {
        // #350: GetDesignGlyphMetrics made count * 28 bytes before reading
        // a glyph; it goes 4096 glyphs at a time, and all of them land.
        let (ctx, mut memory) = crate::win32::nt6::testing::x64();
        let db = fonts::db();
        let Some(face) = (0..db.faces.len()).next() else { return };
        let object = face_object(&ctx, &mut memory, SYSTEM, face, 0) as u64;
        let (indices, out, count) = (0x10_0000u64, 0x20_0000u64, 5000u64);
        let _ = memory.write_bytes(indices as u32 + 2 * 4999, &3u16.to_le_bytes());
        let hr = super::call(&ctx, &mut memory, "DW_Face_GetDesignGlyphMetrics", &[object, indices, count, out, 0]).and_then(|o| o.wide).unwrap();
        assert_eq!(hr, S_OK);
        let data = db.face_data(face);
        let want = |glyph: u16| data.glyph_metrics(glyph).iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
        assert_eq!(memory.read_bytes(out as u32, 28).unwrap(), want(0));
        assert_eq!(memory.read_bytes(out as u32 + 4096 * 28, 28).unwrap(), want(0));
        assert_eq!(memory.read_bytes(out as u32 + 4999 * 28, 28).unwrap(), want(3));
    }

    #[test]
    fn font_metrics1_extend_the_metrics_with_the_box_and_scripts() {
        let Some(face) = fonts::db().faces.first() else { return };
        let mut head = vec![0u8; 54];
        head[36..44].copy_from_slice(&[0xFF, 0x9C, 0xFF, 0x38, 0x03, 0xE8, 0x04, 0x00]); // -100, -200, 1000, 1024
        let mut os2 = vec![0u8; 64];
        os2[10..12].copy_from_slice(&650u16.to_be_bytes()); // subscript x size
        os2[62..64].copy_from_slice(&0x80u16.to_be_bytes());
        let bytes = font_metrics1(face, Some(&head), Some(&os2), |_| 0);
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
            self.memory.ptr_size()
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
        // A run with no font face of OTW's: no colour runs.
        let _ = memory.write_u64(0x500, 0xEE);
        assert_eq!(call(&mut memory, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x400, 0, 0, 0, 0, 0x500]), E_INVALIDARG);
        assert_eq!(memory.read_u64(0x500), Some(0));
    }

    /// OTW's committed set of fonts.
    fn committed_fonts() -> FontDb {
        let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts");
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

    // ── 32-bit programs (#207) ──

    use crate::win32::nt6::testing::Sparse;

    /// A 32-bit program's call through the system call interface, as its
    /// vtable's thunk makes it: the result and the stack slots removed.
    fn call32(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> (u32, usize) {
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let import = ImportName::ByName(name.into());
        let count = SystemCalls::arg_count(ctx, "DWrite.dll", &import).unwrap_or_else(|| panic!("{name}: no 32-bit implementation"));
        assert_eq!(count, args.len(), "{name}'s stack slots");
        let outcome = SystemCalls::call(ctx, memory, "DWrite.dll", &import, &Args::narrow(args), 0).unwrap_or_else(|| panic!("{name}: not handled"));
        (outcome.value, outcome.arg_count)
    }

    const OK: u32 = S_OK as u32;

    #[test]
    fn every_method_has_its_32_bit_stack_slots() {
        // stdcall: the callee removes `this` and its arguments, so each
        // count must be the prototype's exactly (the 64-bit path's 10 for
        // all would wreck a 32-bit caller's stack).
        for name in entry_names() {
            assert!(arg_count32(&name).is_some(), "{name}");
        }
        for (name, slots) in [
            ("DWriteCreateFactory", 3),
            ("DW_Factory_QueryInterface", 3),
            ("DW_Factory_Release", 1),
            ("DW_Factory_GetSystemFontCollection", 3),
            ("DW_Factory_CreateFontFace", 7),
            ("DW_Factory_CreateCustomRenderingParams", 7),
            ("DW_Factory_CreateGlyphRunAnalysis", 9),
            ("DW_Factory_CreateGlyphRunAnalysis2", 10),
            ("DW_Collection_FindFamilyName", 4),
            ("DW_Family_GetFirstMatchingFont", 5),
            ("DW_Font_GetInformationalStrings", 4),
            ("DW_Font_GetMetrics", 2),
            ("DW_Strings_GetString", 4),
            ("DW_Face_TryGetFontTable", 6),
            ("DW_Face_GetGlyphRunOutline", 9),
            ("DW_Face_GetGdiCompatibleGlyphMetrics", 9),
            ("DW_Loader_GetFilePathFromKey", 5),
            // Two UINT64s by value: two slots each.
            ("DW_Stream_ReadFileFragment", 7),
            ("DW_Params_GetGamma", 1),
            ("DW_Interop_ConvertFontToLOGFONT", 4),
            ("DW_Fallback_MapCharacters", 12),
        ] {
            assert_eq!(arg_count32(name), Some(slots), "{name}");
            let import = crate::kernel::pe::ImportName::ByName(name.into());
            assert_eq!(crate::win32::arg_count("dwrite.dll", &import), Some(slots), "{name} through the 32-bit tables");
        }
        assert_eq!(arg_count32("DW_Factory_NoSuchMethod"), None);
        assert_eq!(arg_count32("DW_Params_GetFiles"), None);
    }

    #[test]
    fn a_64_bit_argument_takes_two_slots() {
        assert_eq!(widen32("DW_Stream_ReadFileFragment", &[0x10, 0x20, 0x34, 0x1, 0x8, 0, 0x30]), [0x10, 0x20, 0x1_0000_0034, 0x8, 0x30]);
        assert_eq!(widen32("DW_Face_GetMetrics", &[0x10, 0x20]), [0x10, 0x20]);
    }

    #[test]
    fn a_32_bit_program_walks_the_system_font_collection() {
        // What Firefox's gfxDWriteFontList does first: the factory, the
        // system collection, each family's names and fonts, a font's
        // face and its tables. Objects hold a 4-byte vtable pointer, the
        // vtables 4-byte entries, and every pointer written is 4 bytes.
        let db = fonts::db();
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let _ = m.write_bytes(0x100, &[0xEE; 64]);
        assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]), (OK, 3));
        let factory = m.read_u32(0x100).unwrap();
        assert_ne!(factory, 0);
        assert_eq!(m.read_u32(0x104), Some(0xEEEE_EEEE), "a 4-byte pointer");
        let vtable = ctx.shared.borrow().ext.get::<State>().vtables[&Kind::Factory];
        assert_eq!(m.read_u32(factory), Some(vtable));
        assert_eq!(call32(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, 0x104, 0]), (OK, 3));
        let collection = m.read_u32(0x104).unwrap();
        assert_eq!(m.read_u32(0x108), Some(0xEEEE_EEEE));
        let (families, _) = call32(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]);
        assert_eq!(families as usize, db.families.len());
        assert!(families > 0);
        assert_eq!(call32(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, 0, 0x108]), (OK, 3));
        let family = m.read_u32(0x108).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_Family_GetFamilyNames", &[family, 0x10C]), (OK, 2));
        let names = m.read_u32(0x10C).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_Strings_GetStringLength", &[names, 0, 0x110]), (OK, 3));
        let length = m.read_u32(0x110).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x400, length + 1]), (OK, 4));
        assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x400), db.families[0].name);
        assert_eq!(call32(&ctx, &mut m, "DW_Family_GetFont", &[family, 0, 0x114]), (OK, 3));
        let font = m.read_u32(0x114).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_Font_GetMetrics", &[font, 0x500]), (OK, 2));
        assert_eq!(m.read_bytes(0x500, 2).unwrap(), db.faces[db.families[0].faces[0]].units_per_em.to_le_bytes());
        assert_eq!(call32(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x118]), (OK, 2));
        let face = m.read_u32(0x118).unwrap();
        // (tag, &data, &size, &context, &exists)
        let tag = u32::from_le_bytes(*b"head");
        assert_eq!(call32(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, tag, 0x120, 0x124, 0x128, 0x12C]), (OK, 6));
        let (data, size, exists) = (m.read_u32(0x120).unwrap(), m.read_u32(0x124).unwrap(), m.read_u32(0x12C).unwrap());
        assert_eq!((exists, m.read_u32(0x128).unwrap()), (1, data), "four bytes each, none over the next");
        assert_eq!(size, 54);
        assert_eq!(call32(&ctx, &mut m, "DW_Face_ReleaseFontTable", &[face, data]), (0, 2));
        // The GDI interop's LOGFONT of the font.
        assert_eq!(call32(&ctx, &mut m, "DW_Factory_GetGdiInterop", &[factory, 0x130]), (OK, 2));
        let interop = m.read_u32(0x130).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_Interop_ConvertFontToLOGFONT", &[interop, font, 0x600, 0x134]), (OK, 4));
        assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x600 + 28), db.families[0].name);
    }

    #[test]
    fn a_32_bit_files_stream_takes_its_64_bit_arguments_in_two_slots() {
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let db = fonts::db();
        let file = db.files.iter().position(|f| f.embedded.is_some()).expect("the caption font");
        let stream = new_object(&ctx, &mut m, SYSTEM, Object::Stream(file));
        // The file's copy in the process (a Sparse memory maps nothing).
        ctx.shared.borrow_mut().ext.get_mut::<State>().file_views.insert((SYSTEM, file), 0x10000);
        // (&start, offset, size, &context): seven slots removed.
        assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 0, 8, 0, 0x104]), (OK, 7));
        assert_eq!(m.read_u32(0x100), Some(0x10004));
        let past = db.files[file].size as u32;
        assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, past, 0, 8, 0, 0x104]), (E_FAIL as u32, 7));
        // The high half counts: 4 GiB on is past the end.
        assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 1, 8, 0, 0x104]), (E_FAIL as u32, 7));
        assert_eq!(call32(&ctx, &mut m, "DW_Stream_ReadFileFragment", &[stream, 0x100, 4, 0, 8, 1, 0x104]), (E_FAIL as u32, 7));
        assert_eq!(call32(&ctx, &mut m, "DW_Stream_GetFileSize", &[stream, 0x200]), (OK, 2));
        assert_eq!(m.read_u64(0x200), Some(db.files[file].size));
    }

    #[test]
    fn a_32_bit_glyph_run_has_4_byte_pointers() {
        // DWRITE_GLYPH_RUN: fontFace, fontEmSize, glyphCount,
        // glyphIndices, glyphAdvances, glyphOffsets at 0, 4, 8, 12, 16, 20.
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let db = fonts::db();
        let face_index = (0..db.faces.len()).find(|&f| db.face_data(f).glyph_index(u32::from('H')) != 0).expect("a font with an H");
        let face = face_object(&ctx, &mut m, SYSTEM, face_index, 0);
        let glyph = db.face_data(face_index).glyph_index(u32::from('H'));
        let _ = m.write_u32(0x300, face);
        let _ = m.write_u32(0x304, 32.0f32.to_bits());
        let _ = m.write_u32(0x308, 1);
        let _ = m.write_u32(0x30C, 0x340);
        let _ = m.write_bytes(0x340, &glyph.to_le_bytes());
        let analysis = analyse(&ctx, &mut m, 0x300, 1.0, 0, 5, (0.0, 0.0));
        let Some(Object::Analysis { rendered, .. }) = analysis else { panic!("no analysis") };
        assert!(rendered.right > rendered.left, "an H 32 DIPs high has ink");
        assert!(rendered.bottom - rendered.top > 10, "{}..{}", rendered.top, rendered.bottom);
    }

    #[test]
    fn a_32_bit_programs_floats_come_on_the_stack_and_go_back_in_eax() {
        // (gamma, contrast, cleartype level, geometry, mode, &params): the
        // FLOATs in their own stack slots.
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]);
        let factory = m.read_u32(0x100).unwrap();
        let args = [factory, 2.2f32.to_bits(), 0.75f32.to_bits(), 0.5f32.to_bits(), 2, 3, 0x200];
        assert_eq!(call32(&ctx, &mut m, "DW_Factory_CreateCustomRenderingParams", &args), (OK, 7));
        let params = m.read_u32(0x200).unwrap();
        // The bits in EAX, for the vtable entry's code to load onto the
        // x87 stack; `this` removed.
        assert_eq!(call32(&ctx, &mut m, "DW_Params_GetGamma", &[params]), (2.2f32.to_bits(), 1));
        assert_eq!(call32(&ctx, &mut m, "DW_Params_GetEnhancedContrast", &[params]), (0.75f32.to_bits(), 1));
        assert_eq!(call32(&ctx, &mut m, "DW_Params_GetClearTypeLevel", &[params]), (0.5f32.to_bits(), 1));
        assert_eq!(call32(&ctx, &mut m, "DW_Params_GetPixelGeometry", &[params]), (2, 1));
        assert_eq!(call32(&ctx, &mut m, "DW_Params_GetRenderingMode", &[params]), (3, 1));
        assert!(native32("DW_Params_GetGamma").is_some());
        assert!(native32("DW_Params_GetPixelGeometry").is_none());
    }

    #[test]
    fn the_float_getters_code_calls_its_system_call_and_returns_with_ret_4() {
        let code = RESULT_FLOAT_THIS;
        // The call's target is the closing jmp.
        let call_end = 9;
        let displacement = i32::from_le_bytes(code[5..9].try_into().unwrap()) as usize;
        assert_eq!(call_end + displacement, code.len() - 5);
        assert_eq!(code[call_end + displacement], 0xE9);
        assert_eq!(&code[code.len() - 8..code.len() - 5], &[0xC2, 0x04, 0x00], "ret 4: the caller's `this`");
    }

    #[cfg(feature = "emulator")]
    #[test]
    fn a_float_getter_leaves_its_result_on_the_x87_stack() {
        use unicorn_engine::{unicorn_const::{Arch, Mode}, Prot, RegisterX86 as Reg, Unicorn};
        const CODE: u64 = 0x10000;
        const THUNK: u64 = 0x18000;
        const RETURN: u64 = 0x18800;
        const DATA: u64 = 0x20000;
        const STACK: u64 = 0x40000;
        let mut uc = Unicorn::new(Arch::X86, Mode::MODE_32).unwrap();
        for (base, size) in [(CODE, 0x10000), (DATA, 0x1000), (STACK, 0x1000)] {
            uc.mem_map(base, size, Prot::ALL).unwrap();
        }
        let native = native32("DW_Params_GetGamma").unwrap();
        uc.mem_write(CODE, &crate::kernel::syscall::placed(native, CODE, THUNK)).unwrap();
        // The system call: 2.5 in EAX, its copy of `this` removed.
        let mut thunk = vec![0xB8];
        thunk.extend(2.5f32.to_bits().to_le_bytes());
        thunk.extend([0xC2, 0x04, 0x00]);
        uc.mem_write(THUNK, &thunk).unwrap();
        // The caller: fstp dword [DATA]; hlt.
        let mut after = vec![0xD9, 0x1D];
        after.extend((DATA as u32).to_le_bytes());
        after.push(0xF4);
        uc.mem_write(RETURN, &after).unwrap();
        let sp = STACK + 0x800;
        let mut frame = (RETURN as u32).to_le_bytes().to_vec();
        frame.extend(0x1234u32.to_le_bytes());
        uc.mem_write(sp, &frame).unwrap();
        uc.reg_write(Reg::ESP, sp).unwrap();
        let _ = uc.emu_start(CODE, 0, 0, 1000);
        let mut bytes = [0u8; 4];
        uc.mem_read(DATA, &mut bytes).unwrap();
        assert_eq!(f32::from_le_bytes(bytes), 2.5);
        assert_eq!(uc.reg_read(Reg::ESP).unwrap(), sp + 8, "the return address and `this` removed");
    }

    #[test]
    fn a_32_bit_geometry_sink_gets_the_start_point_in_two_slots() {
        let (ctx, memory) = crate::win32::nt6::testing::x86();
        let mut sink = Sink { memory, calls: Vec::new() };
        // The sink at 0x100, its 4-byte vtable at 0x200; methods "at" their
        // slot numbers.
        let _ = sink.write_u32(0x100, 0x200);
        for slot in 0..10u32 {
            let _ = sink.write_u32(0x200 + slot * 4, slot);
        }
        let figure = Figure { start: (1.5, 2.5), segments: vec![Segment::Line((3.0, 4.0))] };
        feed_sink(&ctx, &mut sink, 0x100, &[figure]);
        let slots: Vec<u32> = sink.calls.iter().map(|c| c.0).collect();
        assert_eq!(slots, [3, 5, 6, 8]);
        assert_eq!(sink.calls[1].1, [0x100, u64::from(1.5f32.to_bits()), u64::from(2.5f32.to_bits()), 0], "x and y, one slot each");
    }

    #[test]
    fn a_64_bit_programs_sink_and_source_above_4_gib_are_called_at_their_whole_address() {
        // #271: their methods were called at the low 32 bits of their
        // addresses.
        use crate::win32::nt6::testing::{x64, Calls, HIGH};
        let (ctx, sparse) = x64();
        let mut memory = Calls::new(sparse);
        let (object, table) = (0x100u32, 0x200u32);
        memory.write_u64(object, u64::from(table)).unwrap();
        for slot in 0..9 {
            memory.write_u64(table + slot * 8, HIGH + u64::from(slot) * 0x10).unwrap();
        }
        // SetFillMode (3) of a sink given no figures.
        feed_sink(&ctx, &mut memory, object, &[]);
        assert_eq!(memory.calls, vec![(HIGH + 0x30, vec![0x100, 1])]);
        // GetTextAtPosition (3) of a source: no text.
        memory.calls.clear();
        assert!(analysis_text(&ctx, &mut memory, object, 0, 10).is_empty());
        assert_eq!(memory.calls.len(), 1);
        assert_eq!(memory.calls[0].0, HIGH + 0x30);
    }

    // ── Custom font collections (#249) ──

    /// A program's own DirectWrite loaders, as Firefox's are: a font
    /// collection loader whose enumerator gives font files, the files
    /// (IDWriteFontFile objects of the program's, or OTW's own), and a
    /// font file loader whose streams hand out the fonts' bytes. Its COM
    /// objects live in `memory`; their methods are "at" addresses that
    /// `call_guest_at` recognises, with every call noted.
    struct Program {
        memory: Sparse,
        /// The fonts' bytes, by the program's key (one byte).
        fonts: Vec<Vec<u8>>,
        /// What the enumerator gives, in order: a program file (by key)
        /// or an object of OTW's.
        files: Vec<Given>,
        position: usize,
        /// Each call: the method and its arguments after `this`.
        calls: Vec<(&'static str, Vec<u64>)>,
        /// References taken (AddRef) and given back (Release), by object.
        refs: HashMap<u64, i32>,
        /// A method made to fail, with its HRESULT.
        fail: Option<(&'static str, u32)>,
    }

    #[derive(Clone, Copy)]
    enum Given {
        Key(u8),
        Ours(u64),
    }

    /// Where the program's objects are: each is its vtable's address, a
    /// key byte after it; methods are at METHODS + kind * 0x100 + slot.
    const COLLECTION_LOADER: u32 = 0x1_0000;
    const ENUMERATOR: u32 = 0x1_1000;
    const FILE_LOADER: u32 = 0x1_2000;
    const STREAM: u32 = 0x1_3000;
    /// The program's font files: FILES + key * 0x100.
    const FILES: u32 = 0x1_4000;
    const VTABLES: u32 = 0x2_0000;
    const METHODS: u64 = 0x7000_0000;
    /// Where a stream's fragments are, and where keys are kept.
    const FRAGMENTS: u32 = 0x4000_0000;
    const KEYS: u32 = 0x3_0000;

    const KINDS_OF_PROGRAM: [(&str, u32, &[&str]); 5] = [
        ("collection loader", COLLECTION_LOADER, &["CreateEnumeratorFromKey"]),
        ("enumerator", ENUMERATOR, &["MoveNext", "GetCurrentFontFile"]),
        ("file loader", FILE_LOADER, &["CreateStreamFromKey"]),
        ("stream", STREAM, &["ReadFileFragment", "ReleaseFileFragment", "GetFileSize", "GetLastWriteTime"]),
        ("file", FILES, &["GetReferenceKey", "GetLoader", "Analyze"]),
    ];

    impl Program {
        fn new(ptr_size: u32, fonts: Vec<Vec<u8>>, files: Vec<Given>) -> Self {
            let mut program = Program { memory: Sparse::new(ptr_size), fonts, files, position: 0, calls: Vec::new(), refs: HashMap::new(), fail: None };
            for (kind, (_, at, _)) in KINDS_OF_PROGRAM.iter().enumerate() {
                let table = VTABLES + kind as u32 * 0x100;
                for slot in 0..8u32 {
                    let _ = program.memory.write_ptr(table + slot * ptr_size, METHODS + kind as u64 * 0x100 + u64::from(slot));
                }
                let count = if *at == FILES { 4 } else { 1 };
                for key in 0..count {
                    let _ = program.memory.write_ptr(at + key * 0x100, u64::from(table));
                    let _ = program.memory.write_bytes(KEYS + key, &[key as u8]);
                }
            }
            program
        }

        fn called(&self, method: &str) -> Vec<Vec<u64>> {
            self.calls.iter().filter(|c| c.0 == method).map(|c| c.1.clone()).collect()
        }

        /// The references the program's object holds beyond its own.
        fn held(&self, object: u32) -> i32 {
            self.refs.get(&u64::from(object)).copied().unwrap_or(0)
        }
    }

    impl GuestMemory for Program {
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
            self.memory.ptr_size()
        }
        fn call_guest_at(&mut self, func: u64, args: &[u64]) -> Option<u64> {
            let (kind, slot) = (((func - METHODS) >> 8) as usize, (func & 0xFF) as usize);
            let this = args[0];
            if slot == 1 || slot == 2 {
                *self.refs.entry(this).or_default() += if slot == 1 { 1 } else { -1 };
                return Some(1);
            }
            let method = KINDS_OF_PROGRAM[kind].2[slot - 3];
            let rest = args[1..].to_vec();
            self.calls.push((method, rest.clone()));
            if let Some((failing, hr)) = self.fail {
                if failing == method {
                    return Some(u64::from(hr));
                }
            }
            let wide = self.memory.ptr_size() == 8;
            let at = |i: usize| rest[i] as u32;
            match method {
                "CreateEnumeratorFromKey" => {
                    // (factory, key, size, &enumerator)
                    self.position = 0;
                    let _ = self.memory.write_ptr(at(3), u64::from(ENUMERATOR));
                }
                "MoveNext" => {
                    self.position += 1;
                    let _ = self.memory.write_u32(at(0), u32::from(self.position <= self.files.len()));
                }
                "GetCurrentFontFile" => {
                    let file = match self.files[self.position - 1] {
                        Given::Key(key) => u64::from(FILES + u32::from(key) * 0x100),
                        Given::Ours(object) => object,
                    };
                    let _ = self.memory.write_ptr(at(0), file);
                }
                "GetReferenceKey" => {
                    // (&key, &size): the file's one-byte key.
                    let key = (this as u32 - FILES) / 0x100;
                    let _ = self.memory.write_ptr(at(0), u64::from(KEYS + key));
                    let _ = self.memory.write_u32(at(1), 1);
                }
                "GetLoader" => {
                    *self.refs.entry(u64::from(FILE_LOADER)).or_default() += 1;
                    let _ = self.memory.write_ptr(at(0), u64::from(FILE_LOADER));
                }
                "CreateStreamFromKey" => {
                    // (key, size, &stream): the key's font behind the stream.
                    let key = self.memory.read_bytes(at(0), 1).unwrap()[0];
                    let _ = self.memory.write_u32(STREAM + 0x80, u32::from(key));
                    let _ = self.memory.write_ptr(at(2), u64::from(STREAM));
                }
                "GetFileSize" => {
                    let key = self.memory.read_u32(STREAM + 0x80).unwrap() as usize;
                    let _ = self.memory.write_bytes(at(0), &(self.fonts[key].len() as u64).to_le_bytes());
                }
                "ReadFileFragment" => {
                    // (&start, offset, size, &context): 64-bit numbers in
                    // two slots each for 32-bit code.
                    let (offset, size, context) = if wide { (rest[1], rest[2], at(3)) } else { (rest[1] | rest[2] << 32, rest[3] | rest[4] << 32, at(5)) };
                    let key = self.memory.read_u32(STREAM + 0x80).unwrap() as usize;
                    let bytes = self.fonts[key][offset as usize..(offset + size) as usize].to_vec();
                    let _ = self.memory.write_bytes(FRAGMENTS, &bytes);
                    let _ = self.memory.write_ptr(at(0), u64::from(FRAGMENTS));
                    let _ = self.memory.write_ptr(context, 0xC0);
                }
                _ => {}
            }
            Some(0)
        }
    }

    fn committed_font(name: &str) -> Vec<u8> {
        std::fs::read(std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("fonts").join(name)).unwrap()
    }

    /// Caladea Regular and Bold (one family) and Gelasio Regular: keys 0, 1, 2.
    fn three_fonts() -> Vec<Vec<u8>> {
        ["Caladea-Regular.ttf", "Caladea-Bold.ttf", "Gelasio-Regular.ttf"].iter().map(|n| committed_font(n)).collect()
    }

    fn dw(ctx: &ApiContext, memory: &mut Program, name: &str, args: &[u64]) -> u64 {
        super::call(ctx, memory, name, args).and_then(|o| o.wide).unwrap_or_else(|| panic!("{name} not handled"))
    }

    /// The factory, with the program's collection and file loaders registered.
    fn factory_with_loaders(ctx: &ApiContext, m: &mut Program) -> u64 {
        assert_eq!(dw(ctx, m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = m.read_ptr(0x100).unwrap();
        assert_eq!(dw(ctx, m, "DW_Factory_RegisterFontCollectionLoader", &[factory, u64::from(COLLECTION_LOADER)]), S_OK);
        assert_eq!(dw(ctx, m, "DW_Factory_RegisterFontFileLoader", &[factory, u64::from(FILE_LOADER)]), S_OK);
        factory
    }

    /// A family's name in a collection, and how many fonts it has.
    fn family(ctx: &ApiContext, m: &mut Program, collection: u64, index: u64) -> (String, u64) {
        assert_eq!(dw(ctx, m, "DW_Collection_GetFontFamily", &[collection, index, 0x200]), S_OK);
        let family = m.read_ptr(0x200).unwrap();
        assert_eq!(dw(ctx, m, "DW_Family_GetFamilyNames", &[family, 0x208]), S_OK);
        let names = m.read_ptr(0x208).unwrap();
        assert_eq!(dw(ctx, m, "DW_Strings_GetString", &[names, 0, 0x400, 64]), S_OK);
        let name = String::from_utf16_lossy(&unicode::read_wstr(m, 0x400));
        (name, dw(ctx, m, "DW_Family_GetFontCount", &[family]))
    }

    #[test]
    fn a_custom_collection_holds_the_fonts_the_programs_enumerator_gives() {
        // Firefox's GPU process builds collections of its own fonts this
        // way; OTW answered E_NOTIMPL. The enumerator gives Caladea
        // Regular and Bold and Gelasio, and Caladea Regular again.
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let fonts = three_fonts();
        let mut m = Program::new(8, fonts.clone(), vec![Given::Key(0), Given::Key(1), Given::Key(2), Given::Key(0)]);
        let factory = factory_with_loaders(&ctx, &mut m);
        let _ = m.write_bytes(0x180, b"bundled");
        let args = [factory, u64::from(COLLECTION_LOADER), 0x180, 7, 0x108];
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
        let collection = m.read_ptr(0x108).unwrap();
        assert_ne!(collection, 0);
        // The loader was asked for an enumerator with the factory and the key.
        assert_eq!(m.called("CreateEnumeratorFromKey"), [vec![factory, 0x180, 7, m.called("CreateEnumeratorFromKey")[0][3]]]);
        // Each file read once through a stream of the program's file
        // loader: its whole size, from 0, fragment and stream given back.
        assert_eq!(m.called("CreateStreamFromKey").len(), 3, "the repeated file is read once");
        for (call, font) in m.called("ReadFileFragment").iter().zip(&fonts) {
            assert_eq!((call[1], call[2]), (0, font.len() as u64));
        }
        assert_eq!(m.called("ReleaseFileFragment"), vec![vec![0xC0]; 3]);
        assert_eq!(m.held(STREAM), -3, "each stream released");
        assert_eq!(m.held(ENUMERATOR), -1, "the enumerator released");
        for key in 0..3 {
            assert_eq!(m.held(FILES + key * 0x100), -(1 + i32::from(key == 0)), "each file given released");
        }
        // Two families: Caladea's two fonts, Gelasio's one.
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 2);
        assert_eq!(family(&ctx, &mut m, collection, 0), ("Caladea".to_string(), 2));
        assert_eq!(family(&ctx, &mut m, collection, 1), ("Gelasio".to_string(), 1));
        let caladea: Vec<u8> = "Caladea\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x500, &caladea);
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_FindFamilyName", &[collection, 0x500, 0x210, 0x214]), S_OK);
        assert_eq!((m.read_u32(0x210), m.read_u32(0x214)), (Some(0), Some(1)));
        // The system collection is not it.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_GetSystemFontCollection", &[factory, 0x110, 0]), S_OK);
        assert_ne!(m.read_ptr(0x110), Some(collection));
        // Caladea's bold font: its face reads the bold file's tables.
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamily", &[collection, 0, 0x218]), S_OK);
        let family = m.read_ptr(0x218).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, 700, 5, 0, 0x220]), S_OK);
        let font = m.read_ptr(0x220).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Font_GetWeight", &[font]), 700);
        assert_eq!(dw(&ctx, &mut m, "DW_Font_GetFontFamily", &[font, 0x228]), S_OK);
        let of_font = m.read_ptr(0x228).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Family_GetFontCollection", &[of_font, 0x230]), S_OK);
        assert_eq!(m.read_ptr(0x230), Some(collection), "a font's family is of its own collection");
        assert_eq!(dw(&ctx, &mut m, "DW_Font_CreateFontFace", &[font, 0x238]), S_OK);
        let face = m.read_ptr(0x238).unwrap();
        let head = u32::from_le_bytes(*b"head") as u64;
        assert_eq!(dw(&ctx, &mut m, "DW_Face_TryGetFontTable", &[face, head, 0x240, 0x248, 0x250, 0x258]), S_OK);
        let (at, size) = (m.read_ptr(0x240).unwrap() as u32, m.read_u32(0x248).unwrap());
        let bold = fonts::FaceData::parse(std::sync::Arc::new(fonts[1].clone()), 0);
        assert_eq!(m.read_bytes(at, size as usize).unwrap(), bold.table(b"head").unwrap());
        assert_eq!(dw(&ctx, &mut m, "DW_Face_GetType", &[face]), 1);
        // The face's file is the program's: its key and loader.
        assert_eq!(dw(&ctx, &mut m, "DW_Face_GetFiles", &[face, 0x260, 0x268]), S_OK);
        let file = m.read_ptr(0x268).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[file, 0x270, 0x278]), S_OK);
        assert_eq!(m.read_u32(0x278), Some(1));
        let key = m.read_ptr(0x270).unwrap() as u32;
        assert_eq!(m.read_bytes(key, 1), Some(vec![1]));
        let before = m.held(FILE_LOADER);
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[file, 0x280]), S_OK);
        assert_eq!(m.read_ptr(0x280), Some(u64::from(FILE_LOADER)));
        assert_eq!(m.held(FILE_LOADER), before + 1, "a reference for the caller");
        assert_eq!(dw(&ctx, &mut m, "DW_File_Analyze", &[file, 0x290, 0x294, 0x298, 0x29C]), S_OK);
        assert_eq!((m.read_u32(0x290), m.read_u32(0x294), m.read_u32(0x29C)), (Some(1), Some(2), Some(1)));
        // A face of another collection is not this one's font.
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFromFontFace", &[collection, face, 0x2A0]), S_OK);
        let system = m.read_ptr(0x110).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFromFontFace", &[system, face, 0x2A0]), DWRITE_E_NOFONT);
        assert_eq!(m.read_ptr(0x2A0), Some(0));
        // The GDI interop names its family.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_GetGdiInterop", &[factory, 0x2A8]), S_OK);
        let interop = m.read_ptr(0x2A8).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Interop_ConvertFontToLOGFONT", &[interop, font, 0x600, 0x2B0]), S_OK);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x600 + 28)), "Caladea");
    }

    #[test]
    fn a_32_bit_programs_loaders_are_called_with_4_byte_pointers_and_split_64_bit_numbers() {
        // 32-bit Firefox's GPU process: stdcall, `this` and each argument
        // a slot, ReadFileFragment's offset and size two slots each.
        let (ctx, _) = crate::win32::nt6::testing::x86();
        let fonts = three_fonts();
        let mut m = Program::new(4, fonts.clone(), vec![Given::Key(2)]);
        let factory = factory_with_loaders(&ctx, &mut m);
        for (name, slots) in [("DW_Factory_CreateCustomFontCollection", 5), ("DW_Factory_CreateCustomFontFileReference", 5), ("DW_Factory_RegisterFontCollectionLoader", 2)] {
            assert_eq!(arg_count32(name), Some(slots), "{name}");
        }
        let _ = m.write_bytes(0x100, &[0xEE; 16]);
        let args = [factory, u64::from(COLLECTION_LOADER), 0x180, 1, 0x100];
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
        assert_eq!(m.read_u32(0x104), Some(0xEEEE_EEEE), "a 4-byte collection pointer");
        let size = fonts[2].len() as u64;
        let read = m.called("ReadFileFragment");
        assert_eq!(read.len(), 1);
        assert_eq!(&read[0][1..5], [0, 0, size, 0], "offset low, high; size low, high");
        assert_eq!(m.called("GetReferenceKey").len(), 1);
        let collection = u64::from(m.read_u32(0x100).unwrap());
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 1);
    }

    #[test]
    fn a_collection_of_otws_own_files_reads_no_stream_of_the_programs() {
        // Firefox's enumerators make the files themselves: with
        // CreateCustomFontFileReference on its file loader, or
        // CreateFontFileReference of a fonts-folder file.
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let db = fonts::db();
        let system = db.files.iter().position(|f| f.embedded.is_some()).expect("the caption font");
        let mut m = Program::new(8, three_fonts(), Vec::new());
        let factory = factory_with_loaders(&ctx, &mut m);
        // A file of the program's loader, read now.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontFileReference", &[factory, u64::from(KEYS + 2), 1, u64::from(FILE_LOADER), 0x120]), S_OK);
        let custom = m.read_ptr(0x120).unwrap();
        assert_eq!(m.called("ReadFileFragment").len(), 1);
        // A file of the fonts folder.
        let path: Vec<u8> = format!("C:\\WINDOWS\\FONTS\\{}\0", db.files[system].guest_name).encode_utf16().flat_map(u16::to_le_bytes).collect();
        let _ = m.write_bytes(0x700, &path);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x128]), S_OK);
        let local = m.read_ptr(0x128).unwrap();
        m.files = vec![Given::Ours(custom), Given::Ours(local)];
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0, 0, 0x130]), S_OK);
        assert_eq!(m.called("ReadFileFragment").len(), 1, "nothing read again");
        let collection = m.read_ptr(0x130).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 2);
        let names: Vec<String> = (0..2).map(|i| family(&ctx, &mut m, collection, i).0).collect();
        assert!(names.contains(&"Gelasio".to_string()), "{names:?}");
        assert!(names.contains(&db.faces[db.faces.iter().position(|f| f.file == system).unwrap()].family), "{names:?}");
        // The custom file's face: CreateFontFace of it.
        let _ = m.write_ptr(0x138, custom);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x138, 0, 0, 0x140]), S_OK);
        let face = m.read_ptr(0x140).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Face_GetGlyphCount", &[face]) as usize, fonts::FaceData::parse(std::sync::Arc::new(three_fonts()[2].clone()), 0).glyph_count());
        // Its key and loader are the program's.
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[custom, 0x148]), S_OK);
        assert_eq!(m.read_ptr(0x148), Some(u64::from(FILE_LOADER)));
        // A file through OTW's local loader keys its set too: its stream
        // reads that file.
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[local, 0x150, 0x158]), S_OK);
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[local, 0x160]), S_OK);
        let (key, size, loader) = (m.read_ptr(0x150).unwrap(), m.read_u32(0x158).unwrap(), m.read_ptr(0x160).unwrap());
        assert_eq!(dw(&ctx, &mut m, "DW_Loader_CreateStreamFromKey", &[loader, key, u64::from(size), 0x168]), S_OK);
        let stream = m.read_ptr(0x168).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Stream_GetFileSize", &[stream, 0x170]), S_OK);
        assert_eq!(m.read_u64(0x170), Some(db.files[system].size));
    }

    #[test]
    fn loaders_are_registered_once_and_a_collection_needs_its_loader_registered() {
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let mut m = Program::new(8, three_fonts(), vec![Given::Key(0)]);
        assert_eq!(dw(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = m.read_ptr(0x100).unwrap();
        let loader = u64::from(COLLECTION_LOADER);
        // Not registered: E_INVALIDARG, and no collection.
        let _ = m.write_ptr(0x108, 0xDEAD);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, loader, 0, 0, 0x108]), E_INVALIDARG);
        assert_eq!(m.read_ptr(0x108), Some(0));
        assert!(m.calls.is_empty());
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontFileReference", &[factory, u64::from(KEYS), 1, u64::from(FILE_LOADER), 0x108]), E_INVALIDARG);
        // Registered once, with a reference; twice is an error.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, loader]), S_OK);
        assert_eq!(m.held(COLLECTION_LOADER), 1);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, loader]), DWRITE_E_ALREADYREGISTERED);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontCollectionLoader", &[factory, 0]), E_INVALIDARG);
        // A collection loader is not a file loader.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontFileLoader", &[factory, loader]), E_INVALIDARG);
        // Unregistered: the reference given back, and no collection again.
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontCollectionLoader", &[factory, loader]), S_OK);
        assert_eq!(m.held(COLLECTION_LOADER), 0);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_UnregisterFontCollectionLoader", &[factory, loader]), E_INVALIDARG);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, loader, 0, 0, 0x108]), E_INVALIDARG);
        // OTW's local loader is registered already.
        let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide("C:\\NO\\SUCH.TTF"));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x110]), DWRITE_E_FILENOTFOUND);
        let local = {
            let db = fonts::db();
            let path = format!("C:\\WINDOWS\\FONTS\\{}", db.files[0].guest_name);
            let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide(&path));
            assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x110]), S_OK);
            let file = m.read_ptr(0x110).unwrap();
            assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[file, 0x118]), S_OK);
            m.read_ptr(0x118).unwrap()
        };
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_RegisterFontFileLoader", &[factory, local]), DWRITE_E_ALREADYREGISTERED);
    }

    #[test]
    fn a_failing_enumerator_or_loader_fails_the_collection_with_its_error() {
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let mut m = Program::new(8, three_fonts(), vec![Given::Key(0), Given::Key(1)]);
        let factory = factory_with_loaders(&ctx, &mut m);
        let args = [factory, u64::from(COLLECTION_LOADER), 0, 0, 0x108];
        m.fail = Some(("CreateEnumeratorFromKey", 0x8007_000E));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), 0x8007_000E);
        assert_eq!(m.read_ptr(0x108), Some(0));
        m.fail = Some(("GetCurrentFontFile", 0x8000_4005));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), E_FAIL);
        assert_eq!(m.held(ENUMERATOR), -1, "the enumerator released all the same");
        // A file its stream cannot read is left out.
        m.fail = Some(("ReadFileFragment", 0x8000_4005));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
        let collection = m.read_ptr(0x108).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[collection]), 0);
        assert_eq!(m.held(STREAM), -2, "each stream released");
        // An empty enumeration: an empty collection.
        m.fail = None;
        m.files.clear();
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &args), S_OK);
        let empty = m.read_ptr(0x108).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Collection_GetFontFamilyCount", &[empty]), 0);
    }

    #[test]
    fn a_bundled_font_is_read_from_its_path_once_and_found_again_through_its_key() {
        // What Firefox does with its bundled Twemoji Mozilla (seen in a
        // 64-bit run, nine times in a minute): its collection loader's
        // enumerator calls CreateFontFileReference with the file's path
        // in the program folder, from inside CreateCustomFontCollection;
        // later it asks the face's file for its key and the local loader
        // for the path of that key.
        let drive = crate::win32::crt::TestDir::drive("dwrite-bundled");
        std::fs::create_dir_all(drive.join("Program Files/App/fonts")).unwrap();
        let font = three_fonts().swap_remove(2);
        std::fs::write(drive.join("Program Files/App/fonts/Bundled.ttf"), &font).unwrap();
        let (ctx, _) = crate::win32::nt6::testing::x64();
        let mut m = Program::new(8, Vec::new(), Vec::new());
        let factory = factory_with_loaders(&ctx, &mut m);
        let path = "C:\\Program Files\\App\\fonts\\Bundled.ttf";
        let _ = m.write_bytes(0x700, &crate::win32::nt6::testing::wide(path));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x120]), S_OK);
        let file = m.read_ptr(0x120).unwrap();
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFileReference", &[factory, 0x700, 0, 0x128]), S_OK);
        let again = m.read_ptr(0x128).unwrap();
        let sets = ctx.shared.borrow().ext.get::<State>().sets.len();
        assert_eq!(sets, 1, "read once");
        m.files = vec![Given::Ours(file)];
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateCustomFontCollection", &[factory, u64::from(COLLECTION_LOADER), 0, 0, 0x130]), S_OK);
        let collection = m.read_ptr(0x130).unwrap();
        assert_eq!(family(&ctx, &mut m, collection, 0), ("Gelasio".to_string(), 1));
        // The file's key, through OTW's local loader: its path.
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetReferenceKey", &[again, 0x140, 0x148]), S_OK);
        assert_eq!(dw(&ctx, &mut m, "DW_File_GetLoader", &[again, 0x150]), S_OK);
        let (key, size, loader) = (m.read_ptr(0x140).unwrap(), m.read_u32(0x148).unwrap(), m.read_ptr(0x150).unwrap());
        assert_eq!(dw(&ctx, &mut m, "DW_Loader_GetFilePathLengthFromKey", &[loader, key, u64::from(size), 0x158]), S_OK);
        assert_eq!(m.read_u32(0x158), Some(path.len() as u32));
        assert_eq!(dw(&ctx, &mut m, "DW_Loader_GetFilePathFromKey", &[loader, key, u64::from(size), 0x800, 260]), S_OK);
        assert_eq!(String::from_utf16_lossy(&unicode::read_wstr(&mut m, 0x800)), path);
        // Analyze: a supported TrueType file of one face; its face.
        assert_eq!(dw(&ctx, &mut m, "DW_File_Analyze", &[again, 0x160, 0x164, 0x168, 0x16C]), S_OK);
        assert_eq!((m.read_u32(0x160), m.read_u32(0x16C)), (Some(1), Some(1)));
        let _ = m.write_ptr(0x170, again);
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x170, 0, 0, 0x178]), S_OK);
        assert_ne!(m.read_ptr(0x178), Some(0));
        assert_eq!(dw(&ctx, &mut m, "DW_Factory_CreateFontFace", &[factory, 1, 1, 0x170, 1, 0, 0x178]), DWRITE_E_FILEFORMAT, "no second face");
        assert_eq!(m.read_ptr(0x178), Some(0));
    }

    #[test]
    fn a_font_database_of_bytes_groups_its_faces_by_family_without_aliases() {
        let fonts = three_fonts();
        let db = FontDb::from_bytes(vec![
            ("A.TTF".into(), std::sync::Arc::new(fonts[2].clone())),
            ("B.TTF".into(), std::sync::Arc::new(fonts[0].clone())),
            ("C.TTF".into(), std::sync::Arc::new(fonts[1].clone())),
            ("JUNK".into(), std::sync::Arc::new(vec![0; 64])),
        ]);
        assert_eq!(db.files.len(), 4, "a file with no faces stays");
        assert_eq!(db.faces.len(), 3);
        let families: Vec<(&str, usize)> = db.families.iter().map(|f| (f.name.as_str(), f.faces.len())).collect();
        assert_eq!(families, [("Caladea", 2), ("Gelasio", 1)]);
        assert_eq!(db.file_data(1).len(), fonts[0].len(), "read from the bytes given");
        assert_eq!(db.face_data(0).table(b"head").map(<[u8]>::len), Some(54));
    }

    // ── IDWriteFontFace1 to IDWriteFontFace5 (#358) ──

    /// A face of one committed font, in a set of its own: (face, its data).
    fn face_of<M: GuestMemory>(ctx: &ApiContext, m: &mut M, name: &str) -> (u64, std::sync::Arc<fonts::FaceData>) {
        let bytes = std::sync::Arc::new(committed_font(name));
        let set = add_set(ctx, vec![(name.to_uppercase(), bytes.clone(), Origin::Local)]);
        (u64::from(face_object(ctx, m, set, 0, 0)), std::sync::Arc::new(fonts::FaceData::parse(bytes, 0)))
    }

    fn x64_call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u64]) -> u64 {
        super::call(ctx, m, name, args).and_then(|o| o.wide).unwrap_or_else(|| panic!("{name} not handled"))
    }

    /// The first kerning pair of a font's kern table and its value.
    fn first_kern_pair(data: &fonts::FaceData) -> (u16, u16, i32) {
        let kern = data.table(b"kern").unwrap();
        let (first, count) = kern_subtables(kern)[0];
        assert!(count > 0);
        (be16(kern, first), be16(kern, first + 2), i32::from(be16(kern, first + 4) as i16))
    }

    #[test]
    fn a_face_answers_idwritefontface1_to_5_with_the_methods_in_their_slots() {
        // Firefox asks every face for IDWriteFontFace1 and 5 (#358).
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
        for iid in [
            "a71efdb4-9fdb-4838-ad90-cfc3be8c3daf",
            "d8b768ff-64bc-4e66-982b-ec8e87f693f7",
            "d37d7598-09be-4222-a236-2081341cc1f2",
            "27f2a904-4eb8-441d-9678-0563f53e3e2f",
            "98eff3a5-b667-479a-b145-e2fa5b9fdc29",
        ] {
            let _ = m.write_bytes(0x200, &guid_bytes(iid));
            let _ = m.write_u64(0x300, 0);
            assert_eq!(x64_call(&ctx, &mut m, "DW_Face_QueryInterface", &[face, 0x200, 0x300]), S_OK, "{iid}");
            assert_eq!(m.read_u64(0x300), Some(face));
        }
        // IUnknown's 3, IDWriteFontFace's 15, then 12, 5, 14, 4 and 5 more.
        let slot = |name: &str| 3 + methods(Kind::Face).iter().position(|m| *m == name).unwrap();
        assert_eq!(slot("GetGdiCompatibleGlyphMetrics"), 17);
        assert_eq!(slot("GetMetrics1"), 18);
        assert_eq!(slot("GetRecommendedRenderingMode1"), 27);
        assert_eq!(slot("HasVerticalGlyphVariants"), 29);
        assert_eq!(slot("IsColorFont"), 30);
        assert_eq!(slot("GetRecommendedRenderingMode2"), 34);
        assert_eq!(slot("GetFontFaceReference"), 35);
        assert_eq!(slot("HasCharacter"), 43);
        assert_eq!(slot("AreGlyphsLocal"), 48);
        // IDWriteFontFace4's overloads: the one without arguments first.
        assert_eq!(slot("GetGlyphImageFormats"), 49);
        assert_eq!(slot("GetGlyphImageFormatsOfGlyph"), 50);
        assert_eq!(slot("ReleaseGlyphImageData"), 52);
        assert_eq!(slot("GetFontAxisValueCount"), 53);
        assert_eq!(slot("Equals"), 57);
        assert_eq!(methods(Kind::Face).len() + 3, 58);
        // The vtable in memory has an entry for each, the method's own.
        let table = ctx.shared.borrow().ext.get::<State>().vtables[&Kind::Face];
        assert_eq!(m.read_u64(face as u32), Some(u64::from(table)));
        for name in ["GetMetrics1", "GetGlyphImageFormatsOfGlyph", "Equals"] {
            let entry = m.read_u64(table + 8 * slot(name) as u32).unwrap();
            assert_eq!(entry, u64::from(ctx.builtin_proc(&format!("DW_Face_{name}"))), "{name}");
        }
    }

    #[test]
    fn a_faces_metrics1_caret_and_ranges_are_its_fonts() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
        let db = db_of(&ctx, ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2);
        let want = font_metrics1(&db.faces[0], data.table(b"head"), data.table(b"OS/2"), |_| 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetMetrics1", &[face, 0x400]), S_OK);
        assert_eq!(m.read_bytes(0x400, want.len()).unwrap(), want);
        // GetGdiCompatibleMetrics1 (em size, pixels per dip in XMM1, XMM2).
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGdiCompatibleMetrics1", &[face, 0, 0, 0, 0x500]), S_OK);
        assert_eq!(m.read_bytes(0x500, want.len()).unwrap(), want);
        // The caret: hhea's slope rise, run and offset (DejaVu Sans upright).
        let hhea = data.table(b"hhea").unwrap();
        x64_call(&ctx, &mut m, "DW_Face_GetCaretMetrics", &[face, 0x600]);
        let caret: Vec<i16> = m.read_bytes(0x600, 6).unwrap().chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(caret, [be16(hhea, 18) as i16, be16(hhea, 20) as i16, be16(hhea, 22) as i16]);
        assert_eq!(caret[0], 1, "upright");
        assert_eq!(caret_metrics(None), [1, 0, 0]);
        // Unicode ranges as the font's: one, first to last mapped.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetUnicodeRanges", &[face, 1, 0x700, 0x710]), S_OK);
        assert_eq!(m.read_u32(0x710), Some(1));
        assert_eq!((m.read_u32(0x700).unwrap(), m.read_u32(0x704).unwrap()), mapped_range(&data));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetUnicodeRanges", &[face, 0, 0x700, 0x710]), E_NOT_SUFFICIENT_BUFFER);
        // Monospaced: DejaVu Sans Mono, not DejaVu Sans.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsMonospacedFont", &[face]), 0);
        let (mono, _) = face_of(&ctx, &mut m, "DejaVuSansMono.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsMonospacedFont", &[mono]), 1);
    }

    #[test]
    fn a_faces_design_and_gdi_advances_are_its_glyphs() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
        let glyphs: Vec<u16> = "AWo".chars().map(|c| data.glyph_index(c as u32)).collect();
        let _ = m.write_bytes(0x100, &glyphs.iter().flat_map(|g| g.to_le_bytes()).collect::<Vec<u8>>());
        let read = |m: &mut Sparse, at: u32| (0..3).map(|i| m.read_u32(at + 4 * i).unwrap() as i32).collect::<Vec<i32>>();
        // (count, indices, &advances, sideways)
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphAdvances", &[face, 3, 0x100, 0x200, 0]), S_OK);
        assert_eq!(read(&mut m, 0x200), glyphs.iter().map(|&g| data.glyph_metrics(g)[1]).collect::<Vec<_>>());
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphAdvances", &[face, 3, 0x100, 0x200, 1]), S_OK);
        assert_eq!(read(&mut m, 0x200), glyphs.iter().map(|&g| data.glyph_metrics(g)[4]).collect::<Vec<_>>(), "sideways: heights");
        // GDI-compatible at 13 px: GDI's 9, 11 and 8 pixels (Windows'; W
        // is 12.86 of them by its design width), in design units.
        let mut x = Xmm { inner: m, xmm: [0, 13.0f32.to_bits() as u64, 1.0f32.to_bits() as u64] };
        let hr = super::call(&ctx, &mut x, "DW_Face_GetGdiCompatibleGlyphAdvances", &[face, 0, 0, 0, 0, 0, 3, 0x100, 0x300]);
        assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
        assert_eq!(read(&mut x.inner, 0x300), [1418, 1733, 1260]);
        // GetGdiCompatibleGlyphMetrics (em size, pixels per dip,
        // transform, natural, indices, count, &metrics, sideways): the
        // same advance widths, the side bearings and heights GDI's at 13
        // pixels (`gdi_box`), the advance height and vertical origin the
        // design's.
        let hr = super::call(&ctx, &mut x, "DW_Face_GetGdiCompatibleGlyphMetrics", &[face, 0, 0, 0, 0, 0x100, 3, 0x800, 0]);
        assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
        let mut m = x.inner;
        for (i, &g) in glyphs.iter().enumerate() {
            let got: Vec<i32> = (0..7).map(|k| m.read_u32(0x800 + i as u32 * 28 + k * 4).unwrap() as i32).collect();
            let mut design = data.glyph_metrics(g);
            design[1] = [1418, 1733, 1260][i];
            let [left, top, right, bottom] = gdi_box(&data, g, 13, [9, 11, 8][i]).unwrap();
            (design[0], design[2], design[3], design[5]) = (left, right, top, bottom);
            assert_eq!(got, design);
        }
        // Vertical variants: each glyph its own.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetVerticalGlyphVariants", &[face, 3, 0x100, 0x400]), S_OK);
        assert_eq!(m.read_bytes(0x400, 6), m.read_bytes(0x100, 6));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVerticalGlyphVariants", &[face]), 0);
    }

    #[test]
    fn gdi_advances_are_whole_pixels_in_design_units() {
        let data = fonts::FaceData::parse(std::sync::Arc::new(committed_font("DejaVuSans.ttf")), 0);
        let (t, m) = (data.glyph_index('T' as u32), data.glyph_index('m' as u32));
        // 2048 units per em at 16 px: T's 1251 units are 9.77 px, and 9
        // by the font's instructions (GDI's width): 1152 units. Not
        // fitted, or GDI natural: 10 px.
        assert_eq!(gdi_advance(&data, t, 1251, 16.0, false, true), 1152);
        assert_eq!(gdi_advance(&data, t, 1251, 16.0, false, false), 1280);
        assert_eq!(gdi_advance(&data, t, 1251, 16.0, true, true), 1280);
        // GDI natural rounds up from 30 64ths of a pixel: v's 9.46 px
        // are 10 (9 by the instructions).
        let v = data.glyph_index('v' as u32);
        assert_eq!((gdi_advance(&data, v, 1211, 16.0, true, true), gdi_advance(&data, v, 1211, 16.0, false, true)), (1280, 1152));
        assert_eq!(gdi_advance(&data, m, 1995, 16.0, false, true), 15 * 128);
        // A size that is not whole: the pixels of the whole size nearest
        // (12.5: 13), in its design units.
        let at13 = data.device_advance(13, t);
        assert_eq!(gdi_advance(&data, t, 1251, 12.5, false, true), (at13 as f32 * 2048.0 / 13.0 + 0.5).floor() as i32);
        assert_eq!(gdi_advance(&data, t, 1251, 0.0, false, true), 1251, "no size: the design advance");
        assert_eq!(gdi_advance(&data, t, 1251, f32::NAN, false, true), 1251);
    }

    /// Windows' IDWriteFontFace::GetGdiCompatibleGlyphMetrics advances
    /// (GDI_CLASSIC) of U+0020 to U+007E for each of 17 fonts at 31
    /// sizes, whole and not, at 1, 1.25, 1.5 and 2 pixels per DIP
    /// (scripts/windows-oracle/dwgdi.cpp, run 50471923468; the `c` lines:
    /// whole pixels, or `dN` design units where the pixels are not
    /// whole, as that program tells them apart): all 50065.
    #[test]
    fn gdi_classic_advances_are_windows() {
        let (mut data, mut ppem, mut checked) = (None, 0.0f32, 0);
        for line in include_str!("dwrite/testdata/dwgdi-windows.txt").lines() {
            let mut words = line.split(' ');
            match words.next() {
                Some("font") => data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(words.next().unwrap())), 0)),
                Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
                Some("c") => {
                    let data = data.as_ref().unwrap();
                    for (code, word) in (0x20u32..).zip(words) {
                        let glyph = data.glyph_index(code);
                        let ours = gdi_advance(data, glyph, data.glyph_metrics(glyph)[1], ppem, false, true);
                        match word.strip_prefix('d') {
                            Some(units) => assert_eq!(ours, units.parse::<i32>().unwrap(), "U+{code:04X} at {ppem}: {line}"),
                            None => {
                                let pixels = ours as f32 * ppem / f32::from(data.units_per_em);
                                assert!((pixels - word.parse::<f32>().unwrap()).abs() < 0.0025, "U+{code:04X} at {ppem}: {pixels} in {line}");
                            }
                        }
                        checked += 1;
                    }
                }
                _ => {}
            }
        }
        assert_eq!(checked, 17 * 31 * 95);
    }

    /// GDI_NATURAL's advances (#967): the `n` lines of the same run, `n =
    /// c` where they are GDI_CLASSIC's.
    #[test]
    fn gdi_natural_advances_are_windows() {
        let (mut data, mut ppem, mut classic, mut checked, mut wrong) = (None, 0.0f32, String::new(), 0, Vec::new());
        for line in include_str!("dwrite/testdata/dwgdi-windows.txt").lines() {
            let mut words = line.split(' ');
            match words.next() {
                Some("font") => data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(words.next().unwrap())), 0)),
                Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
                Some("c") => classic = line[2..].to_string(),
                Some("n") => {
                    let data = data.as_ref().unwrap();
                    let values = if line == "n = c" { classic.clone() } else { line[2..].to_string() };
                    for (code, word) in (0x20u32..).zip(values.split(' ')) {
                        let glyph = data.glyph_index(code);
                        let ours = gdi_advance(data, glyph, data.glyph_metrics(glyph)[1], ppem, true, true);
                        let same = match word.strip_prefix('d') {
                            Some(units) => ours == units.parse::<i32>().unwrap(),
                            None => (ours as f32 * ppem / f32::from(data.units_per_em) - word.parse::<f32>().unwrap()).abs() < 0.0025,
                        };
                        if !same {
                            wrong.push(format!("U+{code:04X} at {ppem}: {ours}, Windows {word}"));
                        }
                        checked += 1;
                    }
                }
                _ => {}
            }
        }
        assert_eq!(checked, 17 * 31 * 95);
        // DejaVu Sans' X at 24, as GDI's CLEARTYPE_NATURAL_QUALITY
        // (`ttfont/advance_tests.rs`).
        assert_eq!(wrong, ["U+0058 at 24: 1365, Windows d1451"]);
    }

    /// GetGdiCompatibleGlyphMetrics' side bearings and heights (#967):
    /// Windows Server 2025's for U+0020 to U+007E of each of OTW's fonts at
    /// 31 sizes, GDI_CLASSIC (`C`) and GDI_NATURAL (`N`)
    /// (scripts/windows-oracle/dwgdi.cpp `boxes`, run 50496470681), against
    /// `gdi_box`. Its rule is the whole of Caladea's; the fonts whose
    /// instructions fit them across (DejaVu, Liberation) are fitted on a
    /// grid of their own OTW does not have, and the others' remaining
    /// glyphs are mostly a sixth off at the edges: what each font still
    /// has wrong, left, top, right, bottom, out of its 5890 boxes.
    #[test]
    fn gdi_boxes_are_windows() {
        let (mut data, mut ppem) = (None, 0.0f32);
        let mut wrong: Vec<(String, [usize; 4])> = Vec::new();
        for line in include_str!("dwrite/testdata/dwgdi-boxes-windows.txt").lines() {
            let mut words = line.split(' ');
            match words.next() {
                Some("font") => {
                    let name = words.next().unwrap();
                    data = Some(fonts::FaceData::parse(std::sync::Arc::new(committed_font(name)), 0));
                    wrong.push((name.to_string(), [0; 4]));
                }
                Some("size") => ppem = words.map(|w| w.parse::<f32>().unwrap()).product(),
                Some("box") => {
                    let data = data.as_ref().unwrap();
                    let natural = words.next() == Some("N");
                    for (code, word) in (0x20u32..).zip(words) {
                        let windows: Vec<i32> = word.split(',').map(|v| v.parse().unwrap()).collect();
                        let glyph = data.glyph_index(code);
                        let (pixels, whole) = gdi_advance_pixels(data, glyph, data.glyph_metrics(glyph)[1], ppem, natural, true).unwrap();
                        let ours = gdi_box(data, glyph, whole, pixels).unwrap();
                        let counts = &mut wrong.last_mut().unwrap().1;
                        for side in 0..4 {
                            counts[side] += usize::from(ours[side] != windows[side]);
                        }
                    }
                }
                _ => {}
            }
        }
        let wrong: Vec<String> = wrong.iter().map(|(font, c)| format!("{font} {} {} {} {}", c[0], c[1], c[2], c[3])).collect();
        assert_eq!(
            wrong,
            [
                "DejaVuSans.ttf 1725 0 2497 0",
                "DejaVuSans-Bold.ttf 1284 4 2285 0",
                "DejaVuSans-Oblique.ttf 2018 0 2379 12",
                "DejaVuSerif.ttf 2207 0 2801 0",
                "DejaVuSansMono.ttf 2279 0 3279 0",
                "LiberationSans-Regular.ttf 541 0 2377 0",
                "LiberationSans-Bold.ttf 432 0 2416 0",
                "LiberationSans-Italic.ttf 380 0 2124 0",
                "LiberationSerif-Regular.ttf 742 0 2095 0",
                "LiberationMono-Regular.ttf 705 0 2519 0",
                "Carlito-Regular.ttf 36 182 46 52",
                "Carlito-Bold.ttf 18 90 31 34",
                "Carlito-Italic.ttf 38 178 45 62",
                "Caladea-Regular.ttf 0 84 0 80",
                "Gelasio-Regular.ttf 60 110 82 206",
                "selawk.ttf 8 0 41 0",
                "Inconsolata-SemiExpanded.ttf 4 66 8 50",
            ]
        );
    }

    /// A 64-bit caller with FLOAT arguments in XMM registers.
    struct Xmm {
        inner: Sparse,
        xmm: [u64; 3],
    }

    impl GuestMemory for Xmm {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.inner.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.inner.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.inner.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn xmm(&mut self, index: usize) -> u64 {
            self.xmm.get(index).copied().unwrap_or(0)
        }
    }

    /// A kern table of version 0 with these subtables (coverage, pairs).
    fn kern_table(subtables: &[(u16, &[(u16, u16, i16)])]) -> Vec<u8> {
        let mut t = Vec::new();
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&(subtables.len() as u16).to_be_bytes());
        for (coverage, pairs) in subtables {
            let length = 14 + 6 * pairs.len();
            t.extend_from_slice(&0u16.to_be_bytes());
            t.extend_from_slice(&(length as u16).to_be_bytes());
            t.extend_from_slice(&coverage.to_be_bytes());
            t.extend_from_slice(&(pairs.len() as u16).to_be_bytes());
            t.extend_from_slice(&[0; 6]); // search range, entry selector, range shift
            for (l, r, v) in pairs.iter() {
                t.extend_from_slice(&l.to_be_bytes());
                t.extend_from_slice(&r.to_be_bytes());
                t.extend_from_slice(&v.to_be_bytes());
            }
        }
        t
    }

    #[test]
    fn kerning_sums_the_horizontal_format_0_subtables_pairs() {
        let pairs: &[(u16, u16, i16)] = &[(3, 7, -40), (3, 9, -10), (5, 1, 25), (40, 2, -1)];
        let t = kern_table(&[(1, pairs), (1, &[(3, 7, -2)]), (0x0101, &[(3, 7, -1000)]), (3, &[(3, 7, -1000)])]);
        assert_eq!(kern_adjustment(&t, 3, 7), -42, "two horizontal subtables; format 1 and minimum values skipped");
        assert_eq!(kern_adjustment(&t, 5, 1), 25);
        assert_eq!(kern_adjustment(&t, 40, 2), -1);
        assert_eq!(kern_adjustment(&t, 7, 3), 0, "pairs have an order");
        assert_eq!(kern_adjustment(&t, 4, 4), 0);
        assert_eq!(kern_subtables(&t).len(), 2);
        // A count past the table's end is cut to the pairs there.
        let mut short = kern_table(&[(1, pairs)]);
        short.truncate(short.len() - 6);
        assert_eq!(kern_subtables(&short), [(18, 3)]);
        assert_eq!(kern_adjustment(&short, 40, 2), 0);
        assert!(kern_subtables(&[0, 1, 0, 0]).is_empty(), "Apple's version 1");
        assert!(kern_subtables(&[]).is_empty());
    }

    #[test]
    fn a_faces_kerning_is_each_glyph_with_the_next_across_pieces() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasKerningPairs", &[face]), 1);
        let (left, right, value) = first_kern_pair(&data);
        assert_ne!(value, 0);
        let _ = m.write_bytes(0x100, &[left.to_le_bytes(), right.to_le_bytes(), left.to_le_bytes()].concat());
        // (count, indices, &adjustments): the pair's, the next none, the
        // last 0 whatever follows it.
        let _ = m.write_bytes(0x106, &right.to_le_bytes());
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[face, 3, 0x100, 0x200]), S_OK);
        let got: Vec<i32> = (0..3).map(|i| m.read_u32(0x200 + 4 * i).unwrap() as i32).collect();
        assert_eq!(got, [value, kern_adjustment(data.table(b"kern").unwrap(), right, left), 0]);
        // A pair split between two pieces of 4096 glyphs.
        let (indices, out) = (0x10_0000u32, 0x20_0000u32);
        let _ = m.write_bytes(indices + 2 * 4095, &[left.to_le_bytes(), right.to_le_bytes()].concat());
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[face, 5000, indices.into(), out.into()]), S_OK);
        assert_eq!(m.read_u32(out + 4 * 4095).map(|v| v as i32), Some(value));
        assert_eq!(m.read_u32(out + 4 * 4999), Some(0));
        // A font without a kern table.
        let (mono, _) = face_of(&ctx, &mut m, "DejaVuSansMono.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasKerningPairs", &[mono]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetKerningPairAdjustments", &[mono, 3, 0x100, 0x200]), S_OK);
        assert_eq!(m.read_bytes(0x200, 12), Some(vec![0; 12]));
    }

    #[test]
    fn a_face_has_no_colour_no_axes_and_its_fonts_properties() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "Caladea-Bold.ttf");
        let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
        let db = db_of(&ctx, set);
        // IDWriteFontFace2: no colour (no COLR or CPAL table).
        for name in ["IsColorFont", "GetColorPaletteCount", "GetPaletteEntryCount"] {
            assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Face_{name}"), &[face]), 0, "{name}");
        }
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 0, 1, 0x100]), DWRITE_E_NOCOLOR);
        // IDWriteFontFace3: the font's weight, names and characters.
        assert_eq!(db.faces[0].weight, 700);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[face]), 700);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetStretch", &[face]), u64::from(db.faces[0].stretch));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetStyle", &[face]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFamilyNames", &[face, 0x100]), S_OK);
        let names = m.read_u64(0x100).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x200, 64]), S_OK);
        assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x200), "Caladea");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFaceNames", &[face, 0x100]), S_OK);
        let names = m.read_u64(0x100).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Strings_GetString", &[names, 0, 0x200, 64]), S_OK);
        assert_eq!(crate::win32::nt6::testing::read_wide(&mut m, 0x200), db.faces[0].face_name);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetInformationalStrings", &[face, 17, 0x100, 0x108]), S_OK);
        assert_eq!(m.read_u32(0x108), Some(1), "the PostScript name");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasCharacter", &[face, 'A' as u64]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasCharacter", &[face, 0x10_FFFD]), 0);
        let panose = data.table(b"OS/2").unwrap()[32..42].to_vec();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPanose", &[face, 0x300]), S_OK);
        assert_eq!(m.read_bytes(0x300, 10), Some(panose));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsCharacterLocal", &[face, 'A' as u64]), 1);
        let _ = m.write_u32(0x310, 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_AreGlyphsLocal", &[face, 0x100, 1, 0, 0x310]), S_OK);
        assert_eq!(m.read_u32(0x310), Some(1));
        // IDWriteFontFace4: TrueType outlines, no glyph images.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, 3, 0, 100, 0x320]), S_OK);
        assert_eq!(m.read_u32(0x320), Some(1));
        let _ = m.write_bytes(0x400, &[0xEE; 72]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageData", &[face, 3, 16, 1, 0x400, 0x480]), E_INVALIDARG, "outlines are not images");
        assert_eq!(m.read_bytes(0x400, 64), Some(vec![0; 64]));
        assert_eq!(m.read_bytes(0x440, 8), Some(vec![0xEE; 8]), "nothing past DWRITE_GLYPH_IMAGE_DATA");
        // IDWriteFontFace5: no axes of a font without fvar (those of a
        // variable font: `a_variable_fonts_face_has_its_axes...`); equal
        // to itself only.
        let (emoji, _) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValueCount", &[face]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVariations", &[face]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x500, 0]), S_OK);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, emoji]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, 0]), 0);
        let simulated = u64::from(face_object(&ctx, &mut m, set, 0, 1));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[face, simulated]), 0, "other simulations");
    }

    #[test]
    fn rendering_modes_2_and_3_write_the_mode_and_grid_fitting_after_three_floats() {
        // 64-bit: every argument in its own position (the FLOATs in XMM1
        // to XMM3): (em, dpi x, dpi y, transform, sideways, threshold,
        // measuring mode, params, &mode, &grid fit).
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
        for (name, measuring, grid) in [("GetRecommendedRenderingMode2", 0, 1), ("GetRecommendedRenderingMode3", 1, 2)] {
            let _ = m.write_bytes(0x100, &[0xEE; 8]);
            let args = [face, 0, 0, 0, 0, 0, 0, measuring, 0, 0x100, 0x104];
            assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Face_{name}"), &args), S_OK);
            assert_eq!((m.read_u32(0x100), m.read_u32(0x104)), (Some(5), Some(grid)), "{name}");
        }
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetRecommendedRenderingMode1", &[face, 0, 0, 0, 0, 0, 0, 0, 0x108]), S_OK);
        assert_eq!(m.read_u32(0x108), Some(5));
        // ARM64: the FLOATs in S0 to S2, the rest in X1 on.
        struct Arm64(Sparse);
        impl GuestMemory for Arm64 {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn is_arm64(&self) -> bool {
                true
            }
        }
        let mut a = Arm64(m);
        // (this, transform, sideways, threshold, measuring, params, &mode, &grid)
        let hr = super::call(&ctx, &mut a, "DW_Face_GetRecommendedRenderingMode2", &[face, 0, 0, 0, 1, 0, 0x200, 0x204]);
        assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
        assert_eq!((a.0.read_u32(0x200), a.0.read_u32(0x204)), (Some(5), Some(2)));
        let hr = super::call(&ctx, &mut a, "DW_Face_GetGdiCompatibleMetrics1", &[face, 0, 0x300]);
        assert_eq!(hr.and_then(|o| o.wide), Some(S_OK));
        assert_eq!(a.0.read_bytes(0x300, 2), Some(data.units_per_em.to_le_bytes().to_vec()), "the metrics at X2");
    }

    #[test]
    fn a_32_bit_program_calls_the_newer_face_methods_with_their_own_slots() {
        // stdcall: each removes exactly its prototype's slots; FLOATs come
        // in slots of their own.
        for (name, slots) in [
            ("DW_Face_GetMetrics1", 2),
            ("DW_Face_GetGdiCompatibleMetrics1", 5),
            ("DW_Face_GetCaretMetrics", 2),
            ("DW_Face_GetDesignGlyphAdvances", 5),
            ("DW_Face_GetGdiCompatibleGlyphAdvances", 9),
            ("DW_Face_GetKerningPairAdjustments", 4),
            ("DW_Face_GetRecommendedRenderingMode1", 9),
            ("DW_Face_GetPaletteEntries", 5),
            ("DW_Face_GetRecommendedRenderingMode2", 11),
            ("DW_Face_GetRecommendedRenderingMode3", 11),
            ("DW_Face_GetInformationalStrings", 4),
            ("DW_Face_HasCharacter", 2),
            ("DW_Face_AreCharactersLocal", 5),
            ("DW_Face_GetGlyphImageFormats", 1),
            ("DW_Face_GetGlyphImageFormatsOfGlyph", 5),
            ("DW_Face_GetGlyphImageData", 6),
            ("DW_Face_ReleaseGlyphImageData", 2),
            ("DW_Face_GetFontAxisValues", 3),
            ("DW_Face_Equals", 2),
        ] {
            assert_eq!(arg_count32(name), Some(slots), "{name}");
        }
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let (face, data) = face_of(&ctx, &mut m, "DejaVuSans.ttf");
        let face = face as u32;
        let (em, one) = (13.0f32.to_bits(), 1.0f32.to_bits());
        assert_eq!(call32(&ctx, &mut m, "DW_Face_GetRecommendedRenderingMode2", &[face, em, 96, 96, 0, 0, 0, 1, 0, 0x100, 0x104]), (OK, 11));
        assert_eq!((m.read_u32(0x100), m.read_u32(0x104)), (Some(5), Some(2)));
        let glyph = data.glyph_index('W' as u32);
        let _ = m.write_bytes(0x200, &glyph.to_le_bytes());
        assert_eq!(call32(&ctx, &mut m, "DW_Face_GetGdiCompatibleGlyphAdvances", &[face, em, one, 0, 0, 0, 1, 0x200, 0x300]), (OK, 9));
        assert_eq!(m.read_u32(0x300).map(|v| v as i32), Some(gdi_advance(&data, glyph, data.glyph_metrics(glyph)[1], 13.0, false, true)));
        assert_eq!(m.read_u32(0x300), Some(1733), "W: 11 pixels");
        assert_eq!(call32(&ctx, &mut m, "DW_Face_GetMetrics1", &[face, 0x400]), (0, 2));
        assert_eq!(m.read_bytes(0x400, 2), Some(data.units_per_em.to_le_bytes().to_vec()));
        assert_eq!(call32(&ctx, &mut m, "DW_Face_Equals", &[face, face]), (1, 2));
        // GetGlyphImageData's DWRITE_GLYPH_IMAGE_DATA is 56 bytes here.
        let _ = m.write_bytes(0x500, &[0xEE; 80]);
        assert_eq!(call32(&ctx, &mut m, "DW_Face_GetGlyphImageData", &[face, 3, 16, 16, 0x500, 0x540]), (OK, 6), "no PNG: empty data");
        assert_eq!(m.read_bytes(0x500, 56), Some(vec![0; 56]));
        assert_eq!(m.read_u32(0x538), Some(0xEEEE_EEEE), "nothing past the 56 bytes");
        assert_eq!(m.read_u32(0x540), Some(0), "the context pointer, 4 bytes");
        assert_eq!(m.read_u32(0x544), Some(0xEEEE_EEEE));
    }

    // ── Colour glyphs, font resources and face references (#369) ──

    /// A font with these tables added to its directory (offsets moved,
    /// checksums left: nothing reads them).
    fn with_tables(font: &[u8], extra: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
        let count = be16(font, 4) as usize;
        let shift = (16 * extra.len()) as u32;
        let mut out = font[..12].to_vec();
        out[4..6].copy_from_slice(&((count + extra.len()) as u16).to_be_bytes());
        for i in 0..count {
            let record = &font[12 + i * 16..28 + i * 16];
            out.extend(&record[..8]);
            out.extend((be32(record, 8) + shift).to_be_bytes());
            out.extend(&record[12..]);
        }
        let mut end = (font.len() as u32 + shift).next_multiple_of(4);
        let mut tables = Vec::new();
        for (tag, table) in extra {
            out.extend(tag.as_slice());
            out.extend(0u32.to_be_bytes());
            out.extend(end.to_be_bytes());
            out.extend((table.len() as u32).to_be_bytes());
            tables.extend(table);
            tables.resize(tables.len().next_multiple_of(4), 0);
            end += table.len().next_multiple_of(4) as u32;
        }
        out.extend(&font[12 + count * 16..]);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(tables);
        out
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const TEAL: [u8; 4] = [0, 128, 128, 102];

    /// Caladea Regular made a colour font: 'A' is 'B' in entry 0 under
    /// 'C' in the text's colour, 'D' is 'E' in entry 1; two palettes of
    /// two entries.
    fn colour_face<M: GuestMemory>(ctx: &ApiContext, m: &mut M, svg: Option<Vec<u8>>) -> (u64, std::sync::Arc<fonts::FaceData>, [u16; 5]) {
        let font = committed_font("Caladea-Regular.ttf");
        let plain = fonts::FaceData::parse(std::sync::Arc::new(font.clone()), 0);
        let g = ['A', 'B', 'C', 'D', 'E'].map(|c| plain.glyph_index(c as u32));
        assert!(g[0] < g[3], "base glyphs sorted");
        let colr = colr::tests::colr(&[(g[0], &[(g[1], 0), (g[2], colr::FOREGROUND)]), (g[3], &[(g[4], 1)])]);
        let cpal = colr::tests::cpal(&[&[RED, TEAL], &[[0, 0, 255, 255], [0, 255, 0, 255]]]);
        let mut extra = vec![(b"COLR", colr), (b"CPAL", cpal)];
        if let Some(svg) = svg {
            extra.push((b"SVG ", svg));
        }
        let bytes = std::sync::Arc::new(with_tables(&font, &extra));
        let set = add_set(ctx, vec![("COLOUR.TTF".into(), bytes.clone(), Origin::Local)]);
        (u64::from(face_object(ctx, m, set, 0, 0)), std::sync::Arc::new(fonts::FaceData::parse(bytes, 0)), g)
    }

    #[test]
    fn a_colour_face_has_its_palettes_and_says_which_glyphs_have_layers() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, _, g) = colour_face(&ctx, &mut m, None);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsColorFont", &[face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetColorPaletteCount", &[face]), 2);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntryCount", &[face]), 2);
        // (palette, first, count, &DWRITE_COLOR_F)
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 0, 2, 0x100]), S_OK);
        let entry = |m: &mut Sparse, at: u32| (0..4).map(|i| f32::from_bits(m.read_u32(at + i * 4).unwrap())).collect::<Vec<_>>();
        assert_eq!(entry(&mut m, 0x100), [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(entry(&mut m, 0x110), [0.0, 128.0 / 255.0, 128.0 / 255.0, 0.4]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 1, 1, 1, 0x200]), S_OK);
        assert_eq!(entry(&mut m, 0x200), [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 2, 0, 1, 0x200]), DWRITE_E_NOCOLOR, "no such palette");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntries", &[face, 0, 1, 2, 0x200]), E_INVALIDARG, "past the entries");
        // TrueType outlines and COLR layers; per glyph, layers only where
        // they are.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4);
        for (glyph, formats) in [(g[0], 5), (g[1], 1), (g[3], 5)] {
            assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, u64::from(glyph), 0, 100, 0x300]), S_OK);
            assert_eq!(m.read_u32(0x300), Some(formats), "glyph {glyph}");
        }
    }

    /// A DWRITE_GLYPH_RUN of `face` at `at` for pointers of `ps` bytes:
    /// its glyphs, advances and offsets after it.
    fn glyph_run<M: GuestMemory>(m: &mut M, ps: u32, at: u32, face: u64, em: f32, glyphs: &[u16], advances: &[f32], rtl: bool) {
        let n = glyphs.len() as u32;
        let (indices, adv) = (at + 0x100, at + 0x200);
        let _ = m.write_bytes(indices, &glyphs.iter().flat_map(|g| g.to_le_bytes()).collect::<Vec<u8>>());
        let _ = m.write_bytes(adv, &advances.iter().flat_map(|a| a.to_le_bytes()).collect::<Vec<u8>>());
        let _ = m.write_bytes(at, &vec![0; glyph_run_size(ps) as usize]);
        let _ = m.write_ptr(at, face);
        let _ = m.write_u32(at + ps, em.to_bits());
        let _ = m.write_u32(at + ps + 4, n);
        let _ = m.write_ptr(at + ps + 8, u64::from(indices));
        let _ = m.write_ptr(at + 2 * ps + 8, if advances.is_empty() { 0 } else { u64::from(adv) });
        let _ = m.write_u32(at + 4 * ps + 12, u32::from(rtl));
    }

    /// A DWRITE_COLOR_GLYPH_RUN1 as a program reads it: glyphs, advances,
    /// origin, colour, palette entry, format, measuring mode.
    #[derive(Debug, PartialEq)]
    struct ColourRun {
        glyphs: Vec<u16>,
        advances: Vec<f32>,
        origin: (f32, f32),
        colour: [f32; 4],
        entry: u16,
        format: u32,
        measuring: u32,
    }

    fn read_colour_run<M: GuestMemory>(m: &mut M, ps: u32, at: u32, face: u64) -> ColourRun {
        assert_eq!(m.read_ptr(at), Some(face), "the original run's face");
        let n = m.read_u32(at + ps + 4).unwrap() as usize;
        let indices = m.read_ptr(at + ps + 8).unwrap() as u32;
        let advances = m.read_ptr(at + 2 * ps + 8).unwrap() as u32;
        let f = |m: &mut M, a: u32| f32::from_bits(m.read_u32(a).unwrap());
        let g = at + glyph_run_size(ps);
        assert_eq!(m.read_ptr(g), Some(0), "no description");
        let base = colour_run_base(ps);
        ColourRun {
            glyphs: m.read_bytes(indices, n * 2).unwrap().chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect(),
            advances: (0..n as u32).map(|i| f(m, advances + 4 * i)).collect(),
            origin: (f(m, g + ps), f(m, g + ps + 4)),
            colour: [0, 1, 2, 3].map(|i| f(m, g + ps + 8 + 4 * i)),
            entry: m.read_bytes(g + ps + 24, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap(),
            format: m.read_u32(at + base).unwrap(),
            measuring: m.read_u32(at + base + 4).unwrap(),
        }
    }

    #[test]
    fn colour_run_structures_are_laid_out_as_windows_has_them() {
        // DWRITE_COLOR_GLYPH_RUN1's x64 _pad after paletteIndex (mingw's
        // dwrite_3.idl): the format at 88; on x86 at 64.
        assert_eq!((glyph_run_size(8), colour_run_base(8), colour_run_size(8)), (48, 88, 96));
        assert_eq!((glyph_run_size(4), colour_run_base(4), colour_run_size(4)), (32, 64, 72));
    }

    /// A 64-bit program's memory and its XMM registers.
    struct Floats {
        m: Sparse,
        xmm: [u64; 4],
    }

    impl GuestMemory for Floats {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.m.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.m.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.m.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            8
        }
        fn xmm(&mut self, index: usize) -> u64 {
            self.xmm[index]
        }
    }

    #[test]
    fn a_run_with_colour_glyphs_becomes_its_plain_glyphs_then_each_layer() {
        let (ctx, m) = crate::win32::nt6::testing::x64();
        let mut m = Floats { m, xmm: [0; 4] };
        let x64_call = |ctx: &ApiContext, m: &mut Floats, name: &str, args: &[u64]| super::call(ctx, m, name, args).and_then(|o| o.wide).unwrap();
        let (face, _, g) = colour_face(&ctx, &mut m, None);
        assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = m.read_u64(0x100).unwrap();
        // 'E', 'A' (colour), 'B', at (100, 50): the FLOATs in XMM1, XMM2.
        glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[4], g[0], g[1]], &[10.0, 12.0, 9.0], false);
        m.xmm[1] = u64::from(100.0f32.to_bits());
        m.xmm[2] = u64::from(50.0f32.to_bits());
        // (x, y, run, description, measuring, transform, palette, &enum)
        assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 1, 0, 0, 0x180]), S_OK);
        let runs = m.read_u64(0x180).unwrap();
        let _ = m.write_bytes(0x200, &guid_bytes("7c5f86da-c7a1-4f05-b8e1-55a179fe5a35"));
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_QueryInterface", &[runs, 0x200, 0x208]), S_OK, "an IDWriteColorGlyphRunEnumerator1");
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x210]), E_NOT_VALID_STATE, "before MoveNext");
        let mut got = Vec::new();
        loop {
            assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x218]), S_OK);
            if m.read_u32(0x218) == Some(0) {
                break;
            }
            assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x210]), S_OK);
            let at = m.read_u64(0x210).unwrap() as u32;
            assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x220]), S_OK);
            assert_eq!(m.read_u64(0x220), Some(u64::from(at)), "the same run for both");
            got.push(read_colour_run(&mut m, 8, at, face));
        }
        let red = [1.0, 0.0, 0.0, 1.0];
        assert_eq!(
            got,
            [
                // The plain glyphs, E taking A's advance to keep B's place.
                ColourRun { glyphs: vec![g[4], g[1]], advances: vec![22.0, 9.0], origin: (100.0, 50.0), colour: [0.0; 4], entry: 0xFFFF, format: 1, measuring: 1 },
                ColourRun { glyphs: vec![g[1]], advances: vec![12.0], origin: (110.0, 50.0), colour: red, entry: 0, format: 4, measuring: 1 },
                ColourRun { glyphs: vec![g[2]], advances: vec![12.0], origin: (110.0, 50.0), colour: [0.0; 4], entry: 0xFFFF, format: 4, measuring: 1 },
            ]
        );
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x218]), S_OK);
        assert_eq!(m.read_u32(0x218), Some(0), "still at the end");
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x210]), E_NOT_VALID_STATE);
        // The second palette; no advances given: the design ones at 20.
        glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[0], g[3]], &[], false);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, 1, 0x188]), S_OK);
        let second = m.read_u64(0x188).unwrap();
        let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
        let data = face_data(&ctx, &db_of(&ctx, set), 0);
        let a_advance = data.glyph_metrics(g[0])[1] as f32 * 20.0 / f32::from(data.units_per_em);
        let mut origins = Vec::new();
        while x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[second, 0x218]) == S_OK && m.read_u32(0x218) == Some(1) {
            x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[second, 0x210]);
            let at = m.read_u64(0x210).unwrap() as u32;
            let run = read_colour_run(&mut m, 8, at, face);
            origins.push((run.glyphs[0], run.origin.0, run.colour));
        }
        let blue = [0.0, 0.0, 1.0, 1.0];
        assert_eq!(origins, [(g[1], 100.0, blue), (g[2], 100.0, [0.0; 4]), (g[4], 100.0 + a_advance, [0.0, 1.0, 0.0, 1.0])]);
        // Released for the last time: its runs go.
        let used = ctx.shared.borrow().heap.blocks().len();
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_Release", &[second]), 0);
        assert_eq!(ctx.shared.borrow().heap.blocks().len(), used - 2, "the runs and the object");
        assert!(object_in(&ctx, second).is_none());
        // Kept while a reference is left.
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_AddRef", &[runs]), 2);
        assert_eq!(x64_call(&ctx, &mut m, "DW_ColorRuns_Release", &[runs]), 1);
        assert!(object_in(&ctx, runs).is_some());
    }

    #[test]
    fn a_run_without_colour_glyphs_or_of_a_plain_font_is_nocolor() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, _, g) = colour_face(&ctx, &mut m, None);
        let (plain, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), S_OK);
        let factory = m.read_u64(0x100).unwrap();
        let translate = |m: &mut Sparse, palette: u64| {
            let _ = m.write_u64(0x180, 0xEE);
            let hr = x64_call(&ctx, m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, palette, 0x180]);
            (hr, m.read_u64(0x180))
        };
        glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[1], g[2]], &[1.0, 1.0], false);
        assert_eq!(translate(&mut m, 0), (DWRITE_E_NOCOLOR, Some(0)));
        glyph_run(&mut m, 8, 0x1000, plain, 20.0, &[g[0]], &[1.0], false);
        assert_eq!(translate(&mut m, 0), (DWRITE_E_NOCOLOR, Some(0)));
        glyph_run(&mut m, 8, 0x1000, face, 20.0, &[g[0]], &[1.0], false);
        assert_eq!(translate(&mut m, 2), (E_INVALIDARG, Some(0)), "no third palette");
    }

    #[test]
    fn a_32_bit_program_translates_a_run_with_its_floats_in_slots() {
        assert_eq!(arg_count32("DW_Factory_TranslateColorGlyphRun"), Some(9));
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let (face, _, g) = colour_face(&ctx, &mut m, None);
        assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x100]), (OK, 3));
        let factory = m.read_u32(0x100).unwrap();
        glyph_run(&mut m, 4, 0x1000, face, 16.0, &[g[0]], &[8.0], true);
        let (x, y) = (5.0f32.to_bits(), 7.0f32.to_bits());
        assert_eq!(call32(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, x, y, 0x1000, 0, 0, 0, 0, 0x180]), (OK, 9));
        let runs = m.read_u32(0x180).unwrap();
        assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x188]), (OK, 2));
        assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x18C]), (OK, 2));
        let at = m.read_u32(0x18C).unwrap();
        let run = read_colour_run(&mut m, 4, at, u64::from(face as u32));
        assert_eq!(run, ColourRun { glyphs: vec![g[1]], advances: vec![8.0], origin: (5.0, 7.0), colour: [1.0, 0.0, 0.0, 1.0], entry: 0, format: 4, measuring: 0 });
        assert_eq!(m.read_u32(at + 28), Some(1), "the bidi level kept");
        assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x188]), (OK, 2));
        assert_eq!(call32(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun", &[runs, 0x18C]), (OK, 2));
        assert_eq!(m.read_u32(0x18C), Some(at + 72), "72 bytes a run");
    }

    #[test]
    fn glyph_image_data_is_svg_or_bitmaps_only_and_empty_when_missing() {
        let doc = b"<svg xmlns='http://www.w3.org/2000/svg'/>";
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let plain = fonts::FaceData::parse(std::sync::Arc::new(committed_font("Caladea-Regular.ttf")), 0);
        let a = plain.glyph_index('A' as u32);
        let mut svg = vec![0, 0, 0, 0, 0, 10, 0, 0, 0, 0, 0, 1];
        svg.extend([a.to_be_bytes(), a.to_be_bytes()].concat());
        svg.extend(14u32.to_be_bytes());
        svg.extend((doc.len() as u32).to_be_bytes());
        svg.extend(doc);
        let (face, data, g) = colour_face(&ctx, &mut m, Some(svg));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4 | 8);
        let image = |m: &mut Sparse, glyph: u16, format: u64| {
            let _ = m.write_bytes(0x400, &[0xEE; 72]);
            let _ = m.write_u64(0x480, 0xEE);
            x64_call(&ctx, m, "DW_Face_GetGlyphImageData", &[face, u64::from(glyph), 32, format, 0x400, 0x480])
        };
        // Outlines and layers are drawn, not handed out; one format at a time.
        for format in [1, 2, 4, 8 | 16, 0] {
            assert_eq!(image(&mut m, g[0], format), E_INVALIDARG, "{format}");
            assert_eq!((m.read_bytes(0x400, 64), m.read_u64(0x480)), (Some(vec![0; 64]), Some(0)));
        }
        // A format the glyph has not: empty data, no context.
        assert_eq!(image(&mut m, g[0], 16), S_OK);
        assert_eq!((m.read_bytes(0x400, 64), m.read_u64(0x480)), (Some(vec![0; 64]), Some(0)));
        assert_eq!(image(&mut m, g[1], 8), S_OK);
        assert_eq!(m.read_bytes(0x400, 64), Some(vec![0; 64]));
        // 'A's SVG document, in design units.
        assert_eq!(image(&mut m, g[0], 8), S_OK);
        let at = m.read_u64(0x400).unwrap() as u32;
        assert_eq!(m.read_bytes(at, doc.len()), Some(doc.to_vec()));
        let upem = u32::from(data.units_per_em);
        assert_eq!([0x408, 0x40C, 0x410, 0x414, 0x418].map(|a| m.read_u32(a).unwrap()), [doc.len() as u32, 0, upem, upem, upem]);
        assert_ne!(m.read_u64(0x480), Some(0), "a context to release");
        assert_eq!(m.read_bytes(0x440, 8), Some(vec![0xEE; 8]), "nothing past the 64 bytes");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_ReleaseGlyphImageData", &[face, at as u64]), 0);
        assert_eq!(image(&mut m, g[0], 8), S_OK);
        assert_eq!(m.read_u64(0x400), Some(u64::from(at)), "the same copy again");
    }

    #[test]
    fn a_face_gives_its_font_resource_and_a_reference_that_make_it_again() {
        // Firefox makes faces of other variation values through the
        // resource (#358): IDWriteFontFace5::GetFontResource.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, _) = face_of(&ctx, &mut m, "Caladea-Bold.ttf");
        let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
        let size = committed_font("Caladea-Bold.ttf").len() as u64;
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
        let resource = m.read_u64(0x100).unwrap();
        let _ = m.write_bytes(0x200, &guid_bytes("1f803a76-6871-48e8-987f-b975551c50f2"));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_QueryInterface", &[resource, 0x200, 0x208]), S_OK);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontFaceIndex", &[resource]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisCount", &[resource]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_HasVariations", &[resource]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x300, 0]), S_OK);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 0, 0x310]), E_INVALIDARG);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontFile", &[resource, 0x318]), S_OK);
        let file = m.read_u64(0x318).unwrap();
        assert!(matches!(object_in(&ctx, file), Some((Object::File(0), s)) if s == set));
        // (simulations, axis values, count, &face): bold simulated.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 1, 0, 0, 0x320]), S_OK);
        assert_eq!(m.read_u64(0x320), Some(u64::from(face_object(&ctx, &mut m, set, 0, 1))));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0, 0, 0x320]), S_OK);
        assert_eq!(m.read_u64(0x320), Some(face), "the face itself");
        // A reference: its face again, its file and simulations.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x330]), S_OK);
        let reference = m.read_u64(0x330).unwrap();
        for iid in ["5e7fa7ca-dde3-424c-89f0-9fcd6fed58cd", "c081fe77-2fd1-41ac-a5a3-34983c4ba61a"] {
            let _ = m.write_bytes(0x200, &guid_bytes(iid));
            assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_QueryInterface", &[reference, 0x200, 0x208]), S_OK, "{iid}");
        }
        for method in ["CreateFontFace", "CreateFontFace1"] {
            let _ = m.write_u64(0x338, 0);
            assert_eq!(x64_call(&ctx, &mut m, &format!("DW_Reference_{method}"), &[reference, 0x338]), S_OK);
            assert_eq!(m.read_u64(0x338), Some(face), "{method}");
        }
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFaceWithSimulations", &[reference, 2, 0x338]), S_OK);
        assert_eq!(m.read_u64(0x338), Some(u64::from(face_object(&ctx, &mut m, set, 0, 2))));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetSimulations", &[reference]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontFaceIndex", &[reference]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFileSize", &[reference]), size);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetLocalFileSize", &[reference]), size);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetLocality", &[reference]), 2, "local");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValueCount", &[reference]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_EnqueueFontDownloadRequest", &[reference]), S_OK);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFaceReference", &[resource, 1, 0, 0, 0x340]), S_OK);
        let simulated = m.read_u64(0x340).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetSimulations", &[simulated]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x348]), S_OK);
        let again = m.read_u64(0x348).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, again]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, simulated]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, face]), 0, "a face is no reference");
    }

    // ── Variable fonts (#374) ──

    /// DWRITE_FONT_AXIS_VALUEs (tag, FLOAT) at `at`.
    fn put_axis_values(m: &mut Sparse, at: u32, values: &[(&[u8; 4], f32)]) {
        let bytes: Vec<u8> = values.iter().flat_map(|(tag, v)| [u32::from_le_bytes(**tag).to_le_bytes(), v.to_le_bytes()].concat()).collect();
        let _ = m.write_bytes(at, &bytes);
    }

    fn read_f32s(m: &mut Sparse, at: u32, n: usize) -> Vec<f32> {
        (0..n).map(|i| f32::from_bits(m.read_u32(at + i as u32 * 4).unwrap())).collect()
    }

    #[test]
    fn a_variable_fonts_resource_reports_its_axes() {
        // Noto Emoji: one axis, weight 300 to 700, 400 by default
        // ("Weight", name 256).
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, _) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
        let resource = m.read_u64(0x100).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisCount", &[resource]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_HasVariations", &[resource]), 1);
        let wght = u32::from_le_bytes(*b"wght");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x200, 1]), S_OK);
        assert_eq!(m.read_u32(0x200), Some(wght));
        assert_eq!(read_f32s(&mut m, 0x204, 1), [400.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetDefaultFontAxisValues", &[resource, 0x200, 0]), E_NOT_SUFFICIENT_BUFFER);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisRanges", &[resource, 0x210, 1]), S_OK);
        assert_eq!(m.read_u32(0x210), Some(wght));
        assert_eq!(read_f32s(&mut m, 0x214, 2), [300.0, 700.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisRanges", &[resource, 0x210, 0]), E_NOT_SUFFICIENT_BUFFER);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisAttributes", &[resource, 0]), 1, "variable, not hidden");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetFontAxisAttributes", &[resource, 1]), 0, "no such axis");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 0, 0x220]), S_OK);
        let names = m.read_u64(0x220).unwrap();
        assert!(matches!(object_in(&ctx, names), Some((Object::Strings(s), _)) if s == vec![("en-us".to_string(), "Weight".to_string())]));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisNames", &[resource, 1, 0x220]), E_INVALIDARG);
        assert_eq!(m.read_u64(0x220), Some(0));
        // The face from the font is the default instance.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_HasVariations", &[face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValueCount", &[face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x230, 1]), S_OK);
        assert_eq!((m.read_u32(0x230), read_f32s(&mut m, 0x234, 1)), (Some(wght), vec![400.0]));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[face, 0x230, 0]), E_NOT_SUFFICIENT_BUFFER);
    }

    #[test]
    fn a_face_made_at_axis_values_keeps_them_and_draws_its_glyphs_there() {
        // Firefox's font-variation-settings: IDWriteFontResource::
        // CreateFontFace with the values; the face is that instance.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
        let set = ctx.shared.borrow().ext.get::<State>().objects[&(face as u32)].2;
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
        let resource = m.read_u64(0x100).unwrap();
        // wght 700 and an axis the font lacks (left out).
        put_axis_values(&mut m, 0x200, &[(b"wdth", 75.0), (b"wght", 700.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 2, 0x300]), S_OK);
        let bold = m.read_u64(0x300).unwrap();
        assert_ne!(bold, face);
        // The face of the collection's Bold, Noto Emoji's named instance
        // at 700 (#392): its third face, after the default and Light.
        assert_eq!(db_of(&ctx, set).faces[2].face_name, "Bold");
        assert!(matches!(object_in(&ctx, bold), Some((Object::Face(2, 0), s)) if s == set));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[bold, 0x310, 1]), S_OK);
        assert_eq!(read_f32s(&mut m, 0x314, 1), [700.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[bold]), 700);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[face]), u64::from(db_of(&ctx, set).faces[0].weight));
        // The same values again: the same face; equal to no other.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 2, 0x308]), S_OK);
        assert_eq!(m.read_u64(0x308), Some(bold));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[bold, face]), 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_Equals", &[bold, bold]), 1);
        // Beyond the range: clamped; the default value: the default face.
        put_axis_values(&mut m, 0x200, &[(b"wght", 2000.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x308]), S_OK);
        assert_eq!(m.read_u64(0x308), Some(bold));
        put_axis_values(&mut m, 0x200, &[(b"wght", 400.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x308]), S_OK);
        assert_eq!(m.read_u64(0x308), Some(face));
        // Its glyphs' metrics are the instance's, not the default's.
        let glyph = data.glyph_index(u32::from('#'));
        let coords = data.normalize(&[700.0]);
        assert_eq!(coords, [1.0]);
        let _ = m.write_bytes(0x400, &glyph.to_le_bytes());
        let metrics = |m: &mut Sparse, f: u64| {
            assert_eq!(x64_call(&ctx, m, "DW_Face_GetDesignGlyphMetrics", &[f, 0x400, 1, 0x410]), S_OK);
            (0..7).map(|i| m.read_u32(0x410 + i * 4).unwrap() as i32).collect::<Vec<i32>>()
        };
        assert_eq!(metrics(&mut m, bold), data.glyph_metrics_at(glyph, &coords).to_vec());
        assert_eq!(metrics(&mut m, face), data.glyph_metrics(glyph).to_vec());
        assert_ne!(metrics(&mut m, bold), metrics(&mut m, face));
        // A reference to it makes it again.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[bold, 0x500]), S_OK);
        let reference = m.read_u64(0x500).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValueCount", &[reference]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_GetFontAxisValues", &[reference, 0x510, 1]), S_OK);
        assert_eq!(read_f32s(&mut m, 0x514, 1), [700.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFace", &[reference, 0x520]), S_OK);
        assert_eq!(m.read_u64(0x520), Some(bold));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face, 0x508]), S_OK);
        let plain = m.read_u64(0x508).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, plain]), 0);
        // And one made from the resource with values.
        put_axis_values(&mut m, 0x200, &[(b"wght", 700.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFaceReference", &[resource, 0, 0x200, 1, 0x530]), S_OK);
        let made = m.read_u64(0x530).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_Equals", &[reference, made]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Reference_CreateFontFaceWithSimulations", &[made, 0, 0x538]), S_OK);
        assert_eq!(m.read_u64(0x538), Some(bold));
    }

    fn strings_of(ctx: &ApiContext, object: u64) -> Vec<String> {
        match object_in(ctx, object) {
            Some((Object::Strings(list), _)) => list.into_iter().map(|(_, text)| text).collect(),
            other => panic!("no strings: {other:?}"),
        }
    }

    /// A collection of OTW's test variable font (#392): Test Var, its
    /// default instance Regular (400) and named Thin (100), Bold (700)
    /// and Black (900); and that collection's family.
    fn test_var_family(ctx: &ApiContext, m: &mut Sparse) -> (usize, u64) {
        let bytes = std::sync::Arc::new(crate::win32::fontvar::test_font::full_variable_font());
        let set = add_set(ctx, vec![("TESTVAR.TTF".into(), bytes, Origin::Local)]);
        (set, u64::from(new_object(ctx, m, set, Object::Family(0))))
    }

    #[test]
    fn a_variable_fonts_named_instances_are_fonts_of_its_family() {
        // As Windows lists Bahnschrift Light and SemiBold: each named
        // instance a font, with its own names, weight and metrics.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (set, family) = test_var_family(&ctx, &mut m);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFontCount", &[family]), 4);
        let mut fonts = Vec::new();
        for i in 0..4 {
            assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFont", &[family, i, 0x100]), S_OK);
            let font = m.read_u64(0x100).unwrap();
            assert_eq!(x64_call(&ctx, &mut m, "DW_Font_GetFaceNames", &[font, 0x108]), S_OK);
            let name = strings_of(&ctx, m.read_u64(0x108).unwrap()).concat();
            fonts.push((font, name, x64_call(&ctx, &mut m, "DW_Font_GetWeight", &[font])));
        }
        let names: Vec<(&str, u64)> = fonts.iter().map(|(_, n, w)| (n.as_str(), *w)).collect();
        assert_eq!(names, [("Regular", 400), ("Thin", 100), ("Bold", 700), ("Black", 900)]);
        // The matching font for a weight is the instance's.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Family_GetFirstMatchingFont", &[family, 700, 5, 0, 0x110]), S_OK);
        assert!(matches!(object_in(&ctx, m.read_u64(0x110).unwrap()), Some((Object::Font(2), _))));
        // DWRITE_FONT_METRICS: units per em, then the ascent, MVAR's
        // at the instance; the x-height sixth.
        let metrics = |m: &mut Sparse, method: &str, object: u64| {
            assert_eq!(x64_call(&ctx, m, method, &[object, 0x200]), S_OK);
            (0..6).map(|i| m.read_bytes(0x200 + i * 2, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap()).collect::<Vec<u16>>()
        };
        assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[0].0), [1000, 900, 250, 0, 650, 450]);
        assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[2].0), [1000, 960, 250, 0, 650, 480]);
        assert_eq!(metrics(&mut m, "DW_Font_GetMetrics", fonts[3].0), [1000, 1000, 250, 0, 650, 500]);
        // The face of the Bold font is the instance at 700: its axis
        // values, metrics and glyphs; the face the resource makes at 700
        // is the same.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_CreateFontFace", &[fonts[2].0, 0x300]), S_OK);
        let bold = m.read_u64(0x300).unwrap();
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontAxisValues", &[bold, 0x310, 1]), S_OK);
        assert_eq!(read_f32s(&mut m, 0x314, 1), [700.0]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetWeight", &[bold]), 700);
        assert_eq!(metrics(&mut m, "DW_Face_GetMetrics", bold), [1000, 960, 250, 0, 650, 480]);
        let _ = m.write_bytes(0x400, &1u16.to_le_bytes());
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphMetrics", &[bold, 0x400, 1, 0x410, 0]), S_OK);
        assert_eq!(m.read_u32(0x414), Some(660), "glyph 1's advance at 700");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[bold, 0x320]), S_OK);
        let resource = m.read_u64(0x320).unwrap();
        put_axis_values(&mut m, 0x330, &[(b"wght", 700.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x340]), S_OK);
        assert_eq!(m.read_u64(0x340), Some(bold));
        // At the defaults: the Regular font's face; at values no instance
        // has: the default's face, its metrics varied there.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Font_CreateFontFace", &[fonts[0].0, 0x348]), S_OK);
        let regular = m.read_u64(0x348).unwrap();
        put_axis_values(&mut m, 0x330, &[(b"wght", 400.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x350]), S_OK);
        assert_eq!(m.read_u64(0x350), Some(regular));
        put_axis_values(&mut m, 0x330, &[(b"wght", 650.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x330, 1, 0x358]), S_OK);
        let between = m.read_u64(0x358).unwrap();
        assert!(matches!(object_in(&ctx, between), Some((Object::Face(0, 0), s)) if s == set));
        assert_eq!(metrics(&mut m, "DW_Face_GetMetrics", between), [1000, 950, 250, 0, 650, 475]);
        // The file holds one face, whatever its instances.
        let file = u64::from(new_object(&ctx, &mut m, set, Object::File(0)));
        assert_eq!(x64_call(&ctx, &mut m, "DW_File_Analyze", &[file, 0x360, 0x364, 0x368, 0x36C]), S_OK);
        assert_eq!(m.read_u32(0x36C), Some(1));
    }

    #[test]
    fn stat_names_an_axiss_values_on_the_font_resource() {
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (set, _) = test_var_family(&ctx, &mut m);
        let face = u64::from(face_object(&ctx, &mut m, set, 0, 0));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
        let resource = m.read_u64(0x100).unwrap();
        // Thin (100), Regular (400) and Bold (600 to 800); STAT's
        // combination of several axes' values is none of them.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNameCount", &[resource, 0]), 3);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNameCount", &[resource, 1]), 0, "no such axis");
        let wght = u32::from_le_bytes(*b"wght");
        let mut found = Vec::new();
        for i in 0..3 {
            assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNames", &[resource, 0, i, 0x200, 0x210]), S_OK);
            assert_eq!(m.read_u32(0x200), Some(wght));
            let range = read_f32s(&mut m, 0x204, 2);
            found.push((range[0], range[1], strings_of(&ctx, m.read_u64(0x210).unwrap()).concat()));
        }
        assert_eq!(found, [(100.0, 100.0, "Thin".to_string()), (400.0, 400.0, "Regular".to_string()), (600.0, 800.0, "Bold".to_string())]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_GetAxisValueNames", &[resource, 0, 3, 0x200, 0x210]), E_INVALIDARG);
        assert_eq!((m.read_u32(0x200), m.read_u64(0x210)), (Some(0), Some(0)));
    }

    #[test]
    fn an_instances_sideways_advances_are_vvars() {
        // Glyph 1 is 1000 high, 1040 at 900 (VVAR); glyph 2 does not
        // vary.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (set, _) = test_var_family(&ctx, &mut m);
        let black = u64::from(instance_object(&ctx, &mut m, set, 0, 0, vec![900.0]));
        assert!(matches!(object_in(&ctx, black), Some((Object::Face(3, 0), _))), "the named Black");
        let regular = u64::from(face_object(&ctx, &mut m, set, 0, 0));
        let _ = m.write_bytes(0x100, &[1, 0, 2, 0]);
        let heights = |m: &mut Sparse, face: u64| {
            assert_eq!(x64_call(&ctx, m, "DW_Face_GetDesignGlyphAdvances", &[face, 2, 0x100, 0x200, 1]), S_OK);
            [m.read_u32(0x200).unwrap(), m.read_u32(0x204).unwrap()]
        };
        assert_eq!(heights(&mut m, regular), [1000, 1000]);
        assert_eq!(heights(&mut m, black), [1040, 1000]);
        // Its vertical origin stays 100 above the square's top.
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetDesignGlyphMetrics", &[black, 0x100, 1, 0x300, 1]), S_OK);
        assert_eq!(m.read_u32(0x310), Some(1040));
        assert_eq!(m.read_u32(0x318), Some(600));
    }

    #[test]
    fn an_instances_outline_is_its_glyphs_at_its_axis_values() {
        // GetGlyphRunOutline of the wght 700 face: the figures of the
        // outline at 700, not the default's.
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let (face, data) = face_of(&ctx, &mut m, "NotoEmoji-Regular.ttf");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetFontResource", &[face, 0x100]), S_OK);
        let resource = m.read_u64(0x100).unwrap();
        put_axis_values(&mut m, 0x200, &[(b"wght", 700.0)]);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Resource_CreateFontFace", &[resource, 0, 0x200, 1, 0x300]), S_OK);
        let bold = m.read_u64(0x300).unwrap() as u32;
        let glyph = data.glyph_index(u32::from('#'));
        let em = 26.0f32;
        let scale = em / f32::from(data.units_per_em);
        let expected = outline_figures(&data.outline_at(glyph, &[1.0]), |x, y| (x * scale, -y * scale));
        assert_ne!(expected, outline_figures(&data.outline(glyph), |x, y| (x * scale, -y * scale)));
        // The program's sink (as in a_geometry_sink_hears_each_figure_
        // with_runs_of_lines_and_beziers), the em size in XMM1.
        struct EmSink(Sink, f32);
        impl GuestMemory for EmSink {
            fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
                self.0.read_bytes(va, len)
            }
            fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
                self.0.write_bytes(va, bytes)
            }
            fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
                self.0.write_u32(va, value)
            }
            fn ptr_size(&self) -> u32 {
                8
            }
            fn xmm(&mut self, index: usize) -> u64 {
                if index == 1 { u64::from(self.1.to_bits()) } else { 0 }
            }
            fn call_guest_wide(&mut self, func: u32, args: &[u64]) -> Option<u64> {
                self.0.call_guest_wide(func, args)
            }
        }
        let mut sink = EmSink(Sink { memory: m, calls: Vec::new() }, em);
        let (object, table) = (0x5000u32, 0x6000u32);
        let _ = sink.write_bytes(object, &(table as u64).to_le_bytes());
        for slot in 0..10u32 {
            let _ = sink.write_bytes(table + slot * 8, &(slot as u64).to_le_bytes());
        }
        let _ = sink.write_bytes(0x400, &glyph.to_le_bytes());
        // (em, indices, advances, offsets, count, sideways, rtl, sink)
        let result = super::call(&ctx, &mut sink, "DW_Face_GetGlyphRunOutline", &[u64::from(bold), 0, 0x400, 0, 0, 1, 0, 0, u64::from(object)]);
        assert_eq!(result.and_then(|o| o.wide), Some(S_OK));
        let point = |p: (f32, f32)| p.0.to_bits() as u64 | (p.1.to_bits() as u64) << 32;
        let starts: Vec<u64> = sink.0.calls.iter().filter(|c| c.0 == 5).map(|c| c.1[1]).collect();
        assert_eq!(starts, expected.iter().map(|f| point(f.start)).collect::<Vec<u64>>());
    }

    #[test]
    fn references_and_resources_have_their_slots_and_32_bit_stack_slots() {
        let slot = |kind: Kind, name: &str| 3 + methods(kind).iter().position(|m| *m == name).unwrap();
        assert_eq!(slot(Kind::Resource, "CreateFontFaceReference"), 14);
        assert_eq!(slot(Kind::Reference, "EnqueueFileFragmentDownloadRequest"), 16);
        assert_eq!(slot(Kind::Reference, "CreateFontFace1"), 17, "IDWriteFontFaceReference1's first");
        assert_eq!(slot(Kind::Reference, "GetFontAxisValues"), 19);
        assert_eq!(slot(Kind::ColorRuns, "GetCurrentRun1"), 5);
        for (name, slots) in [
            ("DW_Resource_GetFontFile", 2),
            ("DW_Resource_GetAxisValueNames", 5),
            ("DW_Resource_CreateFontFace", 5),
            ("DW_Reference_CreateFontFaceWithSimulations", 3),
            ("DW_Reference_GetFileSize", 1),
            ("DW_Reference_EnqueueCharacterDownloadRequest", 3),
            // Two UINT64s by value: two slots each.
            ("DW_Reference_EnqueueFileFragmentDownloadRequest", 5),
            ("DW_ColorRuns_MoveNext", 2),
            ("DW_ColorRuns_GetCurrentRun1", 2),
        ] {
            assert_eq!(arg_count32(name), Some(slots), "{name}");
        }
        // A UINT64 result: all of it (EDX:EAX for a 32-bit caller).
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        let (face, _) = face_of(&ctx, &mut m, "Caladea-Regular.ttf");
        assert_eq!(call32(&ctx, &mut m, "DW_Face_GetFontFaceReference", &[face as u32, 0x100]), (OK, 2));
        let reference = m.read_u32(0x100).unwrap();
        let outcome = super::call(&ctx, &mut m, "DW_Reference_GetFileSize", &[u64::from(reference)]).unwrap();
        assert_eq!((outcome.wide, outcome.arg_count), (Some(committed_font("Caladea-Regular.ttf").len() as u64), 1));
        assert_eq!(call32(&ctx, &mut m, "DW_Reference_EnqueueFileFragmentDownloadRequest", &[reference, 0, 1, 16, 0]), (OK, 5));
    }

    /// Firefox's own colour emoji font, as OTW reads it: set
    /// OTW_FIREFOX_DIR to Firefox's program folder.
    #[test]
    #[ignore = "needs Firefox's program folder (OTW_FIREFOX_DIR)"]
    fn twemoji_mozilla_is_a_colour_font_whose_emoji_translate_to_layers() {
        let Some(dir) = std::env::var_os("OTW_FIREFOX_DIR") else { return };
        let bytes = std::fs::read(std::path::Path::new(&dir).join("fonts").join("TwemojiMozilla.ttf")).expect("TwemojiMozilla.ttf");
        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        let set = add_set(&ctx, vec![("TWEMOJIMOZILLA.TTF".into(), std::sync::Arc::new(bytes), Origin::Local)]);
        let face = u64::from(face_object(&ctx, &mut m, set, 0, 0));
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_IsColorFont", &[face]), 1);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetColorPaletteCount", &[face]), 1);
        let entries = x64_call(&ctx, &mut m, "DW_Face_GetPaletteEntryCount", &[face]);
        assert!(entries > 100, "{entries} entries");
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormats", &[face]), 1 | 4);
        // U+1F600 GRINNING FACE: its glyph and its layers.
        let _ = m.write_u32(0x100, 0x1F600);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphIndices", &[face, 0x100, 1, 0x110]), S_OK);
        let glyph = m.read_bytes(0x110, 2).map(|b| u16::from_le_bytes([b[0], b[1]])).unwrap();
        assert_ne!(glyph, 0);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Face_GetGlyphImageFormatsOfGlyph", &[face, u64::from(glyph), 0, 100, 0x120]), S_OK);
        assert_eq!(m.read_u32(0x120), Some(1 | 4));
        assert_eq!(x64_call(&ctx, &mut m, "DWriteCreateFactory", &[0, 0, 0x130]), S_OK);
        let factory = m.read_u64(0x130).unwrap();
        glyph_run(&mut m, 8, 0x1000, face, 32.0, &[glyph], &[], false);
        assert_eq!(x64_call(&ctx, &mut m, "DW_Factory_TranslateColorGlyphRun", &[factory, 0, 0, 0x1000, 0, 0, 0, 0, 0x140]), S_OK);
        let runs = m.read_u64(0x140).unwrap();
        let mut layers = Vec::new();
        while x64_call(&ctx, &mut m, "DW_ColorRuns_MoveNext", &[runs, 0x148]) == S_OK && m.read_u32(0x148) == Some(1) {
            x64_call(&ctx, &mut m, "DW_ColorRuns_GetCurrentRun1", &[runs, 0x150]);
            let at = m.read_u64(0x150).unwrap() as u32;
            let run = read_colour_run(&mut m, 8, at, face);
            assert_eq!((run.format, run.glyphs.len()), (4, 1));
            assert!(run.entry == 0xFFFF || run.colour[3] > 0.0, "{run:?}");
            layers.push(run.glyphs[0]);
        }
        eprintln!("U+1F600: glyph {glyph}, layers {layers:?}");
        assert!(layers.len() >= 2, "{layers:?}");
    }
    #[test]
    fn directwrite_calls_reach_it_through_the_dll_registry() {
        // DirectWrite registers with the core (#401): a 32-bit program's
        // call runs the 64-bit code, a 64-bit one's goes with the other
        // leaves, its FLOAT getters have their own 32-bit code and its COM
        // methods are entry points of every process image.
        use crate::kernel::{pe::ImportName, syscall::{Args, SystemCalls}};
        let import = |name: &str| ImportName::ByName(name.into());
        let (ctx, mut m) = crate::win32::nt6::testing::x86();
        assert_eq!(call32(&ctx, &mut m, "DWriteCreateFactory", &[0, 0x50, 0x100]), (OK, 3));
        assert_ne!(m.read_u32(0x100), Some(0));
        assert_eq!(ctx.shared.borrow().ext.get::<State>().objects.len(), 1, "the factory, in the leaf's state");
        // Not one of its functions by name: nothing, as before.
        assert_eq!(crate::win32::arg_count("DWrite.dll", &ImportName::Ordinal(1)), None);
        assert!(crate::win32::dlls::registry::native32("DWRITE.DLL", "DW_Params_GetGamma").is_some_and(|native| native.is_some()));
        assert_eq!(crate::win32::dlls::registry::native32("DWrite.dll", "DW_Params_GetPixelGeometry").map(|native| native.is_some()), Some(false));
        assert!(crate::win32::dlls::registry::native32("gdi32.dll", "DW_Params_GetGamma").is_none());

        let (ctx, mut m) = crate::win32::nt6::testing::x64();
        assert_eq!(crate::win32::x64::arg_count(&ctx, "DWrite.dll", &import("DWriteCreateFactory")), Some(3));
        let outcome = SystemCalls::call(&ctx, &mut m, "DWrite.dll", &import("DWriteCreateFactory"), &Args::from_wide(&[0, 0x50, 0x100], true), 0);
        assert_eq!(outcome.map(|outcome| outcome.value), Some(OK));
        assert_ne!(m.read_u64(0x100), Some(0));
        let entries = crate::win32::entry_points();
        assert!(entries.contains(&("DWrite.dll".to_owned(), "DW_Factory_GetSystemFontCollection".to_owned())));
    }
    #[test]
    fn an_aliased_stem_thinner_than_a_pixel_keeps_one_row_or_column() {
        // A bar 0.94 pixel high split evenly between two rows: the first
        // row is on, the second off; a column split so: the left one.
        let bar = [0, 0, 0, 120, 120, 120, 120, 120, 120, 0, 0, 0];
        assert_eq!(aliased_coverage(&bar, 3), [0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0]);
        let stem = [[0, 120, 120, 0]; 4].concat();
        assert_eq!(aliased_coverage(&stem, 4), [[0, 255, 0, 0]; 4].concat());
        // Half covered or more is on, as before; an edge of a thick stem
        // under half stays off, and a faint pixel is never turned on.
        let thick = [100, 255, 255, 100, 40, 40, 200, 30];
        assert_eq!(aliased_coverage(&thick, 4), [0, 255, 255, 0, 0, 0, 255, 0]);
    }

    #[test]
    fn segoe_uis_t_keeps_its_crossbar_when_aliased_at_any_baseline() {
        // Firefox's tab title in the system's message font (Segoe UI 9,
        // an em of 12 pixels, #493), drawn aliased: Selawik's "T" has its
        // crossbar, as wide as the letter, wherever the baseline falls.
        let db = committed_fonts();
        let face = db.faces.iter().position(|f| f.family == "Selawik" && f.weight == 400 && f.style == 0).expect("Selawik");
        let data = db.face_data(face);
        let glyph = data.glyph_index(u32::from('T'));
        let scale = 12.0 / data.units_per_em as f32;
        for tenth in 0..10 {
            let rendered = fonts::render(&data, &[(glyph, 2.0, 12.0 + tenth as f32 / 10.0)], [scale, 0.0, 0.0, scale]);
            let width = (rendered.right - rendered.left) as usize;
            let on = aliased_coverage(&rendered.coverage, width);
            let widest = on.chunks(width).map(|row| row.iter().filter(|&&v| v == 255).count()).max().unwrap_or(0);
            // The letter's columns: those a quarter covered somewhere (the
            // bar's ends may cover part of a pixel's width).
            let ink = (0..width).filter(|&x| rendered.coverage.chunks(width).any(|row| row[x] >= 64)).count();
            let rows: Vec<String> = rendered.coverage.chunks(width).map(|row| row.iter().map(|v| format!("{v:4}")).collect()).collect();
            assert!(ink >= 5 && widest + 1 >= ink, "baseline +0.{tenth}: the widest row has {widest} of the {ink} columns on:\n{}", rows.join("\n"));
        }
    }

}
