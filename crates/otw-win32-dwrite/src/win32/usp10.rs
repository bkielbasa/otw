//! Uniscribe (`USP10.dll`, #718): the script processor programs draw
//! text through when GDI's TextOut is not enough — RichEdit, Scintilla's
//! GDI path, Chromium's and Firefox's old GDI back ends, many
//! line-of-business programs. Over OTW's GDI text (`ttfont`):
//!
//! * the string functions: ScriptStringAnalyse (SSA_GLYPHS, SSA_FALLBACK
//!   and SSA_LINK, SSA_BREAK, SSA_CLIP, SSA_TAB, SSA_PASSWORD, ANSI text
//!   by its character set; #795: SSA_FIT, SSA_HOTKEY, SSA_HIDEHOTKEY and
//!   SSA_HOTKEYONLY with DrawText's prefix underline, SSA_DZWG, piDx, the
//!   caller's SCRIPT_CONTROL and SCRIPT_STATE), ScriptStringOut (with a
//!   selection in the highlight colours), ScriptString_pSize, _pcOutChars and _pLogAttr,
//!   ScriptStringCPtoX and XtoCP, ScriptStringGetLogicalWidths,
//!   ScriptStringGetOrder, ScriptStringValidate and ScriptStringFree;
//! * the item chain: ScriptItemize, ScriptShape, ScriptPlace,
//!   ScriptTextOut, with SCRIPT_CACHEs (ScriptFreeCache,
//!   ScriptCacheGetHeight, ScriptGetFontProperties, ScriptGetCMap,
//!   ScriptGetGlyphABCWidth);
//! * the helpers: ScriptBreak, ScriptCPtoX, ScriptXtoCP,
//!   ScriptGetLogicalWidths, ScriptJustify, ScriptLayout, ScriptIsComplex,
//!   ScriptGetProperties, ScriptRecordDigitSubstitution and
//!   ScriptApplyDigitSubstitution.
//!
//! Items follow Wine's itemizer (dlls/gdi32/uniscribe, whose tests run
//! on Windows): its script numbers (SCRIPT_ANALYSIS::eScript indexes the
//! table ScriptGetProperties gives), Latin split from its digits and
//! punctuation, spaces kept with the item before them, a control
//! character an item of its own; with SCRIPT_CONTROL and SCRIPT_STATE,
//! by bidi levels too (`bidi::resolve`, shared with DirectWrite: the paragraph's
//! level, fOverrideDirection, fLegacyBidiClass, fMergeNeutralItems,
//! numbers at level 2, fDigitSubstitute's national digits), its items
//! laid out by ScriptLayout. Shaping starts with a glyph per character
//! from the font's cmap, a combining mark in the cluster before it, a
//! right-to-left item's glyphs reversed with mirrored brackets; then
//! OpenType (#794, `shaping` over `opentype`): the script's GSUB
//! features (Arabic's joining forms from Unicode's joining types,
//! `ccmp`, `rlig`, `liga`...) and its GPOS ones (`kern`, `mark`,
//! `mkmk`), a complex script the font cannot draw
//! USP_E_SCRIPT_NOT_IN_FONT. The OpenType calls: ScriptShapeOpenType and
//! ScriptPlaceOpenType (features per range of characters),
//! ScriptGetFontScriptTags, ScriptGetFontLanguageTags,
//! ScriptGetFontFeatureTags, ScriptGetFontAlternateGlyphs,
//! ScriptSubstituteSingleGlyph and ScriptPositionSingleGlyph.
//!
//! Glyphs come from the DC's font (as GDI realises it for TrueType,
//! `ttfont::dc_font`), a character it lacks the default glyph 0 (drawn as
//! a box); with SSA_FALLBACK or SSA_LINK, from the fonts linked to it,
//! per character, as TextOutW takes them (`ttfont::link_with`, #708). The
//! advances are the fonts' (hdmx, rounded as GDI rounds them), so a
//! string's ScriptStringOut draws exactly what TextOutW draws and its
//! ScriptString_pSize is GetTextExtentPoint32W's width. On a DC with a
//! raster font (System, MS Sans Serif: GDI's bitmap faces) the string
//! functions measure and draw its characters in the bitmap face, as
//! TextOutW does (`gdi::mixed`); so does the item chain (#799), whose
//! ScriptShape marks such an item fNoGlyphIndex and gives its characters.
//! A raster font's string with a complex script (Arabic, Hebrew, marks:
//! `lpk::needs_shaping`) is shaped in the bitmap face's TrueType fallback
//! as TextOutW shapes it on that DC (#810), the face keeping a character
//! of its own that shaping left alone.
//!
//! #799: Unicode's full bidi algorithm (`bidi`: embeddings, overrides,
//! isolates and directional marks) for text that needs it, with
//! SCRIPT_CONTROL's fNeutralOverride, fNumericOverride,
//! fInvertPreBoundDir, fInvertPostBoundDir and fLinkStringBefore/After
//! and ScriptStringAnalyse's pbInClass; SCRIPT_STATE's fInhibitSymSwap,
//! fInhibitLigate and fDisplayZWG in ScriptShape (fCharShape, which
//! Windows does not implement, read and ignored); ScriptBreak by its
//! item's script; SSA_METAFILE (ExtTextOutW of the items' characters),
//! SSA_GCP.
//!
//! #805: SSA_LAYOUTRTL, or a mirrored DC (SetLayout's LAYOUT_RTL), turns
//! SSA_RTL's meaning round: the paragraph is right to left without it,
//! left to right with it; ScriptStringOut's selection and hotkey are
//! drawn where a mirrored DC shows their glyphs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use std::collections::HashMap;

use super::dwrite::analyzer;
use crate::kernel::pe::ImportName;
use shaping::{Logical, Tables};
use crate::win32::{
    gdi::{self, LogFont},
    gfx,
    ttfont::{self, Font, LinkedGlyph},
    unicode, ApiContext, ApiOutcome, GuestMemory,
};

