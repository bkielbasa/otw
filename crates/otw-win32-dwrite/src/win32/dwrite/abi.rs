//! How a method's arguments arrive: their count, a 32-bit program's stack slots widened, and floats in and out.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn trace() -> bool {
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
            | "CreateTextAnalyzer" | "GetSystemFontFallback" | "CreateFontFallbackBuilder" | "GetSystemFontSet"
            | "CreateFontSetBuilder" | "GetFontDownloadQueue" | "CreateFontSetBuilder5" | "CreateInMemoryFontFileLoader"
            | "CreateFontSetBuilder6" => 1,
            "CreateFontCollectionFromFontSet" | "AnalyzeContainerType" | "GetSystemFontSet6" => 2,
            "CreateFontFileReference" | "GetSystemFontCollection3" | "ComputeGlyphOriginsOfRun" | "CreateHttpFontFileLoader"
            | "CreateFontResource" | "GetSystemFontCollection6" | "CreateFontCollectionFromFontSet6" => 3,
            "CreateFontFaceReference" | "UnpackFontFile" => 4,
            "CreateFontFaceReferenceFromPath" | "ComputeGlyphOrigins" => 5,
            "CreateFontFace" | "CreateCustomRenderingParams" | "CreateTextLayout" | "CreateFontFaceReference6" => 6,
            "CreateCustomRenderingParams1" | "CreateTextFormat6" => 7,
            "CreateTextFormat" | "CreateGlyphRunAnalysis" | "TranslateColorGlyphRun" | "CreateCustomRenderingParams2"
            | "CreateCustomRenderingParams3" | "TranslateColorGlyphRun4" => 8,
            "CreateGdiCompatibleTextLayout" | "CreateGlyphRunAnalysis2" | "CreateGlyphRunAnalysis3" => 9,
            _ => return None,
        },
        (Kind::Collection, name) => match name {
            "GetFontFamilyCount" | "GetFontFamilyModel" => 0,
            "GetFontSet" | "GetFontSet2" => 1,
            "GetFontFamily" | "GetFontFromFontFace" | "GetFontFamily1" | "GetFontFamily2" => 2,
            "FindFamilyName" => 3,
            "GetMatchingFonts" => 4,
            _ => return None,
        },
        (Kind::Family | Kind::FontList, name) => match name {
            "GetFontCollection" | "GetFamilyNames" | "GetFontLocality" | "GetFontSet" => 1,
            "GetFontCount" => 0,
            "GetFont" | "GetFont1" | "GetFontFaceReference" => 2,
            "GetMatchingFonts2" => 3,
            "GetFirstMatchingFont" | "GetMatchingFonts" => 4,
            _ => return None,
        },
        (Kind::Font, name) => match name {
            "GetWeight" | "GetStretch" | "GetStyle" | "IsSymbolFont" | "GetSimulations" | "IsMonospacedFont" | "IsColorFont"
            | "GetLocality" => 0,
            "GetFontFamily" | "GetFaceNames" | "GetMetrics" | "CreateFontFace" | "GetMetrics1" | "GetPanose" | "CreateFontFace3"
            | "Equals" | "GetFontFaceReference" | "HasCharacter3" => 1,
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
        (Kind::TextFormat | Kind::TextLayout, name) => match name {
            "GetTextAlignment" | "GetParagraphAlignment" | "GetWordWrapping" | "GetReadingDirection" | "GetFlowDirection"
            | "GetIncrementalTabStop" | "GetFontFamilyNameLength" | "GetFontWeight" | "GetFontStyle" | "GetFontStretch"
            | "GetFontSize" | "GetLocaleNameLength" | "GetVerticalGlyphOrientation" | "GetLastLineWrapping"
            | "GetOpticalAlignment" | "GetFontAxisValueCount" | "GetAutomaticFontAxes" | "GetMaxWidth" | "GetMaxHeight"
            | "InvalidateLayout" => {
                // The layout's GetFontAxisValueCount takes a position.
                if kind == Kind::TextLayout && name == "GetFontAxisValueCount" { 1 } else { 0 }
            }
            "SetTextAlignment" | "SetParagraphAlignment" | "SetWordWrapping" | "SetReadingDirection" | "SetFlowDirection"
            | "SetIncrementalTabStop" | "GetFontCollection" | "SetVerticalGlyphOrientation" | "SetLastLineWrapping"
            | "SetOpticalAlignment" | "SetFontFallback" | "GetFontFallback" | "SetLineSpacing2" | "GetLineSpacing2"
            | "SetAutomaticFontAxes" | "SetMaxWidth" | "SetMaxHeight" | "GetMetrics" | "GetOverhangMetrics"
            | "DetermineMinWidth" | "GetMetrics2" | "SetLineSpacing3" | "GetLineSpacing3" => 1,
            "SetTrimming" | "GetTrimming" | "GetFontFamilyName" | "GetLocaleName" | "SetFontCollection" | "SetFontFamilyName"
            | "SetFontWeight" | "SetFontStyle" | "SetFontStretch" | "SetFontSize" | "SetUnderline" | "SetStrikethrough"
            | "SetDrawingEffect" | "SetInlineObject" | "SetTypography" | "SetLocaleName" | "SetPairKerning" => 2,
            "SetFontAxisValues" | "GetFontAxisValues" => {
                // The layout's take a range and a position.
                if kind == Kind::TextLayout { if name == "SetFontAxisValues" { 3 } else { 4 } } else { 2 }
            }
            "SetLineSpacing" | "GetLineSpacing" | "GetFontCollectionAt" | "GetFontFamilyNameLengthAt" | "GetFontWeightAt"
            | "GetFontStyleAt" | "GetFontStretchAt" | "GetFontSizeAt" | "GetUnderline" | "GetStrikethrough"
            | "GetDrawingEffect" | "GetInlineObject" | "GetTypography" | "GetLocaleNameLengthAt" | "GetLineMetrics"
            | "GetClusterMetrics" | "GetPairKerning" | "GetLineMetrics3" => 3,
            "GetFontFamilyNameAt" | "GetLocaleNameAt" | "Draw" | "SetCharacterSpacing" => 4,
            "HitTestPoint" | "HitTestTextPosition" | "GetCharacterSpacing" => 5,
            "HitTestTextRange" => 7,
            _ => return None,
        },
        (Kind::Typography, name) => match name {
            "GetFontFeatureCount" => 0,
            "AddFontFeature" => 1,
            "GetFontFeature" => 2,
            _ => return None,
        },
        (Kind::InlineObject, name) => match name {
            "GetMetrics" | "GetOverhangMetrics" => 1,
            "GetBreakConditions" => 2,
            "Draw" => 7,
            _ => return None,
        },
        (Kind::BitmapTarget, name) => match name {
            "GetMemoryDC" | "GetPixelsPerDip" | "GetTextAntialiasMode" => 0,
            "SetPixelsPerDip" | "GetCurrentTransform" | "SetCurrentTransform" | "GetSize" | "SetTextAntialiasMode"
            | "GetBitmapData" => 1,
            "Resize" => 2,
            "DrawGlyphRun" => 7,
            _ => return None,
        },
    })
}

