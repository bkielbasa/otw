//! What the tests of GDI's and Uniscribe's lines share: memory DCs, their pixels, the calls and the guest's items.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::nt6::testing::Sparse;

pub(super) const W: u32 = 320;
pub(super) const H: u32 = 48;

pub(super) fn w(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(super) fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "GDI32.dll", name, args) as u32
}

pub(super) fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USER32.dll", name, args) as u32
}

pub(super) fn usp(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::nt6::testing::call32(ctx, memory, "USP10.dll", name, args) as u32
}

/// A white memory DC with `face` at -`size` pixels on a transparent
/// background, or None when the fonts folder lacks the face.
pub(super) fn dc_with(ctx: &ApiContext, memory: &mut Sparse, face: &str, size: i32) -> Option<u32> {
    crate::win32::fonts::db().family_index(face)?;
    let _ = memory.write_bytes(0x100, b"DISPLAY\0");
    let screen = gdi(ctx, memory, "CreateDCA", &[0x100, 0, 0, 0]);
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[screen]);
    let bitmap = gdi(ctx, memory, "CreateCompatibleBitmap", &[screen, W, H]);
    gdi(ctx, memory, "SelectObject", &[hdc, bitmap]);
    gdi(ctx, memory, "PatBlt", &[hdc, 0, 0, W, H, 0x00FF_0062]);
    let mut logfont = vec![0u8; 60];
    logfont[..4].copy_from_slice(&(-size).to_le_bytes());
    logfont[16..20].copy_from_slice(&400i32.to_le_bytes());
    logfont[28..28 + face.len()].copy_from_slice(face.as_bytes());
    let _ = memory.write_bytes(0x200, &logfont);
    let font = gdi(ctx, memory, "CreateFontIndirectA", &[0x200]);
    gdi(ctx, memory, "SelectObject", &[hdc, font]);
    gdi(ctx, memory, "SetBkMode", &[hdc, 1]);
    Some(hdc)
}

/// Two such DCs (what is drawn, and what it is compared with).
pub(super) fn pair(ctx: &ApiContext, memory: &mut Sparse, face: &str, size: i32) -> Option<(u32, u32)> {
    Some((dc_with(ctx, memory, face, size)?, dc_with(ctx, memory, face, size)?))
}

pub(super) fn put(memory: &mut Sparse, at: u32, text: &str) -> u32 {
    let units = w(text);
    let _ = memory.write_bytes(at, &units.iter().flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>());
    units.len() as u32
}

/// GetPixel of each pixel, row by row (read at once, #937).
pub(super) fn pixels(ctx: &ApiContext, memory: &mut Sparse, hdc: u32) -> Vec<u32> {
    crate::win32::gdi::pixels(ctx, memory, hdc, W as i32, H as i32)
}

pub(super) fn inked(pixels: &[u32]) -> bool {
    pixels.iter().any(|&p| p != 0xFFFFFF)
}

pub(super) fn extent(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32) -> i32 {
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, len, 0x900]);
    memory.read_u32(0x900).unwrap() as i32
}

/// A RECT at 0x980.
pub(super) fn rect(memory: &mut Sparse, r: [i32; 4]) {
    for (i, v) in r.iter().enumerate() {
        let _ = memory.write_u32(0x980 + i as u32 * 4, *v as u32);
    }
}

pub(super) const DT_RIGHT: u32 = 0x2;
pub(super) const DT_SINGLELINE: u32 = 0x20;
pub(super) const DT_NOCLIP: u32 = 0x100;
pub(super) const DT_RTLREADING: u32 = 0x20000;
pub(super) const DT_NOPREFIX: u32 = 0x800;

/// GCP_RESULTSW at 0x3000 (32-bit): lpOutString 0x3100, lpOrder 0x3200,
/// lpDx 0x3300, lpCaretPos 0x3400, lpClass 0x3500, lpGlyphs 0x3600,
/// nGlyphs `room`. GetCharacterPlacementW of the text at 0x1000.
pub(super) fn character_placement(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32, room: u32) -> u32 {
    let fields = [36, 0x3100, 0x3200, 0x3300, 0x3400, 0x3500, 0x3600, room, 0];
    for (i, v) in fields.iter().enumerate() {
        let _ = memory.write_u32(0x3000 + i as u32 * 4, *v);
    }
    gdi(ctx, memory, "GetCharacterPlacementW", &[hdc, 0x1000, len, 0, 0x3000, flags])
}

pub(super) fn u32s(memory: &mut Sparse, at: u32, n: usize) -> Vec<u32> {
    (0..n as u32).map(|i| memory.read_u32(at + i * 4).unwrap()).collect()
}

pub(super) fn i32s(memory: &mut Sparse, at: u32, n: usize) -> Vec<i32> {
    u32s(memory, at, n).into_iter().map(|v| v as i32).collect()
}