pub const S_OK: u32 = 0;
pub const S_FALSE: u32 = 1;
pub const E_INVALIDARG: u32 = 0x8007_0057;
pub const E_PENDING: u32 = 0x8000_000A;
pub const E_OUTOFMEMORY: u32 = 0x8007_000E;
pub const E_FAIL: u32 = 0x8000_4005;
pub const E_POINTER: u32 = 0x8000_4003;

// ScriptStringAnalyse's flags.
pub const SSA_PASSWORD: u32 = 0x1;
pub const SSA_TAB: u32 = 0x2;
pub const SSA_CLIP: u32 = 0x4;
pub const SSA_FIT: u32 = 0x8;
pub const SSA_DZWG: u32 = 0x10;
pub const SSA_FALLBACK: u32 = 0x20;
pub const SSA_BREAK: u32 = 0x40;
pub const SSA_GLYPHS: u32 = 0x80;
pub const SSA_RTL: u32 = 0x100;
/// GetCharacterPlacement's conventions for missing glyphs and
/// pwLogClust: arrays a string analysis keeps to itself (no ScriptString*
/// call returns them), its glyphs already GDI's default glyph for a
/// missing character; accepted, nothing to change (#799).
pub const SSA_GCP: u32 = 0x200;
/// ScriptStringOut writes each item with ExtTextOutW of its characters,
/// not with glyphs (#799): what a metafile DC records as text.
pub const SSA_METAFILE: u32 = 0x800;
/// usp10.h: internal, for a mirrored DC (SetLayout's LAYOUT_RTL): the
/// string's base level is SSA_RTL's "in combination with the layout of
/// the device context" (#805, `paragraph_level`).
pub const SSA_LAYOUTRTL: u32 = 0x2000_0000;

/// A string analysis' paragraph level: 1 (right to left) for SSA_RTL,
/// the other way round on a mirrored DC (SSA_LAYOUTRTL, or the DC's
/// LAYOUT_RTL), where right to left is the layout's own direction and
/// SSA_RTL, as WS_EX_RTLREADING there, reverses it (#805).
pub fn paragraph_level(flags: u32, dc_mirrored: bool) -> u16 {
    let mirrored = flags & SSA_LAYOUTRTL != 0 || dc_mirrored;
    u16::from((flags & SSA_RTL != 0) != mirrored)
}

/// Where a part of a string drawn from logical `left` (`total` wide)
/// starts: `offset` from its visual left and `width` wide. On a
/// mirrored DC the string's visual left is its logical right (#805).
pub fn part_left(mirrored: bool, left: i32, total: i32, offset: i32, width: i32) -> i32 {
    if mirrored {
        left + total - offset - width
    } else {
        left + offset
    }
}
/// The logical x span of ScriptStringOut's selection rectangle on a
/// mirrored DC, for a selected part `offset` from the string's visual
/// left and `width` wide: from the reference point `x` as on an
/// unmirrored DC with TA_LEFT, whatever the alignment (#828).
pub fn selection_span(x: i32, offset: i32, width: i32) -> (i32, i32) {
    (x + offset, x + offset + width)
}
pub const SSA_HOTKEY: u32 = 0x400;
pub const SSA_LINK: u32 = 0x1000;
pub const SSA_HIDEHOTKEY: u32 = 0x2000;
pub const SSA_HOTKEYONLY: u32 = 0x2400;

/// SCRIPT_VISATTR's uJustification values.
const JUSTIFY_CHARACTER: u16 = 2;
const JUSTIFY_BLANK: u16 = 4;
const JUSTIFY_ARABIC_BLANK: u16 = 1;
const CLUSTER_START: u16 = 0x10;
const DIACRITIC: u16 = 0x20;
const ZERO_WIDTH: u16 = 0x40;
/// SCRIPT_VISATTR's fShapeReserved low bit (0x100): Windows sets it on
/// every glyph ScriptShape gives but a control item's (usp1289.exe 1456,
/// #1474). What it means is not known; it reads as the glyph being one
/// the shaper chose, not the control item's own.
const SHAPE_RESERVED: u16 = 0x100;

// SCRIPT_LOGATTR's bits.
const LA_SOFT_BREAK: u8 = 1;
const LA_WHITE_SPACE: u8 = 2;
const LA_CHAR_STOP: u8 = 4;
const LA_WORD_STOP: u8 = 8;

const ETO_OPAQUE: u32 = 2;
const ETO_CLIPPED: u32 = 4;

// ── The process's state ──────────────────────────────────────────────────

/// A SCRIPT_CACHE: the font of the DC it was first used on, as that DC
/// realized it then, and when that is a raster font (GDI's bitmap faces)
/// the face on that DC's device. Windows keeps them for the cache's life
/// (usp1289.exe 1376, #1376): used later with another mapping, another
/// DC or another font selected, the cache still shapes, places, gives
/// ABC widths, height and font properties as on that first DC (MS Sans
/// Serif's "Ab cd" 9 8 3 7 8 at any scale, even with Arial selected);
/// only ScriptTextOut draws with the DC's font.
#[derive(Clone)]
struct Cache {
    font: Font,
    raster: Option<gdi::DeviceFont>,
    /// A raster face's default glyph as this cache gives it
    /// (`fonts::shared_default`, #1457).
    default: Option<u16>,
}

/// A run of a string analysis: an item's glyphs, clusters, visual
/// attributes and advances.
#[derive(Clone, Default)]
struct RunGlyphs {
    shaped: Shaped,
    advances: Vec<i32>,
    /// Each glyph's GOFFSET (GPOS: marks on their bases).
    offsets: Vec<(i32, i32)>,
    /// On a DC with a raster font: each glyph's character (0: none), drawn
    /// as TextOutW draws it in the bitmap face.
    codes: Vec<u32>,
    /// After SSA_FIT: the advances before it (empty: not fitted).
    natural: Vec<i32>,
}

