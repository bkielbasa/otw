//! DirectWrite's interfaces: their kinds, each one's methods in vtable order, and their GUIDs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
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
    TextFormat,
    TextLayout,
    Typography,
    InlineObject,
    BitmapTarget,
}

/// IDWriteTextFormat's methods, which IDWriteTextLayout begins with too.
const TEXT_FORMAT: [&str; 25] = [
    "SetTextAlignment",
    "SetParagraphAlignment",
    "SetWordWrapping",
    "SetReadingDirection",
    "SetFlowDirection",
    "SetIncrementalTabStop",
    "SetTrimming",
    "SetLineSpacing",
    "GetTextAlignment",
    "GetParagraphAlignment",
    "GetWordWrapping",
    "GetReadingDirection",
    "GetFlowDirection",
    "GetIncrementalTabStop",
    "GetTrimming",
    "GetLineSpacing",
    "GetFontCollection",
    "GetFontFamilyNameLength",
    "GetFontFamilyName",
    "GetFontWeight",
    "GetFontStyle",
    "GetFontStretch",
    "GetFontSize",
    "GetLocaleNameLength",
    "GetLocaleName",
];

/// IDWriteTextFormat1's methods (IDWriteTextLayout2 declares them again).
const TEXT_FORMAT1: [&str; 8] = [
    "SetVerticalGlyphOrientation",
    "GetVerticalGlyphOrientation",
    "SetLastLineWrapping",
    "GetLastLineWrapping",
    "SetOpticalAlignment",
    "GetOpticalAlignment",
    "SetFontFallback",
    "GetFontFallback",
];

/// IDWriteTextFormat2 and IDWriteTextFormat3 (#1948): a method declared
/// again is a new slot, named with its interface's number.
const TEXT_FORMAT3: [&str; 7] = [
    "SetLineSpacing2",
    "GetLineSpacing2",
    "SetFontAxisValues",
    "GetFontAxisValueCount",
    "GetFontAxisValues",
    "GetAutomaticFontAxes",
    "SetAutomaticFontAxes",
];

/// IDWriteTextLayout's own methods to IDWriteTextLayout4's, after
/// IDWriteTextFormat's (#1948, in the slots `text1948.cpp` measured). Its
/// getters of a text position's properties are new slots, not the
/// format's: named "...At".
const TEXT_LAYOUT: [&str; 39] = [
    "SetMaxWidth",
    "SetMaxHeight",
    "SetFontCollection",
    "SetFontFamilyName",
    "SetFontWeight",
    "SetFontStyle",
    "SetFontStretch",
    "SetFontSize",
    "SetUnderline",
    "SetStrikethrough",
    "SetDrawingEffect",
    "SetInlineObject",
    "SetTypography",
    "SetLocaleName",
    "GetMaxWidth",
    "GetMaxHeight",
    "GetFontCollectionAt",
    "GetFontFamilyNameLengthAt",
    "GetFontFamilyNameAt",
    "GetFontWeightAt",
    "GetFontStyleAt",
    "GetFontStretchAt",
    "GetFontSizeAt",
    "GetUnderline",
    "GetStrikethrough",
    "GetDrawingEffect",
    "GetInlineObject",
    "GetTypography",
    "GetLocaleNameLengthAt",
    "GetLocaleNameAt",
    "Draw",
    "GetLineMetrics",
    "GetMetrics",
    "GetOverhangMetrics",
    "GetClusterMetrics",
    "DetermineMinWidth",
    "HitTestPoint",
    "HitTestTextPosition",
    "HitTestTextRange",
];

/// IDWriteTextLayout1 to IDWriteTextLayout4 (IDWriteTextLayout2's
/// IDWriteTextFormat1 methods between).
const TEXT_LAYOUT1: [&str; 5] = ["SetPairKerning", "GetPairKerning", "SetCharacterSpacing", "GetCharacterSpacing", "GetMetrics2"];
const TEXT_LAYOUT3: [&str; 9] = [
    "InvalidateLayout",
    "SetLineSpacing3",
    "GetLineSpacing3",
    "GetLineMetrics3",
    "SetFontAxisValues",
    "GetFontAxisValueCount",
    "GetFontAxisValues",
    "GetAutomaticFontAxes",
    "SetAutomaticFontAxes",
];