pub(super) fn u16s(memory: &mut Sparse, at: u32, n: usize) -> Vec<u16> {
    let bytes = memory.read_bytes(at, n * 2).unwrap();
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

pub(super) const GCP_REORDER: u32 = 0x2;
pub(super) const GCP_GLYPHSHAPE: u32 = 0x10;
pub(super) const GCP_LIGATE: u32 = 0x20;

/// `character_placement` with nMaxExtent `max` and preset classes
/// (lpClass at 0x3500) `classes`.
pub(super) fn placement_with(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, max: i32, flags: u32, classes: &[u8]) -> u32 {
    let fields = [36, 0x3100, 0x3200, 0x3300, 0x3400, 0x3500, 0x3600, 32, 0];
    for (i, v) in fields.iter().enumerate() {
        let _ = memory.write_u32(0x3000 + i as u32 * 4, *v);
    }
    let _ = memory.write_bytes(0x3500, &[0; 32]);
    let _ = memory.write_bytes(0x3500, classes);
    gdi(ctx, memory, "GetCharacterPlacementW", &[hdc, 0x1000, len, max as u32, 0x3000, flags])
}

pub(super) const GCP_DIACRITIC: u32 = 0x100;
pub(super) const GCP_JUSTIFY: u32 = 0x1_0000;
pub(super) const GCP_CLASSIN: u32 = 0x8_0000;
pub(super) const GCP_MAXEXTENT: u32 = 0x10_0000;

/// ScriptStringAnalyse(SSA_GLYPHS | SSA_FALLBACK | `flags`) of the text
/// at 0x1000: the analysis.
pub(super) fn analysed(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32) -> u32 {
    let hr = usp(ctx, memory, "ScriptStringAnalyse", &[hdc, 0x1000, len, len * 2 + 16, u32::MAX, SSA_GLYPHS | SSA_FALLBACK | flags, 0, 0, 0, 0, 0, 0, 0x800]);
    assert_eq!(hr, S_OK);
    memory.read_u32(0x800).unwrap()
}

/// An analysis' width, logical widths and each character's leading and
/// trailing edge.
pub(super) fn measures(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, len: u32) -> (i32, Vec<i32>, Vec<(i32, i32)>) {
    let size = usp(ctx, memory, "ScriptString_pSize", &[ssa]);
    let width = memory.read_u32(size).unwrap() as i32;
    assert_eq!(usp(ctx, memory, "ScriptStringGetLogicalWidths", &[ssa, 0xA00]), S_OK);
    let widths = (0..len).map(|i| memory.read_u32(0xA00 + i * 4).unwrap() as i32).collect();
    let mut edge = |cp: u32, trailing: u32| {
        assert_eq!(usp(ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
        memory.read_u32(0x900).unwrap() as i32
    };
    let edges = (0..len).map(|cp| (edge(cp, 0), edge(cp, 1))).collect();
    (width, widths, edges)
}

/// DrawTextW with DT_CALCRECT: the width it gives the rectangle.
pub(super) fn calc_width(ctx: &ApiContext, memory: &mut Sparse, hdc: u32, len: u32, flags: u32) -> i32 {
    const DT_CALCRECT: u32 = 0x400;
    rect(memory, [4, 8, 300, 40]);
    user(ctx, memory, "DrawTextW", &[hdc, 0x1000, len, 0x980, DT_SINGLELINE | DT_NOCLIP | DT_CALCRECT | flags]);
    memory.read_u32(0x988).unwrap() as i32 - 4
}

pub(super) fn string_cp_to_x(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, cp: u32, trailing: u32) -> i32 {
    assert_eq!(usp(ctx, memory, "ScriptStringCPtoX", &[ssa, cp, trailing, 0x900]), S_OK);
    memory.read_u32(0x900).unwrap() as i32
}

/// ScriptStringXtoCP: (character, trailing).
pub(super) fn string_x_to_cp(ctx: &ApiContext, memory: &mut Sparse, ssa: u32, x: i32) -> (i32, i32) {
    assert_eq!(usp(ctx, memory, "ScriptStringXtoCP", &[ssa, x as u32, 0x900, 0x904]), S_OK);
    (memory.read_u32(0x900).unwrap() as i32, memory.read_u32(0x904).unwrap() as i32)
}

/// An item as the guest prints it (`items_of`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct GuestItem {
    pub(super) pos: u32,
    pub(super) level: u32,
    pub(super) rtl: bool,
    pub(super) layout_rtl: bool,
    pub(super) overridden: bool,
    pub(super) link_before: bool,
    pub(super) link_after: bool,
    /// The SCRIPT_ANALYSIS, to shape with.
    pub(super) analysis: u32,
}

/// ScriptItemize of `text` through the call, with a program's
/// SCRIPT_CONTROL and SCRIPT_STATE bit fields (None: both NULL).
pub(super) fn guest_items(ctx: &ApiContext, memory: &mut Sparse, text: &str, controls: Option<(u32, u16)>) -> Vec<GuestItem> {
    let len = put(memory, 0x1000, text);
    let (control, state) = match controls {
        Some((control, state)) => {
            let _ = memory.write_u32(0x1F00, control);
            let _ = memory.write_bytes(0x1F10, &state.to_le_bytes());
            (0x1F00, 0x1F10)
        }
        None => (0, 0),
    };
    assert_eq!(usp(ctx, memory, "ScriptItemize", &[0x1000, len, 16, control, state, 0x2000, 0x2180]), S_OK, "{text:?}");
    let count = memory.read_u32(0x2180).unwrap();
    assert_eq!(memory.read_u32(0x2000 + count * 8), Some(len), "{text:?}: the item after the last");
    (0..count)
        .map(|k| {
            let (pos, a) = (memory.read_u32(0x2000 + k * 8).unwrap(), memory.read_u32(0x2004 + k * 8).unwrap());
            GuestItem { pos, level: a >> 16 & 0x1F, rtl: a & 1 << 10 != 0, layout_rtl: a & 1 << 11 != 0, overridden: a & 1 << 21 != 0, link_before: a & 1 << 12 != 0, link_after: a & 1 << 13 != 0, analysis: a }
        })
        .collect()
}

/// The guest's printed form of the items: (position, level, fRTL,
/// fOverrideDirection) each.
pub(super) fn printed(items: &[GuestItem]) -> Vec<(u32, u32, u32, u32)> {
    items.iter().map(|it| (it.pos, it.level, u32::from(it.rtl), u32::from(it.overridden))).collect()
}