/// A SCRIPT_STRING_ANALYSIS.
struct StringAnalysis {
    hdc: u32,
    flags: u32,
    /// The text analysed (clipped with SSA_CLIP).
    text: Vec<u16>,
    items: Vec<Item>,
    /// Each item's glyphs (SSA_GLYPHS).
    runs: Vec<RunGlyphs>,
    /// The fonts the glyphs are of: the DC's, then those linked to it.
    fonts: Vec<Font>,
    /// The items in visual order.
    visual: Vec<usize>,
    size: (i32, i32),
    /// A CPtoX out of range: ScriptStringFree and Validate say so.
    invalid: bool,
    /// SSA_HOTKEY: the character whose underline marks it.
    hotkey: Option<usize>,
    /// The hidden prefixes (SSA_HOTKEY's '&'s): not shaped, each in the
    /// cluster of the character after it.
    hidden: Vec<bool>,
    /// The DC's font is a raster font: the glyphs are the bitmap face's
    /// characters (`RunGlyphs::codes`), its ascent this.
    raster: Option<i32>,
    /// On a raster font's DC, a string with a complex script (#810):
    /// shaped in the bitmap face's TrueType fallback (`fonts`), a glyph
    /// with no character (`RunGlyphs::codes`) one of those fonts'.
    outline: bool,
}

impl StringAnalysis {
    fn width(&self) -> i32 {
        self.runs.iter().flat_map(|r| r.advances.iter()).sum()
    }

    fn item_end(&self, item: usize) -> usize {
        self.items.get(item + 1).map_or(self.text.len(), |it| it.pos)
    }

    /// The item's characters' widths as they are drawn: its clusters'
    /// shared among their characters, a hidden prefix none.
    fn drawn_widths(&self, item: usize) -> Vec<i32> {
        let run = &self.runs[item];
        let (start, end) = (self.items[item].pos, self.item_end(item));
        let kept: Vec<usize> = (start..end).filter(|&i| !self.hidden.get(i).copied().unwrap_or(false)).collect();
        let clusters: Vec<u16> = kept.iter().map(|&i| run.shaped.clusters[i - start]).collect();
        let shared = logical_widths(&clusters, &run.advances, self.items[item].analysis.reversed());
        let mut widths = vec![0; end - start];
        for (&i, w) in kept.iter().zip(shared) {
            widths[i - start] = w;
        }
        widths
    }

    /// The item's logical widths: a hidden prefix is a character of the
    /// cluster after it (Windows, #829 and #853, runs 50325078160 and
    /// 50334625634: "&File" with SSA_HOTKEY has the logical widths
    /// 5 5 5 5 10 where "File" has 10 5 5 10; "o&ffice" in DejaVu Sans
    /// 14 5 6 6 6 13 14, the ffi ligature's 23 among four).
    fn item_widths(&self, item: usize) -> Vec<i32> {
        let run = &self.runs[item];
        logical_widths(&run.shaped.clusters, &run.advances, self.items[item].analysis.reversed())
    }

    fn item_width(&self, item: usize) -> i32 {
        self.runs[item].advances.iter().sum()
    }

    /// The item's characters as a caret has them (`caret_units`).
    fn item_units(&self, item: usize) -> Vec<CaretUnit> {
        let run = &self.runs[item];
        let analysis = self.items[item].analysis;
        let pos = self.items[item].pos;
        caret_units(&run.shaped.clusters, &run.advances, analysis.reversed(), |start, count, _| {
            let mark = (start + 1..start + count).any(|i| self.text.get(pos + i).is_some_and(|&u| analyzer::is_mark(u32::from(u))));
            whole_cluster(analysis.script(), mark)
        })
    }

    /// ScriptStringCPtoX.
    fn cp_to_x(&self, cp: i32, trailing: bool) -> Option<i32> {
        let mut x = 0;
        for &item in &self.visual {
            let (start, end) = (self.items[item].pos as i32, self.item_end(item) as i32);
            if (start..end).contains(&cp) {
                return Some(x + cp_to_x(cp - start, trailing, &self.item_units(item), self.items[item].analysis.reversed()));
            }
            x += self.item_width(item);
        }
        None
    }

    /// Every character's leading and trailing edge (ScriptStringCPtoX's
    /// of each), from the string's left.
    fn edges(&self) -> Vec<(i32, i32)> {
        let mut edges = vec![(0, 0); self.text.len()];
        let mut x = 0;
        for &item in &self.visual {
            let (start, reversed) = (self.items[item].pos, self.items[item].analysis.reversed());
            let width = self.item_width(item);
            for unit in self.item_units(item) {
                let (lead, trail) = if reversed { (width - unit.at, width - unit.at - unit.width) } else { (unit.at, unit.at + unit.width) };
                for e in edges.iter_mut().skip(start + unit.start).take(unit.count) {
                    *e = (x + lead, x + trail);
                }
            }
            x += width;
        }
        edges
    }

    /// ScriptStringXtoCP.
    fn x_to_cp(&self, x: i32) -> (i32, i32) {
        let mut left = 0;
        let last = self.visual.len().saturating_sub(1);
        for (v, &item) in self.visual.iter().enumerate() {
            let width = self.item_width(item);
            if (x < left && v == 0) || x < left + width || v == last {
                let analysis = self.items[item].analysis;
                let (cp, trailing) = x_to_cp(x - left, &self.item_units(item), analysis.reversed(), far_edge_inside(analysis.script()));
                return (cp + self.items[item].pos as i32, trailing);
            }
            left += width;
        }
        (self.text.len() as i32, 0)
    }