/// The lists `parts` one after the other.
const fn join<const N: usize>(parts: &[&[&'static str]]) -> [&'static str; N] {
    let mut out = [""; N];
    let (mut k, mut p) = (0, 0);
    while p < parts.len() {
        let mut i = 0;
        while i < parts[p].len() {
            out[k] = parts[p][i];
            k += 1;
            i += 1;
        }
        p += 1;
    }
    out
}

const FORMAT_METHODS: [&str; 40] = join(&[&TEXT_FORMAT, &TEXT_FORMAT1, &TEXT_FORMAT3]);
const LAYOUT_METHODS: [&str; 86] = join(&[&TEXT_FORMAT, &TEXT_LAYOUT, &TEXT_LAYOUT1, &TEXT_FORMAT1, &TEXT_LAYOUT3]);

fn text_methods(layout: bool) -> &'static [&'static str] {
    if layout {
        &LAYOUT_METHODS
    } else {
        &FORMAT_METHODS
    }
}

pub(super) const UNKNOWN: [&str; 3] = ["QueryInterface", "AddRef", "Release"];

pub(super) fn methods(kind: Kind) -> &'static [&'static str] {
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
            // IDWriteFactory3 to IDWriteFactory6 (#1882: Qt 6.8's font
            // database lists the system's fonts through IDWriteFactory6's
            // GetSystemFontCollection, and has no fonts at all without
            // it). A method a later interface declares again is a new
            // slot, named with that interface's number; of two overloads
            // in one interface MSVC puts the later-declared one first, as
            // Wine's dwrite_3.idl has them.
            "CreateGlyphRunAnalysis3",
            "CreateCustomRenderingParams3",
            "CreateFontFaceReferenceFromPath",
            "CreateFontFaceReference",
            "GetSystemFontSet",
            "CreateFontSetBuilder",
            "CreateFontCollectionFromFontSet",
            "GetSystemFontCollection3",
            "GetFontDownloadQueue",
            // IDWriteFactory4
            "TranslateColorGlyphRun4",
            "ComputeGlyphOrigins",
            "ComputeGlyphOriginsOfRun",
            // IDWriteFactory5
            "CreateFontSetBuilder5",
            "CreateInMemoryFontFileLoader",
            "CreateHttpFontFileLoader",
            "AnalyzeContainerType",
            "UnpackFontFile",
            // IDWriteFactory6
            "CreateFontFaceReference6",
            "CreateFontResource",
            "GetSystemFontSet6",
            "GetSystemFontCollection6",
            "CreateFontCollectionFromFontSet6",
            "CreateFontSetBuilder6",
            "CreateTextFormat6",
        ],
        Kind::Collection => &[
            "GetFontFamilyCount",
            "GetFontFamily",
            "FindFamilyName",
            "GetFontFromFontFace",
            // IDWriteFontCollection1
            "GetFontSet",
            "GetFontFamily1",
            // IDWriteFontCollection2
            "GetFontFamily2",
            "GetMatchingFonts",
            "GetFontFamilyModel",
            "GetFontSet2",
        ],
        Kind::FontList => &["GetFontCollection", "GetFontCount", "GetFont"],
        Kind::Family => &[
            "GetFontCollection",
            "GetFontCount",
            "GetFont",
            "GetFamilyNames",
            "GetFirstMatchingFont",
            "GetMatchingFonts",
            // IDWriteFontFamily1
            "GetFontLocality",
            "GetFont1",
            "GetFontFaceReference",
            // IDWriteFontFamily2
            "GetMatchingFonts2",
            "GetFontSet",
        ],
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
            // IDWriteFont2 (Qt 6.8 skips fonts without it, #1882)
            "IsColorFont",
            // IDWriteFont3, whose IID is IDWriteFont2's (as the headers
            // declare them): a font answering it has both interfaces'
            // slots. Its HasCharacter returns the BOOL itself.
            "CreateFontFace3",
            "Equals",
            "GetFontFaceReference",
            "HasCharacter3",
            "GetLocality",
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
            // of one class: MSVC calls the one of a glyph through slot 49
            // and the one without arguments through slot 50
            // (`dwvt1906.cpp`, #1906; the other way round, Qt 6.11's call
            // without arguments wrote its answer over its caller's return
            // address and qBittorrent 5.3.1 jumped to 0x1).
            "GetGlyphImageFormatsOfGlyph",
            "GetGlyphImageFormats",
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
        Kind::TextFormat => text_methods(false),
        Kind::TextLayout => text_methods(true),
        Kind::Typography => &["AddFontFeature", "GetFontFeatureCount", "GetFontFeature"],
        Kind::InlineObject => &["Draw", "GetMetrics", "GetOverhangMetrics", "GetBreakConditions"],
        // IDWriteBitmapRenderTarget to IDWriteBitmapRenderTarget2 (#1980,
        // in the slots `bmp1980.cpp` measured).
        Kind::BitmapTarget => &[
            "DrawGlyphRun",
            "GetMemoryDC",
            "GetPixelsPerDip",
            "SetPixelsPerDip",
            "GetCurrentTransform",
            "SetCurrentTransform",
            "GetSize",
            "Resize",
            "GetTextAntialiasMode",
            "SetTextAntialiasMode",
            "GetBitmapData",
        ],
    }
}

