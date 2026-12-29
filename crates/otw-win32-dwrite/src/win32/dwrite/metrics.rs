//! A face's metrics as DirectWrite's structures: font and caret metrics, kerning, glyph image formats, GDI-compatible advances and boxes, LOGFONTs.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

pub(super) fn font_metrics(face: &fonts::Face) -> Vec<u8> {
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
pub(super) fn font_metrics1(face: &fonts::Face, head: Option<&[u8]>, os2: Option<&[u8]>, vary: impl Fn(&[u8; 4]) -> i32) -> Vec<u8> {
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
pub(super) fn mapped_range(data: &fonts::FaceData) -> (u32, u32) {
    let first = (0x20..0x100).find(|&c| data.glyph_index(c) != 0).unwrap_or(0x20);
    let last = (0x100..=0xFFFF).rev().find(|&c| data.glyph_index(c) != 0).unwrap_or(0xFF);
    (first, last)
}

/// The position of an integer or pointer argument that follows `floats`
/// FLOAT ones (`this` is 0): its own slot in 32-bit and x64 code, its
/// integer register in ARM64 code, which counts the FLOATs (S registers)
/// apart.
pub(super) fn int_at(memory: &dyn GuestMemory, position: usize, floats: usize) -> usize {
    if memory.is_arm64() {
        position - floats
    } else {
        position
    }
}

pub(super) fn be16(table: &[u8], at: usize) -> u16 {
    table.get(at..at + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]))
}

