//! The item chain's calls: ScriptItemize, ScriptShape and ScriptPlace.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The item chain ───────────────────────────────────────────────────────

/// SCRIPT_CONTROL and SCRIPT_STATE at these addresses (0: none).
pub(super) fn read_controls(memory: &mut dyn GuestMemory, control: u64, state: u64) -> Controls {
    Controls {
        control: (control != 0).then(|| read_u32(memory, control)),
        state: (state != 0).then(|| {
            let b = read(memory, state, 2);
            u16::from_le_bytes([b[0], b[1]])
        }),
    }
}

/// ScriptItemize(pwcInChars, cInChars, cMaxItems, psControl, psState,
/// pItems, pcItems), and ScriptItemizeOpenType, which has pScriptTags
/// before pcItems: each item's OpenType script tag (`latn` for Latin
/// text, measured on Windows, #829), the items the same.
pub(super) fn script_itemize(memory: &mut dyn GuestMemory, a: &[u64], open_type: bool) -> u32 {
    let (chars, count, max_items, state, items_at) = (a[0], a[1] as u32 as i32, a[2] as u32 as i32, a[4], a[5]);
    let (tags_at, count_at) = if open_type { (a[6], a[7]) } else { (0, a[6]) };
    if chars == 0 || count <= 0 || items_at == 0 || max_items < 2 || (open_type && tags_at == 0) {
        return E_INVALIDARG;
    }
    let text = read_u16s(memory, chars, count as usize);
    let controls = read_controls(memory, a[3], state);
    let items = if open_type { itemize_open_type(&text, &controls) } else { itemize_with(&text, &controls) };
    if items.len() + 1 > max_items as usize {
        return E_OUTOFMEMORY;
    }
    let mut bytes = Vec::with_capacity((items.len() + 1) * 8);
    for item in &items {
        bytes.extend_from_slice(&(item.pos as i32).to_le_bytes());
        bytes.extend_from_slice(&item.analysis.0.to_le_bytes());
    }
    bytes.extend_from_slice(&count.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    write(memory, items_at, &bytes);
    if tags_at != 0 {
        write_i32s(memory, tags_at, &items.iter().map(|item| tag_value(item_tag(item.analysis.script())) as i32).collect::<Vec<i32>>());
    }
    if count_at != 0 {
        write_u32(memory, count_at, items.len() as u32);
    }
    S_OK
}

/// ScriptShape. SCRIPT_STATE's fGcpClusters ("generate the LogClust array
/// the same way as GetCharacterPlacement does in Arabic and Hebrew
/// Windows95") is read and changes nothing, as on Windows (#812,
/// measured on Windows Server 2025 10.0.26100.34034, run 50468559694:
/// Hebrew with points and Arabic with lam-alef and harakat in four
/// fonts shape, place and answer ScriptCPtoX the same with the flag and
/// without, by ScriptShape and ScriptShapeOpenType, in visual and
/// logical order; the clusters are Uniscribe's, not
/// GetCharacterPlacementW's lpOrder). ScriptItemize copies the flag into
/// its items like the state's others (`itemize_inner`).
pub(super) fn script_shape(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, chars, count, max_glyphs, psa, glyphs_at, clusters_at, visattrs_at, count_at) =
        (a[0] as u32, a[1], a[2], a[3] as u32 as i32, a[4] as u32 as i32, a[5], a[6], a[7], a[8], a[9]);
    if visattrs_at == 0 || count_at == 0 || count < 0 {
        return E_INVALIDARG;
    }
    if count > max_glyphs {
        return E_OUTOFMEMORY;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    if clusters_at == 0 {
        return E_FAIL;
    }
    // A raster font has no glyph indices: its glyphs are the characters'
    // codes. Windows leaves the item's fNoGlyphIndex as it was (measured,
    // #829: 0 after ScriptShape on the System font), so the other calls
    // of the chain look at the DC's font themselves (`item_analysis`).
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let text = read_u16s(memory, chars, count as usize);
    let raster = cache_raster(ctx, memory, hdc, psc);
    if raster.is_some() && raster_lacks_script(analysis.script()) {
        return shaping::USP_E_SCRIPT_NOT_IN_FONT;
    }
    let mut shaped = match shape_run(&font, &text, analysis, [0; 4], [0; 4], &[]) {
        Ok((shaped, _)) => shaped,
        Err(hr) => return hr,
    };
    if shaped.glyphs.len() > max_glyphs as usize {
        return E_OUTOFMEMORY;
    }
    if let Some(face) = &raster {
        for (glyph, &attr) in shaped.glyphs.iter_mut().zip(&shaped.visattrs) {
            glyph.glyph = raster_glyph(&face.font, glyph.glyph, attr & ZERO_WIDTH != 0);
        }
    }
    write_u16s(memory, glyphs_at, &shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<u16>>());
    write_u16s(memory, clusters_at, &shaped.clusters);
    write_u16s(memory, visattrs_at, &shaped.visattrs);
    write_u32(memory, count_at, shaped.glyphs.len() as u32);
    S_OK
}

/// A character's advance in a font or, when it has none of it, in the
/// font linked to it that has (fNoGlyphIndex glyphs: characters).
pub(super) fn char_advance(ctx: &ApiContext, hdc: u32, font: &Font, unit: u16) -> i32 {
    if font.glyph(u32::from(unit)) != 0 || hdc == 0 {
        return font.char_advance(u32::from(unit));
    }
    ttfont::linked_advances(ctx, hdc, &[unit]).map_or_else(|| font.char_advance(u32::from(unit)), |(a, _)| a[0])
}

pub(super) fn script_place(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, glyphs_at, count, visattrs_at, psa, advances_at, offsets_at, abc_at) =
        (a[0] as u32, a[1], a[2], a[3] as u32 as i32, a[4], a[5], a[6], a[7], a[8]);
    if visattrs_at == 0 {
        return E_INVALIDARG;
    }
    if offsets_at == 0 {
        return E_FAIL;
    }
    let font = match cache_font(ctx, memory, hdc, psc) {
        Ok(font) => font,
        Err(hr) => return hr,
    };
    let count = count.max(0) as usize;
    let analysis = item_analysis(ctx, memory, hdc, psc, psa);
    let glyphs = read_u16s(memory, glyphs_at, count);
    let visattrs = read_u16s(memory, visattrs_at, count);
    let mut abcs = Vec::with_capacity(count);
    let mut advances = Vec::with_capacity(count);
    // fNoGlyphIndex on a raster font: the characters' advances in its
    // bitmap face, as GetTextExtentExPointW gives them, unshaped (they
    // are Uniscribe's glyphs already, #798); on a scaled DC each one's
    // device advance scaled back on its own (#1289). The face as the DC
    // the cache was first used on realized it (#1376). The glyphs are
    // bytes, each placed as its character (`raster_placed_char`, #1442).
    let raster = if analysis.no_glyph_index() { cache_raster(ctx, memory, hdc, psc).map(|face| gdi::mixed::each_advance_in(ctx, &face, &glyphs.iter().map(|&g| raster_placed_char(&face.font, g)).collect::<Vec<u16>>())) } else { None };
    for (k, (&glyph, &attr)) in glyphs.iter().zip(&visattrs).enumerate() {
        if attr & ZERO_WIDTH != 0 {
            abcs.push(zero_width_abc(&font, glyph, analysis));
            advances.push(0);
            continue;
        }
        // A TrueType glyph's ABC is ScriptGetGlyphABCWidth's, whose sum
        // is not always the advance (#1413).
        let (abc, advance) = match &raster {
            Some(widths) => {
                let width = widths.get(k).copied().unwrap_or(0);
                ((0, width, 0), width)
            }
            None if analysis.no_glyph_index() => {
                let width = char_advance(ctx, hdc, &font, glyph);
                ((0, width, 0), width)
            }
            None => (glyph_abc(&font, glyph), glyph_advance(&font, glyph)),
        };
        abcs.push(abc);
        advances.push(advance);
    }
    let offsets = place_run(&font, &glyphs, &visattrs, analysis, [0; 4], [0; 4], shaping::default_gpos(analysis.script()), &mut advances);
    write_i32s(memory, advances_at, &advances);
    write_i32s(memory, offsets_at, &offsets.iter().flat_map(|&(du, dv)| [du, dv]).collect::<Vec<i32>>());
    if abc_at != 0 {
        write_i32s(memory, abc_at, &run_abc(&abcs, advances.iter().sum(), analysis.reversed()));
    }
    S_OK
}