pub(super) const KINDS: [Kind; 24] = [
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
    Kind::TextFormat,
    Kind::TextLayout,
    Kind::Typography,
    Kind::InlineObject,
    Kind::BitmapTarget,
];

pub(super) fn prefix(kind: Kind) -> String {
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
pub(super) fn interfaces(kind: Kind) -> &'static [&'static str] {
    match kind {
        Kind::Factory => &[
            "b859ee5a-d838-4b5b-a2e8-1adc7d93db48",
            // IDWriteFactory1, IDWriteFactory2
            "30572f99-dac6-41db-a16e-0486307e606a",
            "0439fc60-ca44-4994-8dee-3a9af7b732ec",
            // IDWriteFactory3 to IDWriteFactory6
            "9a1b41c3-d3bb-466a-87fc-fe67556a3b65",
            "4b0b5bd3-0797-4549-8ac5-fe915cc53856",
            "958db99a-be2a-4f09-af7d-65189803d1d3",
            "f3744d80-21f7-42eb-b35d-995bc72fc223",
        ],
        Kind::Collection => &[
            "a84cee02-3eea-4eee-a827-87c1a02a0fcc",
            // IDWriteFontCollection1, IDWriteFontCollection2
            "53585141-d9f8-4095-8321-d73cf6bd116c",
            "514039c6-4617-4064-bf8b-92ea83e506e0",
        ],
        Kind::Family => &[
            "da20d8ef-812a-4c43-9802-62ec4abd7add",
            "1a0d8438-1d97-4ec1-aef9-a2fb86ed6acb",
            // IDWriteFontFamily1, IDWriteFontFamily2
            "da20d8ef-812a-4c43-9802-62ec4abd7adf",
            "3ed49e77-a398-4261-b9cf-c126c2131ef3",
        ],
        Kind::FontList => &["1a0d8438-1d97-4ec1-aef9-a2fb86ed6acb"],
        Kind::Font => &[
            "acd16696-8c14-4f5d-877e-fe3fc1d32737",
            "acd16696-8c14-4f5d-877e-fe3fc1d32738",
            // IDWriteFont2 and IDWriteFont3 (one IID in the headers)
            "29748ed6-8c9c-4a6a-be0b-d912e8538944",
        ],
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
        // IDWriteTextFormat to IDWriteTextFormat3.
        Kind::TextFormat => &[
            "9c906818-31d7-4fd3-a151-7c5e225db55a",
            "5f174b49-0d8b-4cfb-8bca-f1cce9d06c67",
            "f67e0edd-9e3d-4ecc-8c32-4183253dfe70",
            "6d3b5641-e550-430d-a85b-b7bf48a93427",
        ],
        // IDWriteTextFormat (its first slots are a layout's) and
        // IDWriteTextLayout to IDWriteTextLayout4. Windows answers
        // IDWriteTextFormat1 too, with another object; OTW does not.
        Kind::TextLayout => &[
            "9c906818-31d7-4fd3-a151-7c5e225db55a",
            "53737037-6d14-410b-9bfe-0b182bb70961",
            "9064d822-80a7-465c-a986-df65f78b8feb",
            "1093c18f-8d5e-43f0-b064-0917311b525e",
            "07ddcd52-020e-4de8-ac33-6c953d83f92d",
            "05a9bf42-223f-4441-b5fb-8263685f55e9",
        ],
        Kind::Typography => &["55f1112b-1dc2-4b3c-9541-f46894ed85b6"],
        Kind::InlineObject => &["8339fde3-106f-47ab-8373-1c6295eb10b3"],
        // IDWriteBitmapRenderTarget, 1 and 2 (Server 2025 answers 2,
        // Server 2022 does not; neither answers 3).
        Kind::BitmapTarget => &[
            "5e5a32a3-8dff-4773-9ff6-0696eab77267",
            "791e8298-3ef3-4230-9880-c9bdecc42064",
            "c553a742-fc01-44da-a66e-b8b9ed6c3995",
        ],
    }
}

pub(super) fn guid_bytes(text: &str) -> [u8; 16] {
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

#[cfg(test)]
#[path = "interfaces_tests.rs"]
mod tests;