    /// Where the hotkey's underline goes, from the string's left (its
    /// left and width): from the hidden prefix's leading edge to the
    /// prefixed character's trailing one, their shares of the cluster
    /// they are in. Measured on Windows (#853, #850, run 50334625634,
    /// DejaVu Sans; DrawTextW underlines the same pixels): "&File" 12
    /// (F kerned to i), "F&ile" 7 from 12, "o&ffice" 11 from 14 and
    /// "off&ice" 12 from 25 (the '&' and one letter of the ffi
    /// ligature, 23 among four); "s&alam" 10 of lam-alef's 14 (the '&'
    /// and lam of three), "lam &alef" 9; "&beh fatha beh" 5 of 7;
    /// "&shin dagesh lamed" and "shin &dagesh lamed" the whole 16.
    fn hotkey_span(&self, hotkey: usize) -> Option<(i32, i32)> {
        let prefix = hotkey.checked_sub(1)?;
        let a = self.cp_to_x(prefix as i32, false)?;
        let b = self.cp_to_x(hotkey as i32, true)?;
        Some((a.min(b), (a - b).abs()))
    }
}

#[derive(Default)]
pub struct State {
    caches: HashMap<u32, Cache>,
    strings: HashMap<u32, StringAnalysis>,
    /// ScriptGetProperties' table, made once.
    properties: u32,
    /// The raster faces (`fonts::face_key`) ScriptStringAnalyse has
    /// analysed a string in, with the default glyph Uniscribe keeps for
    /// each from then on (`fonts::shared_default`, #1457).
    kept_defaults: Vec<((String, bool), u16)>,
}

// ── Guest memory ─────────────────────────────────────────────────────────

fn read(memory: &mut dyn GuestMemory, at: u64, len: usize) -> Vec<u8> {
    if at == 0 || len == 0 {
        return Vec::new();
    }
    memory.read_bytes_at(at, len).unwrap_or_else(|| vec![0; len])
}

fn write(memory: &mut dyn GuestMemory, at: u64, bytes: &[u8]) {
    if at != 0 && !bytes.is_empty() {
        let _ = memory.write_bytes_at(at, bytes);
    }
}