/// The arguments passed by value that are 64 bits wide: two stack slots
/// each in a 32-bit process, low half first.
pub(super) fn joined(name: &str) -> &'static [usize] {
    match name {
        // (&start, UINT64 offset, UINT64 size, &context)
        "DW_Stream_ReadFileFragment" => &[2, 3],
        // (offset, size)
        "DW_Reference_EnqueueFileFragmentDownloadRequest" => &[1, 2],
        // A D2D1_POINT_2F by value (8 bytes): x in the low half.
        "DW_Factory_TranslateColorGlyphRun4" => &[1],
        "DW_Factory_ComputeGlyphOrigins" => &[3],
        "DW_Factory_ComputeGlyphOriginsOfRun" => &[2],
        // A DWRITE_SCRIPT_ANALYSIS by value (8 bytes).
        "DW_Analyzer_GetScriptProperties" => &[1],
        "DW_Analyzer_GetBaseline" => &[5],
        "DW_Analyzer_GetJustificationOpportunities" | "DW_Analyzer_GetJustifiedGlyphs" => &[3],
        // A DWRITE_TEXT_RANGE by value (8 bytes): its start in the low half.
        "DW_TextLayout_SetFontCollection" | "DW_TextLayout_SetFontFamilyName" | "DW_TextLayout_SetFontWeight"
        | "DW_TextLayout_SetFontStyle" | "DW_TextLayout_SetFontStretch" | "DW_TextLayout_SetFontSize"
        | "DW_TextLayout_SetUnderline" | "DW_TextLayout_SetStrikethrough" | "DW_TextLayout_SetDrawingEffect"
        | "DW_TextLayout_SetInlineObject" | "DW_TextLayout_SetTypography" | "DW_TextLayout_SetLocaleName"
        | "DW_TextLayout_SetPairKerning" => &[2],
        "DW_TextLayout_SetCharacterSpacing" => &[4],
        "DW_TextLayout_SetFontAxisValues" => &[3],
        // A DWRITE_FONT_FEATURE by value (8 bytes): its tag in the low half.
        "DW_Typography_AddFontFeature" => &[1],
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
pub(super) fn float_result(name: &str) -> bool {
    if let Some(method) = name.strip_prefix("DW_TextFormat_").or_else(|| name.strip_prefix("DW_TextLayout_")) {
        return text::float_result(method);
    }
    matches!(name, "DW_Params_GetGamma" | "DW_Params_GetEnhancedContrast" | "DW_Params_GetClearTypeLevel" | "DW_BitmapTarget_GetPixelsPerDip")
}

/// The machine code a 32-bit program's vtable entry of a FLOAT getter
/// runs as: it calls the method's system call with a copy of `this`
/// (which that call removes), loads the result the call left in EAX onto
/// the x87 stack, and removes the caller's `this`.
pub(super) const RESULT_FLOAT_THIS: &[u8] = &[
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
pub(super) fn float_arg(memory: &mut dyn GuestMemory, a: &[u64], index: usize, arm64: usize) -> f32 {
    if memory.ptr_size() == 4 {
        f32::from_bits(a.get(index).copied().unwrap_or(0) as u32)
    } else if memory.is_arm64() {
        f32::from_bits(memory.xmm(arm64) as u32)
    } else {
        f32::from_bits(memory.xmm(index) as u32)
    }
}
