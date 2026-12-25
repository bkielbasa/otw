//! GDI32's GdiGetCharDimensions, GdiGetCodePage, GetFontUnicodeRanges
//! and CreateFontIndirectEx (#2261), as Windows answered `gui2261.c`
//! (testdata/gui2261-windows-x64.txt):
//!
//! - GdiGetCharDimensions(DC, TEXTMETRICW out, height out): the width
//!   dialogs take as a font's average: the extent of "a-zA-Z" divided by
//!   26, plus 1, halved; the font's TEXTMETRICW and its tmHeight in the
//!   outs that are there. No DC: 0.
//! - GdiGetCodePage: the code page of the DC's font's character set
//!   (SYMBOL_CHARSET 42, OEM_CHARSET 1 and for the stock OEM font 0, the
//!   ANSI code page for ANSI, DEFAULT and unknown ones and for no DC).
//! - GetFontUnicodeRanges: a GLYPHSET (16 bytes and a WCRANGE of 4 for
//!   each run of characters the font has, flAccel GS_8BIT_INDICES when
//!   its glyph indices fit a byte); the size it takes, also with no
//!   buffer. No DC: 0.
//! - CreateFontIndirectEx: the font of the LOGFONT an ENUMLOGFONTEXDV
//!   starts with; NULL: NULL.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{gdi::GdiObject, unicode, ApiContext, GuestMemory};

use super::{api, forward_all, whole, whole_all};

const GDI: &str = "GDI32.dll";
/// TEXTMETRICW's size.
const METRICS: u32 = 60;
const LETTERS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
/// OEM_FIXED_FONT's handle.
const STOCK_OEM_FONT: u32 = crate::win32::gdi::STOCK_BASE + 10 * 4;
const GGI_MARK_NONEXISTING_GLYPHS: u32 = 1;
const GS_8BIT_INDICES: u32 = 1;
/// How many characters one GetGlyphIndices call is asked about.
const CHUNK: u32 = 4096;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GdiGetCodePage" | "CreateFontIndirectExA" | "CreateFontIndirectExW" => 1,
        "GetFontUnicodeRanges" => 2,
        "GdiGetCharDimensions" => 3,
        _ => return None,
    })
}

/// The average character width of a font whose 52 letters are `extent`
/// wide together.
pub fn average_width(extent: i32) -> i32 {
    (extent / 26 + 1) / 2
}

/// The code page of a font of `charset` (`stock_oem`: OEM_FIXED_FONT).
pub fn charset_code_page(charset: u8, stock_oem: bool) -> u32 {
    match charset {
        2 => 42,
        128 => 932,
        129 => 949,
        130 => 1361,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        255 if stock_oem => 0,
        255 => 1,
        _ => unicode::ACP,
    }
}

/// The runs of characters among `have` (in rising order), as WCRANGEs:
/// (first, count).
pub fn ranges(have: &[u16]) -> Vec<(u16, u16)> {
    let mut runs: Vec<(u16, u16)> = Vec::new();
    for &c in have {
        match runs.last_mut() {
            Some((low, count)) if u32::from(*low) + u32::from(*count) == u32::from(c) => *count += 1,
            _ => runs.push((c, 1)),
        }
    }
    runs
}