fn read_u16s(memory: &mut dyn GuestMemory, at: u64, count: usize) -> Vec<u16> {
    read(memory, at, count * 2).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

fn read_i32s(memory: &mut dyn GuestMemory, at: u64, count: usize) -> Vec<i32> {
    read(memory, at, count * 4).chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn read_u32(memory: &mut dyn GuestMemory, at: u64) -> u32 {
    let b = read(memory, at, 4);
    if b.len() < 4 {
        return 0;
    }
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

fn write_u16s(memory: &mut dyn GuestMemory, at: u64, values: &[u16]) {
    write(memory, at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
}

fn write_i32s(memory: &mut dyn GuestMemory, at: u64, values: &[i32]) {
    write(memory, at, &values.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
}

fn write_u32(memory: &mut dyn GuestMemory, at: u64, value: u32) {
    write(memory, at, &value.to_le_bytes());
}

fn read_ptr(memory: &mut dyn GuestMemory, at: u64) -> u64 {
    let size = memory.ptr_size() as usize;
    let b = read(memory, at, size);
    b.iter().rev().fold(0u64, |v, &byte| v << 8 | u64::from(byte))
}

fn write_ptr(memory: &mut dyn GuestMemory, at: u64, value: u64) {
    let size = memory.ptr_size() as usize;
    write(memory, at, &value.to_le_bytes()[..size]);
}

fn alloc(ctx: &ApiContext, size: u32) -> u32 {
    ctx.shared.borrow_mut().heap.alloc(size.max(16)).unwrap_or(0)
}

/// A SCRIPT_CACHE's token or a SCRIPT_STRING_ANALYSIS a program hands
/// back, whole: OTW's are blocks below 4 GiB, so one above is none of them
/// (0, no cache or analysis yet), though its low half may be one, which it
/// must not use or free (#2028).
fn own(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn free(ctx: &ApiContext, block: u32) {
    if block != 0 {
        ctx.shared.borrow_mut().heap.free(block);
    }
}

// ── The calls ────────────────────────────────────────────────────────────

/// The arguments of each function (stack slots of a 32-bit caller, all
/// four bytes).
pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "ScriptFreeCache" | "ScriptString_pSize" | "ScriptString_pcOutChars" | "ScriptString_pLogAttr" | "ScriptStringFree" | "ScriptStringValidate" => 1,
        "ScriptGetProperties" | "ScriptRecordDigitSubstitution" | "ScriptStringGetLogicalWidths" | "ScriptStringGetOrder" => 2,
        "ScriptGetFontProperties" | "ScriptIsComplex" | "ScriptApplyDigitSubstitution" | "ScriptCacheGetHeight" => 3,
        "ScriptBreak" | "ScriptLayout" | "ScriptStringCPtoX" | "ScriptStringXtoCP" | "ScriptGetGlyphABCWidth" => 4,
        "ScriptGetCMap" | "ScriptJustify" => 6,
        "ScriptItemize" | "ScriptGetLogicalWidths" => 7,
        "ScriptStringOut" => 8,
        "ScriptPlace" | "ScriptCPtoX" | "ScriptXtoCP" => 9,
        "ScriptShape" => 10,
        "ScriptStringAnalyse" | "ScriptPositionSingleGlyph" => 13,
        "ScriptTextOut" => 14,
        "ScriptGetFontScriptTags" => 6,
        "ScriptGetFontLanguageTags" => 7,
        "ScriptGetFontFeatureTags" | "ScriptItemizeOpenType" => 8,
        "ScriptSubstituteSingleGlyph" => 9,
        "ScriptGetFontAlternateGlyphs" => 10,
        "ScriptShapeOpenType" => 16,
        "ScriptPlaceOpenType" => 18,
        _ => return None,
    })
}

/// The arguments of each function for a 64-bit caller: a GOFFSET by
/// value is one.
pub fn arg_count64(name: &str) -> Option<usize> {
    match name {
        "ScriptPositionSingleGlyph" => Some(12),
        _ => arg_count(name),
    }
}

/// A call, its arguments whole (a 32-bit caller's widened): its result.
pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u64]) -> Option<ApiOutcome> {
    let count = arg_count(name)?;
    let mut a = args.to_vec();
    // A 64-bit caller passes ScriptPositionSingleGlyph's GOFFSET whole,
    // in one argument: as two, as a 32-bit caller's.
    if name == "ScriptPositionSingleGlyph" && memory.ptr_size() == 8 && a.len() >= 10 {
        let goffset = a[9];
        a.splice(9..10, [goffset & 0xFFFF_FFFF, goffset >> 32]);
    }
    a.resize(count.max(18), 0);
    let int = |v: u64| v as u32 as i32;
    let value: u64 = match name {
        "ScriptStringAnalyse" => u64::from(string_analyse(ctx, memory, &a)),
        "ScriptStringOut" => u64::from(string_out(ctx, memory, &a)),
        "ScriptString_pSize" => with_string(ctx, a[0], |s| s.flags & SSA_GLYPHS != 0).unwrap_or(false).then_some(a[0]).unwrap_or(0),
        "ScriptString_pcOutChars" => with_string(ctx, a[0], |_| a[0] + 8).unwrap_or(0),
        "ScriptString_pLogAttr" => with_string(ctx, a[0], |s| s.flags & SSA_BREAK != 0).unwrap_or(false).then_some(a[0] + 16).unwrap_or(0),
        // (ssa, icp, fTrailing, &x)
        "ScriptStringCPtoX" => {
            let answer = with_string(ctx, a[0], |s| {
                if s.flags & SSA_GLYPHS == 0 {
                    return Err(S_FALSE);
                }
                match s.cp_to_x(int(a[1]), a[2] != 0) {
                    Some(x) => Ok(x),
                    None => {
                        s.invalid = true;
                        Err(E_INVALIDARG)
                    }
                }
            });
            match answer {
                Some(Ok(x)) if a[3] != 0 => {
                    write_u32(memory, a[3], x as u32);
                    u64::from(S_OK)
                }
                Some(Err(hr)) => u64::from(hr),
                _ => u64::from(S_FALSE),
            }
        }
        // (ssa, iX, &cp, &trailing)
        "ScriptStringXtoCP" => match with_string(ctx, a[0], |s| (s.flags & SSA_GLYPHS != 0).then(|| s.x_to_cp(int(a[1])))) {
            Some(Some((cp, trailing))) if a[2] != 0 && a[3] != 0 => {
                write_u32(memory, a[2], cp as u32);
                write_u32(memory, a[3], trailing as u32);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        // (ssa, piDx)
        "ScriptStringGetLogicalWidths" => match with_string(ctx, a[0], |s| (s.flags & SSA_GLYPHS != 0).then(|| (0..s.items.len()).flat_map(|k| s.item_widths(k)).collect::<Vec<i32>>())) {
            Some(Some(widths)) => {
                write_i32s(memory, a[1], &widths);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        // (ssa, puOrder): each glyph's visual position, by logical glyph.
        "ScriptStringGetOrder" => match with_string(ctx, a[0], |s| {
            (s.flags & SSA_GLYPHS != 0).then(|| {
                let mut starts = vec![0usize; s.items.len()];
                let mut at = 0;
                for &item in &s.visual {
                    starts[item] = at;
                    at += s.runs[item].shaped.glyphs.len();
                }
                (0..s.items.len()).flat_map(|k| (0..s.runs[k].shaped.glyphs.len()).map(|g| (starts[k] + g) as i32).collect::<Vec<i32>>()).collect::<Vec<i32>>()
            })
        }) {
            Some(Some(order)) => {
                write_i32s(memory, a[1], &order);
                u64::from(S_OK)
            }
            _ => u64::from(S_FALSE),
        },
        "ScriptStringValidate" => match with_string(ctx, a[0], |s| s.invalid) {
            Some(true) => u64::from(S_FALSE),
            Some(false) => u64::from(S_OK),
            None => u64::from(E_INVALIDARG),
        },
        // (&ssa)
        "ScriptStringFree" => {
            let ssa = own(if a[0] != 0 { read_ptr(memory, a[0]) } else { 0 });
            let removed = ctx.shared.borrow_mut().ext.get_mut::<State>().strings.remove(&ssa);
            match removed {
                Some(analysis) => {
                    free(ctx, ssa);
                    write_ptr(memory, a[0], 0);
                    u64::from(if analysis.invalid { E_INVALIDARG } else { S_OK })
                }
                None => u64::from(E_INVALIDARG),
            }
        }
        "ScriptItemize" => u64::from(script_itemize(memory, &a, false)),
        "ScriptItemizeOpenType" => u64::from(script_itemize(memory, &a, true)),
        "ScriptShape" => u64::from(script_shape(ctx, memory, &a)),
        "ScriptPlace" => u64::from(script_place(ctx, memory, &a)),
        "ScriptTextOut" => u64::from(script_text_out(ctx, memory, &a)),
        "ScriptShapeOpenType" => u64::from(script_shape_open_type(ctx, memory, &a)),
        "ScriptPlaceOpenType" => u64::from(script_place_open_type(ctx, memory, &a)),
        "ScriptGetFontScriptTags" | "ScriptGetFontLanguageTags" | "ScriptGetFontFeatureTags" | "ScriptGetFontAlternateGlyphs" | "ScriptSubstituteSingleGlyph" | "ScriptPositionSingleGlyph" => {
            u64::from(open_type_call(ctx, memory, name, &a).unwrap_or(E_INVALIDARG))
        }
        // (&cache)
        "ScriptFreeCache" => {
            if a[0] != 0 {
                let token = own(read_ptr(memory, a[0]));
                if token != 0 && ctx.shared.borrow_mut().ext.get_mut::<State>().caches.remove(&token).is_some() {
                    free(ctx, token);
                }
                write_ptr(memory, a[0], 0);
            }
            u64::from(S_OK)
        }
        // (hdc, &cache, &height)
        "ScriptCacheGetHeight" => {
            if a[2] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(font) => {
                    // A raster font's: its bitmap face's cell, on the DC
                    // the cache was first used on (#1376).
                    let raster = cache_raster(ctx, memory, a[0] as u32, a[1]).map(|face| face.cell().0);
                    write_u32(memory, a[2], raster.unwrap_or(font.text_metrics().height) as u32);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (hdc, &cache, SCRIPT_FONTPROPERTIES*)
        "ScriptGetFontProperties" => {
            if a[2] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(_) if read_u32(memory, a[2]) != 16 => u64::from(E_INVALIDARG),
                Ok(font) => {
                    let properties = match cache_raster(ctx, memory, a[0] as u32, a[1]) {
                        Some(raster) => raster_font_properties(cache_default(ctx, memory, a[1], &raster.font)),
                        None => font_properties(&font),
                    };
                    write_u16s(memory, a[2] + 4, &properties);
                    write_u32(memory, a[2] + 12, 0);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (hdc, &cache, chars, count, flags, glyphs): S_FALSE when a
        // character has no glyph (0 given for it).
        "ScriptGetCMap" => match cache_font(ctx, memory, a[0] as u32, a[1]) {
            Ok(font) => {
                let text = read_u16s(memory, a[2], int(a[3]).max(0) as usize);
                let rtl = a[4] as u32 & 1 != 0;
                let mut glyphs = vec![0u16; text.len()];
                let mut missing = false;
                // A raster face's glyphs are its bytes; one it lacks is
                // its default glyph (#1423), S_FALSE as for any
                // (`raster_cmap`, #1442).
                // The default glyph as the cache gives it (#1457).
                let raster = cache_raster(ctx, memory, a[0] as u32, a[1]).map(|face| (cache_default(ctx, memory, a[1], &face.font), face));
                for (at, code, units) in analyzer::code_points(&text) {
                    let code = if rtl { analyzer::mirrored(code) } else { code };
                    let glyph = match &raster {
                        Some((default, face)) => {
                            let (glyph, defaulted) = raster_cmap(&face.font, code, *default);
                            glyphs[at..at + units].fill(glyph);
                            missing |= defaulted;
                            continue;
                        }
                        None => font.glyph(code),
                    };
                    missing |= glyph == 0;
                    glyphs[at..at + units].fill(glyph);
                }
                write_u16s(memory, a[5], &glyphs);
                u64::from(if missing { S_FALSE } else { S_OK })
            }
            Err(hr) => u64::from(hr),
        },
        // (hdc, &cache, glyph, ABC*)
        "ScriptGetGlyphABCWidth" => {
            if a[3] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            match cache_font(ctx, memory, a[0] as u32, a[1]) {
                Ok(font) => {
                    // A raster font's glyph (a byte, `raster_placed_char`):
                    // no overhangs, its advance as ScriptPlace gives it
                    // alone, on the DC the cache was first used on (#1366,
                    // #1376: MS Sans Serif's 'A' 0 9 0, where a unit is
                    // 2/3 of a pixel 0 14 0; #1442).
                    let (aw, bw, cw) = match cache_raster(ctx, memory, a[0] as u32, a[1]) {
                        Some(face) => (0, gdi::mixed::each_advance_in(ctx, &face, &[raster_placed_char(&face.font, a[2] as u16)])[0], 0),
                        None => glyph_abc(&font, a[2] as u16),
                    };
                    write_i32s(memory, a[3], &[aw, bw, cw]);
                    u64::from(S_OK)
                }
                Err(hr) => u64::from(hr),
            }
        }
        // (&SCRIPT_PROPERTIES**, &count)
        "ScriptGetProperties" => {
            if a[0] == 0 && a[1] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            if a[0] != 0 {
                let table = properties_table(ctx, memory);
                write_ptr(memory, a[0], u64::from(table));
            }
            if a[1] != 0 {
                write_u32(memory, a[1], SCRIPTS.len() as u32);
            }
            u64::from(S_OK)
        }
        // (chars, count, flags): SIC_COMPLEX 1, SIC_ASCIIDIGIT 2,
        // SIC_NEUTRAL 4.
        "ScriptIsComplex" => {
            let (len, flags) = (int(a[1]), a[2] as u32);
            if a[0] == 0 || len < 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let text = read_u16s(memory, a[0], len as usize);
            u64::from(if is_complex(&text, flags) { S_OK } else { S_FALSE })
        }
        // (chars, count, SCRIPT_ANALYSIS*, SCRIPT_LOGATTR*)
        "ScriptBreak" => {
            let len = int(a[1]);
            if len < 0 || a[3] == 0 {
                u64::from(E_INVALIDARG)
            } else if len == 0 {
                u64::from(E_FAIL)
            } else {
                let text = read_u16s(memory, a[0], len as usize);
                let analysis = Analysis(if a[2] != 0 { read_u32(memory, a[2]) } else { 0 });
                write(memory, a[3], &script_break_for(&text, analysis));
                u64::from(S_OK)
            }
        }
        // (runs, levels, visual to logical, logical to visual)
        "ScriptLayout" => {
            let runs = int(a[0]).max(0) as usize;
            if a[1] == 0 || (a[2] == 0 && a[3] == 0) {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let levels = read(memory, a[1], runs);
            let (order, position) = layout(&levels);
            write_i32s(memory, a[2], &order.iter().map(|&v| v as i32).collect::<Vec<i32>>());
            write_i32s(memory, a[3], &position.iter().map(|&v| v as i32).collect::<Vec<i32>>());
            u64::from(S_OK)
        }
        // (iCP, fTrailing, cChars, cGlyphs, clusters, visattrs, advances,
        // psa, &x)
        "ScriptCPtoX" => {
            let (chars, glyphs) = (int(a[2]).max(0) as usize, int(a[3]).max(0) as usize);
            let clusters = read_u16s(memory, a[4], chars);
            let visattrs = read_u16s(memory, a[5], glyphs);
            let advances = read_i32s(memory, a[6], glyphs);
            let analysis = Analysis(if a[7] != 0 { read_u32(memory, a[7]) } else { 0 });
            let units = api_caret_units(&clusters, &visattrs, &advances, analysis);
            write_u32(memory, a[8], cp_to_x(int(a[0]), a[1] != 0, &units, analysis.reversed()) as u32);
            u64::from(S_OK)
        }
        // (iX, cChars, cGlyphs, clusters, visattrs, advances, psa, &cp,
        // &trailing)
        "ScriptXtoCP" => {
            let (chars, glyphs) = (int(a[1]).max(0) as usize, int(a[2]).max(0) as usize);
            let clusters = read_u16s(memory, a[3], chars);
            let visattrs = read_u16s(memory, a[4], glyphs);
            let advances = read_i32s(memory, a[5], glyphs);
            let analysis = Analysis(if a[6] != 0 { read_u32(memory, a[6]) } else { 0 });
            let units = api_caret_units(&clusters, &visattrs, &advances, analysis);
            let (cp, trailing) = x_to_cp(int(a[0]), &units, analysis.reversed(), far_edge_inside(analysis.script()));
            write_u32(memory, a[7], cp as u32);
            write_u32(memory, a[8], trailing as u32);
            u64::from(S_OK)
        }
        // (psa, cChars, cGlyphs, advances, clusters, visattrs, widths)
        "ScriptGetLogicalWidths" => {
            let (chars, glyphs) = (int(a[1]).max(0) as usize, int(a[2]).max(0) as usize);
            let analysis = Analysis(if a[0] != 0 { read_u32(memory, a[0]) } else { 0 });
            let advances = read_i32s(memory, a[3], glyphs);
            let clusters = read_u16s(memory, a[4], chars);
            write_i32s(memory, a[6], &logical_widths(&clusters, &advances, analysis.reversed()));
            u64::from(S_OK)
        }
        // (visattrs, advances, cGlyphs, iDx, iMinKashida, justified)
        "ScriptJustify" => {
            let glyphs = int(a[2]).max(0) as usize;
            if a[0] == 0 || a[1] == 0 || a[5] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            }
            let visattrs = read_u16s(memory, a[0], glyphs);
            let advances = read_i32s(memory, a[1], glyphs);
            write_i32s(memory, a[5], &justify(&visattrs, &advances, int(a[3]), int(a[4])));
            u64::from(if justify_does_nothing(&visattrs, int(a[3])) { S_FALSE } else { S_OK })
        }
        // (locale, SCRIPT_DIGITSUBSTITUTE*)
        "ScriptRecordDigitSubstitution" => {
            if a[1] == 0 {
                return Some(ApiOutcome::wide(u64::from(E_POINTER), count));
            }
            write(memory, a[1], &digit_substitution(a[0] as u32));
            u64::from(S_OK)
        }
        // (SCRIPT_DIGITSUBSTITUTE*, SCRIPT_CONTROL*, SCRIPT_STATE*)
        "ScriptApplyDigitSubstitution" => {
            let (sds, control, state) = (a[0], a[1], a[2]);
            if control == 0 || state == 0 {
                return Some(ApiOutcome::wide(u64::from(E_POINTER), count));
            }
            let record = if sds != 0 { read(memory, sds, 8) } else { digit_substitution(0x400)[..8].to_vec() };
            let Some((language, context, substitute)) = applied_digit_substitution(&record) else {
                return Some(ApiOutcome::wide(u64::from(E_INVALIDARG), count));
            };
            let c = read_u32(memory, control);
            write_u32(memory, control, (c & !0x1_FFFF) | u32::from(language) | (u32::from(context) << 16));
            let s = read(memory, state, 2);
            let s = (u16::from_le_bytes([s[0], s[1]]) & !0x100) | (u16::from(substitute) << 8);
            write(memory, state, &s.to_le_bytes());
            u64::from(S_OK)
        }
        _ => return None,
    };
    Some(ApiOutcome::wide(value, count))
}

/// What ScriptApplyDigitSubstitution makes of a SCRIPT_DIGITSUBSTITUTE
/// (its national and traditional digit languages, a WORD each, and
/// DigitSubstitute): SCRIPT_CONTROL's uDefaultLanguage and
/// fContextDigits and SCRIPT_STATE's fDigitSubstitute; None for a
/// DigitSubstitute it does not know. Windows (#829, run 50325078160)
/// makes of ar-EG's record (national and traditional LANG_ARABIC,
/// SCRIPT_DIGITSUBSTITUTE_CONTEXT) language 1, fContextDigits 1 and
/// fDigitSubstitute 1; SCRIPT_DIGITSUBSTITUTE_NONE gives English and
/// both flags off, NATIONAL and TRADITIONAL their language with
/// fDigitSubstitute alone (the header's meaning of them).
pub fn applied_digit_substitution(record: &[u8]) -> Option<(u16, bool, bool)> {
    let word = |at: usize| u16::from(record.get(at).copied().unwrap_or(0)) | (u16::from(record.get(at + 1).copied().unwrap_or(0)) << 8);
    let (national, traditional) = (word(0), word(2));
    match record.get(4).copied().unwrap_or(1) {
        0 => Some((national, true, true)),
        1 => Some((0x09, false, false)),
        2 => Some((national, false, true)),
        3 => Some((traditional, false, true)),
        _ => None,
    }
}

/// ScriptIsComplex's answer: whether `text` has a character of a complex
/// script (SIC_COMPLEX), an ASCII digit (SIC_ASCIIDIGIT) or one of a
/// script that is not complex (SIC_NEUTRAL).
pub fn is_complex(text: &[u16], flags: u32) -> bool {
    let mut i = 0;
    while i < text.len() {
        if flags & 2 != 0 && (0x30..=0x39).contains(&text[i]) {
            return true;
        }
        let (script, units) = char_script(text, i);
        // (A symbol is complex to its SCRIPT_PROPERTIES, Windows' script
        // 88's; whether ScriptIsComplex counts it is not measured, and it
        // is taken as the Latin text it was before #983.)
        let complex = is_complex_script(script) && !matches!(script, script::SYMBOL | script::EMOJI);
        if (complex && flags & 1 != 0) || (!complex && flags & 4 != 0) {
            return true;
        }
        i += units;
    }
    false
}

/// SCRIPT_DIGITSUBSTITUTE for a locale (12 bytes): the national digits'
/// language (Arabic's and Persian's own, else English), the traditional
/// digits' (the locale's), and DigitSubstitute: CONTEXT (0) for Arabic and
/// Persian, else NONE (1), as their locales' LOCALE_IDIGITSUBSTITUTION
/// (0: context, 1: none) give it.
pub fn digit_substitution(locale: u32) -> [u8; 12] {
    let locale = match locale {
        0 | 0x400 | 0x800 => 0x409,
        other => other,
    };
    let primary = (locale & 0x3FF) as u16;
    let arabic = matches!(primary, 0x01 | 0x29);
    let national = if arabic { primary } else { 0x09 };
    let mut out = [0u8; 12];
    out[..2].copy_from_slice(&national.to_le_bytes());
    out[2..4].copy_from_slice(&primary.to_le_bytes());
    out[4] = if arabic { 0 } else { 1 };
    out
}

/// ScriptGetProperties' table in the process: a pointer to each script's
/// SCRIPT_PROPERTIES, then the properties.
fn properties_table(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> u32 {
    let made = ctx.shared.borrow().ext.get::<State>().properties;
    if made != 0 {
        return made;
    }
    let ptr = memory.ptr_size();
    let n = SCRIPTS.len() as u32;
    let table = alloc(ctx, n * ptr + n * 8);
    if table == 0 {
        return 0;
    }
    for i in 0..n {
        let props = table + n * ptr + i * 8;
        write_ptr(memory, u64::from(table + i * ptr), u64::from(props));
        write(memory, u64::from(props), &properties(i as u16));
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().properties = table;
    table
}

/// Uniscribe in the DLL registry: a program's calls of USP10.dll, 32-bit
/// and 64-bit alike.
pub struct Uniscribe;

/// What `leaves` registers.
pub static DLL: Uniscribe = Uniscribe;

fn is_usp10(dll: &str) -> bool {
    dll.eq_ignore_ascii_case("usp10.dll") || dll.eq_ignore_ascii_case("usp10")
}

impl crate::win32::dlls::Dll for Uniscribe {
    fn name(&self) -> &'static str {
        "usp10"
    }

    fn order(&self) -> u8 {
        12
    }

    fn arg_count32(&self, dll: &str, name: &str) -> crate::win32::dlls::Answer<usize> {
        is_usp10(dll).then(|| arg_count(name))
    }

    fn call32(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &str, args: &[u32], _caller: u32) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_usp10(dll).then(|| call(ctx, memory, name, &args.iter().map(|&a| u64::from(a)).collect::<Vec<u64>>()))
    }

    fn arg_count64(&self, dll: &str, name: &ImportName) -> crate::win32::dlls::Answer<usize> {
        is_usp10(dll).then(|| name.as_str().and_then(arg_count64))
    }

    fn call64(&self, ctx: &ApiContext, memory: &mut dyn GuestMemory, dll: &str, name: &ImportName, args: &[u64]) -> crate::win32::dlls::Answer<ApiOutcome> {
        is_usp10(dll).then(|| call(ctx, memory, name.as_str()?, args))
    }
    /// GDI's text of complex scripts, shaped as the language pack shapes
    /// it (`lpk`).
    fn shape_line(&self, linked: &ttfont::Linked, units: &[u16], how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
        shape_gdi_line_with(linked, units, how)
    }
}

mod scripts;
mod itemize;
mod shaped;
mod measure;
mod fonts;
mod ssa;
mod item_chain;
mod ot_calls;
pub use self::{scripts::*, itemize::*, shaped::*, measure::*, fonts::*, ssa::*, ot_calls::*};
use self::item_chain::*;
mod arabic;
/// The bidi algorithm, shared with DirectWrite's analyzer (`dwrite::bidi`).
pub use super::dwrite::bidi;
pub mod opentype;
pub mod shaping;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod opentype_tests;
#[cfg(test)]
mod state_tests;
#[cfg(test)]
mod bidi60_tests;
#[cfg(test)]
mod state60_tests;
#[cfg(test)]
mod gdi_tests;
#[cfg(test)]
mod gdi_support;
#[cfg(test)]
mod raster_scaled_tests;
#[cfg(test)]
mod cache_tests;
#[cfg(test)]
mod raster_props_tests;
#[cfg(test)]
mod raster_missing_tests;
#[cfg(test)]
mod raster_bytes_tests;
#[cfg(test)]
mod kept_default_tests;
#[cfg(test)]
mod usp_guest_tests;
#[cfg(test)]
mod edit_tests;
#[cfg(test)]
mod run_abc_tests;
#[cfg(test)]
mod open_type_calls_tests;
#[cfg(test)]
mod glyph_abc_tests;
#[cfg(test)]
mod measured_kern_tests;
#[cfg(test)]
mod high_tests;