/// The ABC a zero-width glyph (fZeroWidth, advance 0) gives `run_abc`
/// at an end of its run: a TrueType glyph's own, as
/// ScriptGetGlyphABCWidth gives it, as for any other glyph. On Windows
/// (usp1289.exe 1414, #1414) Arial -11's "a" ZWJ is 0 4 2, the ZWJ's
/// space glyph's C 2 although it advances 0; U+0301 alone -1 1 0; Hebrew
/// shin lamed qamats in visual order 0 16 -2, the qamats' C. A character
/// (fNoGlyphIndex) has none measured: none.
pub(super) fn zero_width_abc(font: &Font, glyph: u16, analysis: Analysis) -> (i32, i32, i32) {
    if analysis.no_glyph_index() {
        (0, 0, 0)
    } else {
        glyph_abc(font, glyph)
    }
}

/// ScriptPlace's and ScriptPlaceOpenType's ABC of a run from its glyphs'
/// ABC widths (as ScriptGetGlyphABCWidth gives them, zero-width glyphs
/// too) and the sum of its advances: A is
/// the logically first glyph's A and C the logically last glyph's C,
/// negative ones too, and B the rest of the sum. Nothing of the glyphs
/// between enters. The logically first glyph of a right-to-left run in
/// visual order (fRTL without fLogicalOrder) is the array's last. On
/// Windows all 2016 runs of usp1289.exe 1398 are this (#1398: Arial
/// -16's "Ab cd" 0 41 0, the advances 11 9 4 8 9, 'A' 0 11 0, 'd' with
/// no C; Hebrew "שלום" 0 20 1 in either order, the C of final mem, its
/// logically last letter, drawn leftmost), and all runs of
/// usp1289.exe 1414 of both calls, kern on, off or the default (#1414).
pub(super) fn run_abc(abcs: &[(i32, i32, i32)], total: i32, reversed: bool) -> [i32; 3] {
    let (Some(&first), Some(&last)) = (abcs.first(), abcs.last()) else { return [0, total, 0] };
    let (first, last) = if reversed { (last, first) } else { (first, last) };
    [first.0, total - first.0 - last.2, last.2]
}