/// A GLYPHSET of `runs`.
pub fn glyph_set(runs: &[(u16, u16)], byte_indices: bool) -> Vec<u8> {
    let total: u32 = runs.iter().map(|&(_, count)| u32::from(count)).sum();
    let mut out = Vec::with_capacity(16 + 4 * runs.len());
    for value in [16 + 4 * runs.len() as u32, if byte_indices { GS_8BIT_INDICES } else { 0 }, total, runs.len() as u32] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for &(low, count) in runs {
        out.extend_from_slice(&low.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
    }
    out
}

/// The characters of the Basic Multilingual Plane the DC's font has, and
/// whether every glyph index of theirs fits a byte. None: no such DC.
fn characters(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32) -> Option<(Vec<u16>, bool)> {
    let scratch = crate::win32::user::scratch(ctx, CHUNK * 4);
    if scratch == 0 {
        return None;
    }
    let (text, glyphs) = (scratch, scratch + CHUNK * 2);
    let mut have = Vec::new();
    let mut bytes_only = true;
    let mut failed = false;
    for first in (0..0x1_0000u32).step_by(CHUNK as usize) {
        let units: Vec<u8> = (first..first + CHUNK).flat_map(|c| (c as u16).to_le_bytes()).collect();
        let _ = memory.write_bytes(text, &units);
        if api(ctx, memory, GDI, "GetGlyphIndicesW", &[hdc, text, CHUNK, glyphs, GGI_MARK_NONEXISTING_GLYPHS]) != CHUNK {
            failed = true;
            break;
        }
        let got = memory.read_bytes(glyphs, CHUNK as usize * 2).unwrap_or_default();
        for (i, glyph) in got.chunks_exact(2).map(|g| u16::from_le_bytes([g[0], g[1]])).enumerate() {
            if glyph != 0xFFFF {
                have.push((first as usize + i) as u16);
                bytes_only &= glyph < 256;
            }
        }
    }
    crate::win32::user::free_scratch(ctx, scratch);
    (!failed).then_some((have, bytes_only))
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        // (DC, TEXTMETRICW out, height out)
        "GdiGetCharDimensions" => {
            if !ctx.shared.borrow().gdi.dcs.contains_key(&args[0]) {
                return Some(0);
            }
            let (metrics_at, height_at) = (whole(ctx, args, 1), whole(ctx, args, 2));
            let scratch = crate::win32::user::scratch(ctx, 256);
            if scratch == 0 {
                return Some(0);
            }
            let (text, size, metrics) = (scratch, scratch + 120, scratch + 136);
            unicode::write_wide_at(memory, u64::from(text), &LETTERS.encode_utf16().collect::<Vec<_>>(), true);
            let _ = memory.write_bytes(metrics, &vec![0; METRICS as usize]);
            let measured = api(ctx, memory, GDI, "GetTextExtentPointW", &[args[0], text, LETTERS.len() as u32, size]) != 0 // guard: values (a DC)
                && api(ctx, memory, GDI, "GetTextMetricsW", &[args[0], metrics]) != 0; // guard: values (a DC)
            let extent = memory.read_u32(size).unwrap_or(0) as i32;
            let filled = memory.read_bytes(metrics, METRICS as usize).unwrap_or_default();
            crate::win32::user::free_scratch(ctx, scratch);
            if !measured || filled.len() < 4 {
                return Some(0);
            }
            if metrics_at != 0 {
                let _ = memory.write_bytes_at(metrics_at, &filled);
            }
            if height_at != 0 {
                // (tmHeight is the TEXTMETRIC's first field.)
                let _ = memory.write_bytes_at(height_at, &filled[..4]);
            }
            average_width(extent) as u32
        }
        "GdiGetCodePage" => {
            let shared = ctx.shared.borrow();
            let Some(dc) = shared.gdi.dcs.get(&args[0]) else { return Some(unicode::ACP) };
            match shared.gdi.objects.get(&dc.attrs.font) {
                Some(GdiObject::Font(font)) => charset_code_page(font.charset, dc.attrs.font == STOCK_OEM_FONT),
                _ => unicode::ACP,
            }
        }
        // (DC, GLYPHSET out)
        "GetFontUnicodeRanges" => {
            if !ctx.shared.borrow().gdi.dcs.contains_key(&args[0]) {
                return Some(0);
            }
            let Some((have, bytes_only)) = characters(ctx, memory, args[0]) else { return Some(0) };
            let set = glyph_set(&ranges(&have), bytes_only);
            let at = whole(ctx, args, 1);
            if at != 0 {
                let _ = memory.write_bytes_at(at, &set);
            }
            set.len() as u32
        }
        "CreateFontIndirectExA" | "CreateFontIndirectExW" => {
            let a = whole_all(ctx, args);
            if a[0] == 0 {
                return Some(0);
            }
            forward_all(ctx, memory, GDI, if name.ends_with('W') { "CreateFontIndirectW" } else { "CreateFontIndirectA" }, &a[..1])
        }
        _ => return None,
    })
}

#[cfg(test)]
#[path = "gdi32_font_tests.rs"]
mod tests;