pub(super) fn be32(table: &[u8], at: usize) -> u32 {
    table.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// The `kern` table's horizontal format-0 subtables (the only kerning
/// IDWriteFontFace1 reports; GPOS is the text layout's): each one's pairs
/// as (offset of the first pair, count).
pub(super) fn kern_subtables(kern: &[u8]) -> Vec<(usize, usize)> {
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
pub(super) fn kern_adjustment(kern: &[u8], left: u16, right: u16) -> i32 {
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
pub(super) fn caret_metrics(hhea: Option<&[u8]>) -> [i16; 3] {
    match hhea.filter(|t| t.len() >= 24) {
        Some(t) => [be16(t, 18) as i16, be16(t, 20) as i16, be16(t, 22) as i16],
        None => [1, 0, 0],
    }
}

/// DWRITE_GLYPH_IMAGE_FORMATS' TRUETYPE, CFF, COLR and SVG.
pub(super) const FORMAT_TRUETYPE: u32 = 1;
pub(super) const FORMAT_CFF: u32 = 2;
pub(super) const FORMAT_COLR: u32 = 4;
pub(super) const FORMAT_SVG: u32 = 8;

/// The outline format of a face's glyphs: TrueType or CFF.
pub(super) fn outline_format(data: &fonts::FaceData) -> u32 {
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
pub(super) fn is_colour(data: &fonts::FaceData) -> bool {
    colr::is_colour_font(data.table(b"COLR"), data.table(b"CPAL"))
}

/// DWRITE_GLYPH_IMAGE_FORMATS of a face: its outlines, TrueType 1 or CFF
/// 2; COLR layers 4 (#369); SVG documents 8. No bitmaps (sbix, CBDT):
/// OTW hands none out.
pub(super) fn image_formats(data: &fonts::FaceData) -> u32 {
    let has = |tag: &[u8; 4]| data.tables.contains_key(tag);
    let outlines = u32::from(has(b"glyf")) | if has(b"CFF ") || has(b"CFF2") { FORMAT_CFF } else { 0 };
    outlines | if is_colour(data) { FORMAT_COLR } else { 0 } | if has(b"SVG ") { FORMAT_SVG } else { 0 }
}

/// The formats of one glyph: the face's outlines, and its layers and SVG
/// document when it has them.
pub(super) fn glyph_image_formats(data: &fonts::FaceData, glyph: u16) -> u32 {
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
pub(super) fn gdi_advance_pixels(data: &fonts::FaceData, glyph: u16, design: i32, ppem: f32, natural: bool, fitted: bool) -> Option<(i32, i32)> {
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
/// 50496470681, `dwrite/testdata/dwgdi-boxes-windows.txt`). Windows
/// measures the outline the font's instructions fit for ClearType
/// (`tthint::Mode::ClearType`, #1113; `natural`: GDI_NATURAL, without
/// the black-and-white widths), the unfitted one of a font without
/// instructions. Across, in sixths of a pixel: from the first sixth
/// whose middle is at or right of the leftmost point to one past the
/// last whose middle is at or left of the rightmost (the advance's
/// `advance` pixels the other end); down, in whole pixels: the rows of
/// that outline's black-and-white pixels, from a vertical origin at
/// OS/2's typographic ascent to a bottom at its descent, in whole
/// pixels as below. A glyph without an outline is a point at its
/// origin. What is still off is pinned in the tests
/// (`gdi_boxes_are_windows`): Liberation's GDI_CLASSIC boxes across,
/// which Windows fits into the black-and-white advance, some of
/// DejaVu's, and a sixth here and there.
pub(super) fn gdi_box(data: &fonts::FaceData, glyph: u16, whole: i32, advance: i32, natural: bool) -> Option<[i32; 4]> {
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
    let mode = crate::win32::tthint::Mode::ClearType { widths: !natural, gdi: false };
    let clear = data.hinted_outline(whole, glyph, mode).filter(|o| !o.points.is_empty());
    let (min, max) = match &clear {
        Some(o) => (o.points.iter().map(|p| i64::from(p.0)).min().unwrap_or(min), o.points.iter().map(|p| i64::from(p.0)).max().unwrap_or(max)),
        None => (min, max),
    };
    let (first, end) = ((min * 6 - 32 + 63).div_euclid(64), (max * 6 - 32).div_euclid(64) + 1);
    let (contours, rule) = match clear {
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
pub(super) fn per_glyph(memory: &mut dyn GuestMemory, indices: u64, count: u32, out: u64, width: u32, answer: impl Fn(u16, Option<u16>) -> Vec<u8>) {
    const PIECE: u32 = 4096;
    for first in (0..count).step_by(PIECE as usize) {
        let n = (count - first).min(PIECE);
        // One glyph more where there is one, for the last pair's right.
        let more = u32::from(first + n < count);
        let Some(bytes) = memory.read_bytes_at(indices.wrapping_add(u64::from(first) * 2), (n + more) as usize * 2) else { break };
        let glyphs: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let mut written = Vec::with_capacity((n * width) as usize);
        for i in 0..n as usize {
            written.extend(answer(glyphs[i], glyphs.get(i + 1).copied()));
        }
        if memory.write_bytes_at(out.wrapping_add(u64::from(first) * u64::from(width)), &written).is_none() {
            break;
        }
    }
}

pub(super) fn f32_at(value: u64) -> f32 {
    f32::from_bits(value as u32)
}

/// Copy a font file into guest memory once (for streams).
pub(super) fn file_view(ctx: &ApiContext, memory: &mut dyn GuestMemory, set: usize, db: &FontDb, file: usize) -> u32 {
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
pub(super) fn logfont(memory: &mut dyn GuestMemory, at: u64, face: &fonts::Face, family: &str) {
    let mut bytes = vec![0u8; 92];
    bytes[0..4].copy_from_slice(&(-16i32).to_le_bytes());
    bytes[16..20].copy_from_slice(&face.weight.to_le_bytes());
    bytes[20] = u8::from(face.style != 0);
    bytes[23] = 1; // DEFAULT_CHARSET
    for (index, unit) in wide(family).into_iter().take(31).enumerate() {
        bytes[28 + index * 2..30 + index * 2].copy_from_slice(&unit.to_le_bytes());
    }
    let _ = memory.write_bytes_at(at, &bytes);
}

/// The family index a face belongs to (its first listing); none for a
/// face of a font that was removed.
pub(super) fn family_of(db: &FontDb, face: usize) -> Option<usize> {
    db.families.iter().position(|f| f.faces.contains(&face))
}

/// The family names of a face taken from the Windows family `named` it
/// stands in for, else its font's own: the typographic one, and the
/// Windows one, which for a weight Windows has as a family of its own is
/// that ("Segoe UI Semibold").
pub(super) fn family_names(db: &FontDb, face: usize, named: Option<usize>) -> (String, String) {
    let info = &db.faces[face];
    let Some(family) = named.map(|f| db.families[f].name.clone()) else {
        return (info.family.clone(), info.win_family.clone());
    };
    let weight = info.win_family.strip_prefix(info.family.as_str()).unwrap_or("");
    let own = format!("{family}{weight}");
    let win = if db.windows_names(face).contains(&own) { own } else { family.clone() };
    (family, win)
}

/// The name of the family `named`, if any, else of the family a face
/// belongs to, else the face's own.
pub(super) fn family_name_of(db: &FontDb, face: usize, named: Option<usize>) -> String {
    named.or_else(|| family_of(db, face)).map_or_else(|| db.faces[face].family.clone(), |family| db.families[family].name.clone())
}
