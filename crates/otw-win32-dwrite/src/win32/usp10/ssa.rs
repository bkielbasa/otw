//! ScriptStringAnalyse and ScriptStringOut: a whole line analysed, measured and drawn.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── ScriptStringAnalyse ──────────────────────────────────────────────────

/// SCRIPT_TABDEF: (tab stops, iScale, iTabOrigin).
fn read_tabdef(memory: &mut dyn GuestMemory, at: u64) -> (Vec<i32>, i32, i32) {
    if at == 0 {
        return (Vec::new(), 0, 0);
    }
    let ptr = u64::from(memory.ptr_size());
    let count = read_u32(memory, at) as i32;
    let scale = read_u32(memory, at + 4) as i32;
    let stops_at = read_ptr(memory, at + 8);
    let origin = read_u32(memory, at + 8 + ptr) as i32;
    let stops = if stops_at != 0 && count > 0 { read_i32s(memory, stops_at, count.min(256) as usize) } else { Vec::new() };
    (stops, scale, origin)
}

/// The items of a string whose `hidden` characters (SSA_HOTKEY's
/// prefixes) are not there: the items of the text without them, each
/// prefix in the item of the character after it. Windows draws
/// "s&alam" (seen, '&', lam, alef, meem) with SSA_HOTKEY, and DrawTextW
/// draws it, as salam with one more row of underline (run 50315332375,
/// DejaVu Sans): the letters join across the prefix.
pub fn itemize_hidden(text: &[u16], hidden: &[bool], controls: &Controls, classes: Option<&[u8]>) -> Vec<Item> {
    if !hidden.iter().any(|&h| h) {
        return itemize_classes(text, controls, classes);
    }
    let kept: Vec<usize> = (0..text.len()).filter(|&i| !hidden[i]).collect();
    let stripped: Vec<u16> = kept.iter().map(|&i| text[i]).collect();
    let stripped_classes: Option<Vec<u8>> = classes.map(|c| kept.iter().map(|&i| c.get(i).copied().unwrap_or(0)).collect());
    let mut items = itemize_classes(&stripped, controls, stripped_classes.as_deref());
    for item in &mut items {
        // The item's first character in the text, and the prefixes
        // right before it.
        let mut pos = kept.get(item.pos).copied().unwrap_or(text.len());
        while pos > 0 && hidden[pos - 1] {
            pos -= 1;
        }
        item.pos = pos;
    }
    items
}

/// SSA_HOTKEY's prefixes in `text`: which characters are a hidden '&'
/// (each '&' before another character; of "&&" the first), and the
/// character the first single '&' marks, as DrawText takes them.
pub fn hotkey_prefixes(text: &[u16]) -> (Vec<bool>, Option<usize>) {
    const AMP: u16 = b'&' as u16;
    let mut hidden = vec![false; text.len()];
    let mut hotkey = None;
    let mut i = 0;
    while i < text.len() {
        if text[i] == AMP && i + 1 < text.len() {
            hidden[i] = true;
            if text[i + 1] != AMP && hotkey.is_none() {
                hotkey = Some(i + 1);
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    (hidden, hotkey)
}

/// The caller's logical widths (ScriptStringAnalyse's piDx) on a run's
/// glyphs: each cluster as wide as its characters' widths together, the
/// difference on its first glyph.
pub fn apply_logical_widths(clusters_of: &[u16], advances: &mut [i32], reversed: bool, widths: &[i32]) {
    for (start, count, glyphs) in clusters(clusters_of, advances.len(), reversed) {
        if glyphs.is_empty() {
            continue;
        }
        let wanted: i32 = widths.iter().skip(start).take(count).sum();
        let now: i32 = advances[glyphs.clone()].iter().sum();
        let first = if reversed { glyphs.end - 1 } else { glyphs.start };
        advances[first] += wanted - now;
    }
}

/// The string analysis of `text` (shaped with SSA_GLYPHS on `hdc`), its
/// items by `controls`; `dx` the caller's logical widths (piDx), and
/// with SSA_FIT the width it is justified to.
#[allow(clippy::too_many_arguments)]
pub(super) fn analyse(ctx: &ApiContext, hdc: u32, text: Vec<u16>, flags: u32, controls: &Controls, tabs: &(Vec<i32>, i32, i32), dx: Option<&[i32]>, req_width: i32, classes: Option<&[u8]>) -> Result<StringAnalysis, u32> {
    let (hidden, hotkey) = if flags & SSA_HOTKEYONLY != 0 { hotkey_prefixes(&text) } else { (vec![false; text.len()], None) };
    let items = itemize_hidden(&text, &hidden, controls, classes);
    let mut analysis = StringAnalysis { hdc, flags, text, items, runs: Vec::new(), fonts: Vec::new(), visual: Vec::new(), size: (0, 0), invalid: false, hotkey: None, hidden: hidden.clone(), raster: None, outline: false };
    let levels: Vec<u8> = analysis.items.iter().map(|it| it.analysis.level()).collect();
    analysis.visual = layout(&levels).0;
    if flags & SSA_HOTKEY != 0 {
        analysis.hotkey = hotkey;
    }
    if flags & SSA_GLYPHS == 0 {
        return Ok(analysis);
    }
    let (base, lf) = dc_font(ctx, hdc).ok_or(E_INVALIDARG)?;
    let raster = !ttfont::is_truetype(ctx, hdc);
    // The text as it is shaped: fDigitSubstitute's digits the script's.
    // (A hidden prefix is not shaped at all, `shape_items`.)
    let shaping = substituted_text(&analysis.text, &analysis.items);
    // Each character's glyph: the DC's font's, or with fallback the
    // linked fonts', as TextOutW takes them.
    let mut glyph_at: HashMap<usize, LinkedGlyph> = HashMap::new();
    // A raster font's string with a complex script: shaped in TrueType
    // as TextOutW shapes it on that DC (`gdi::mixed`, #810).
    let fallback = if raster && crate::win32::lpk::needs_shaping(&shaping) { gdi::mixed::fallback_linked(ctx, hdc, &shaping) } else { None };
    if let Some(linked) = fallback {
        for (g, &start) in linked.glyphs.iter().zip(&linked.starts) {
            glyph_at.insert(start, *g);
        }
        analysis.fonts = linked.fonts;
        analysis.outline = true;
    } else if flags & (SSA_FALLBACK | SSA_LINK) != 0 && !raster {
        let linked = ttfont::link_with(ctx, &lf, &base, &shaping, false);
        for (g, &start) in linked.glyphs.iter().zip(&linked.starts) {
            glyph_at.insert(start, *g);
        }
        analysis.fonts = linked.fonts;
    } else {
        analysis.fonts = vec![base.clone()];
    }
    let measure = |codes: &[u32]| raster_advances(ctx, hdc, codes);
    let device = if analysis.outline { gdi::mixed::layout_on_dc(ctx, hdc, &[]).map(|(_, face)| face) } else { None };
    let shaper = if analysis.outline {
        Shaper { fonts: &analysis.fonts, glyph_at, raster: None, face_kept: Some(&measure as &dyn Fn(&[u32]) -> Vec<i32>), device: device.as_ref() }
    } else {
        Shaper { fonts: &analysis.fonts, glyph_at, raster: if raster { Some(&measure as &dyn Fn(&[u32]) -> Vec<i32>) } else { None }, face_kept: None, device: None }
    };
    let runs = shape_items(&shaper, &shaping, &analysis.items, flags, &hidden, tabs, dx);
    analysis.runs = runs;
    // ScriptString_pSize stays the string's own width under SSA_FIT
    // (measured, #829: "Fit this line" fitted to 40 more and to 10 less
    // has its size as without the flag; the logical widths, CPtoX and
    // the drawing are the fitted ones).
    let natural = analysis.width();
    // SSA_FIT: the string justified to the width asked for.
    if flags & SSA_FIT != 0 && req_width > 0 {
        // Over the whole string's glyphs from left to right (Windows,
        // run 50315332375: "shalom olam " 13 wider gives 1 to each
        // glyph but the space that ends the line, and one more to the
        // four rightmost of them, the first four letters).
        let order = analysis.visual.clone();
        let visattrs: Vec<u16> = order.iter().flat_map(|&k| analysis.runs[k].shaped.visattrs.iter().copied()).collect();
        let advances: Vec<i32> = order.iter().flat_map(|&k| analysis.runs[k].advances.iter().copied()).collect();
        // Arabic by kashidas as wide as the font's (Windows, #849, run
        // 50470916569, `sweep5`: 720 lines of DejaVu Sans and Tahoma
        // from 1 to 120 wider are ScriptJustify's with iMinKashida the
        // kashida glyph's advance, every one). A font with no kashida
        // glyph: none (not measured).
        let min_kashida = if raster { 0 } else { analysis.fonts.first().and_then(font_kashida).map_or(0, |k| k.1) };
        let fitted = justify(&visattrs, &advances, req_width - natural, min_kashida);
        let mut at = 0;
        for &k in &order {
            let n = analysis.runs[k].advances.len();
            analysis.runs[k].natural = analysis.runs[k].advances.clone();
            analysis.runs[k].advances.copy_from_slice(&fitted[at..at + n]);
            at += n;
        }
    }
    analysis.size = (natural, base.text_metrics().height);
    if raster {
        if let Some((_, face)) = gdi::mixed::layout_on_dc(ctx, hdc, &[]) {
            analysis.size.1 = face.cell().0;
            analysis.raster = Some(face.cell().1);
        }
    }
    Ok(analysis)
}

/// The text of items as it is shaped: an item's ASCII digits its
/// script's own with fDigitSubstitute (`substituted`).
fn substituted_text(text: &[u16], items: &[Item]) -> Vec<u16> {
    let mut shaping = text.to_vec();
    for (k, item) in items.iter().enumerate() {
        let end = items.get(k + 1).map_or(shaping.len(), |it| it.pos);
        for unit in &mut shaping[item.pos..end] {
            *unit = substituted(u32::from(*unit), item.analysis) as u16;
        }
    }
    shaping
}

/// What shapes a string's items: its fonts (the DC's first, then those
/// linked to it), each character's glyph by its first code unit (none:
/// the DC's font's own), and on a DC with a raster font the advances of
/// glyphs that are its characters.
struct Shaper<'a> {
    fonts: &'a [Font],
    glyph_at: HashMap<usize, LinkedGlyph>,
    raster: Option<&'a dyn Fn(&[u32]) -> Vec<i32>>,
    /// A raster font's string shaped in TrueType (#810): the advances of
    /// characters in the bitmap face, which keeps a glyph that is a
    /// character of its own (`gdi::mixed::kept_byte`).
    face_kept: Option<&'a dyn Fn(&[u32]) -> Vec<i32>>,
    /// That string's device face: its TrueType glyphs are shaped at the
    /// device size, their advances and GOFFSETs scaled back to logical
    /// units as the kept characters' are (#1289).
    device: Option<&'a gdi::DeviceFont>,
}

/// A left-to-right run's advances kerned by `kerning` (Windows' measured
/// pairs, `ttfont::Font::measured_kerning`): each glyph of font `font`
/// by its pair with the next, both visible and not zero-width. On Windows
/// (#1420, scripts/windows-oracle/width1377.c `pairs` and `dt`) DrawTextW
/// of a line in Segoe UI or Arial is GetTextExtentPoint32W's width with
/// each adjacent pair's amount, as two characters alone measure it.
fn kern_measured(kerning: &dyn Fn(u16, u16) -> i32, font: usize, glyphs: &[LinkedGlyph], visattrs: &[u16], advances: &mut [i32]) {
    let shown = |g: usize| glyphs[g].font == font && glyphs[g].visible && visattrs.get(g).is_some_and(|&a| a & ZERO_WIDTH == 0);
    for g in 1..glyphs.len().min(advances.len()) {
        if shown(g - 1) && shown(g) {
            advances[g - 1] += kerning(glyphs[g - 1].glyph, glyphs[g].glyph);
        }
    }
}

/// Each item of a string shaped and placed, as ScriptStringAnalyse(SSA_GLYPHS)
/// does it (and GDI's text of complex scripts, `lpk`): a glyph per
/// character, the script's OpenType features in the run's font, GPOS;
/// `hidden` code units (SSA_HOTKEYONLY's prefixes) not shaped at all
/// and each in the cluster of the character after it, SSA_TAB's tabs to
/// their stops, the caller's widths (piDx).
///
/// Measured on Windows (#853, run 50334625634, DejaVu Sans): "F&ile"
/// with SSA_HOTKEY is as wide as "File" (39: F kerned to i across the
/// prefix, 12 for 14), "T&o" 25 as "To"; "o&ffice" and "of&fice" keep
/// the ffi ligature, "lam &alef" lam-alef.
fn shape_items(shaper: &Shaper, text: &[u16], items: &[Item], flags: u32, hidden: &[bool], tabs: &(Vec<i32>, i32, i32), dx: Option<&[i32]>) -> Vec<RunGlyphs> {
    let mut runs: Vec<RunGlyphs> = Vec::with_capacity(items.len());
    let base = &shaper.fonts[0];
    let blank = base.glyph(0x20);
    let average = base.text_metrics().average_width;
    for (k, item) in items.iter().enumerate() {
        let end = items.get(k + 1).map_or(text.len(), |it| it.pos);
        // The characters shaped: the item's but its hidden prefixes.
        let kept: Vec<usize> = (item.pos..end).filter(|&i| !hidden.get(i).copied().unwrap_or(false)).collect();
        let piece: Vec<u16> = kept.iter().map(|&i| text[i]).collect();
        let piece = &piece[..];
        let mut codes: Vec<u32> = Vec::new();
        let composed = |font: usize, code: u32| shaper.fonts.get(font).map_or(0, |f| f.glyph(code));
        let compose: Option<&dyn Fn(usize, u32) -> u16> = if shaper.raster.is_some() { None } else { Some(&composed) };
        let circles = shaper.raster.is_none() && !item.analysis.no_glyph_index() && shapes_circles(item.analysis.script(), tables(base).gsub, tables(base).gpos);
        let logical = shape_logical_how(piece, item.analysis, blank, compose, circles, |at, code| {
            if shaper.raster.is_some() {
                codes.push(code);
                return LinkedGlyph { font: 0, glyph: (codes.len() - 1) as u16, visible: true };
            }
            if code == DOTTED_CIRCLE && piece[at] != 0x25CC {
                // The circle under a mark that has no letter.
                return LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true };
            }
            match shaper.glyph_at.get(&kept[at]) {
                // A mirrored bracket of a right-to-left run: the font's.
                Some(g) if g.font == 0 && item.analysis.rtl() => LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true },
                Some(g) => *g,
                None => LinkedGlyph { font: 0, glyph: base.glyph(code), visible: true },
            }
        });
        // OpenType in the run's font (not on a raster font's DC, whose
        // glyphs are its characters).
        let opentype = if shaper.raster.is_some() { None } else { shape_linked(shaper.fonts, piece, item.analysis, &logical) };
        let (mut shaped, glyphs, font_k) = match opentype {
            Some((run, glyphs, k)) => (finish(run, item.analysis), glyphs, k),
            None => (finish(logical.unclassed(), item.analysis), Vec::new(), 0),
        };
        // The raster glyphs' characters, in the glyphs' order (a blank
        // glyph: none).
        let codes: Vec<u32> = if shaper.raster.is_some() { shaped.glyphs.iter().zip(&shaped.visattrs).map(|(g, &attr)| if attr & ZERO_WIDTH != 0 || !g.visible { 0 } else { codes[usize::from(g.glyph)] }).collect() } else { Vec::new() };
        let mut codes = codes;
        // Characters as shaped: SSA_DZWG (or the state's fDisplayZWG)
        // shows the zero-width ones.
        let show_zero = flags & SSA_DZWG != 0 || item.analysis.display_zwg();
        for (i, &unit) in piece.iter().enumerate() {
            let glyph = usize::from(shaped.clusters[i]);
            if glyph >= shaped.glyphs.len() {
                continue;
            }
            if show_zero && shaped.visattrs[glyph] & ZERO_WIDTH != 0 && !shaped.glyphs[glyph].visible && unit != 0x09 {
                shaped.visattrs[glyph] &= !ZERO_WIDTH;
                if shaper.raster.is_some() {
                    codes[glyph] = u32::from(unit);
                    shaped.glyphs[glyph].visible = true;
                } else {
                    shaped.glyphs[glyph] = LinkedGlyph { font: 0, glyph: base.glyph(u32::from(unit)), visible: true };
                }
            }
        }
        let mut advances: Vec<i32> = match shaper.raster {
            Some(measure) => measure(&codes),
            None => shaped.glyphs.iter().zip(&shaped.visattrs).map(|(g, &attr)| if attr & ZERO_WIDTH != 0 || !g.visible { 0 } else { shaper.fonts[g.font].advance(g.glyph) }).collect(),
        };
        // A font standing in for Segoe UI, Tahoma or Arial kerns as
        // Windows' face does, not by its own `kern` (#1420).
        let measured = shaper.fonts.get(font_k).filter(|_| shaper.raster.is_none()).and_then(|f| f.measured_kerning());
        // GPOS: kerning and marks on their bases.
        let mut offsets = if !glyphs.is_empty() && glyphs.len() == advances.len() {
            let font = &shaper.fonts[font_k];
            let features: Vec<[u8; 4]> = shaping::default_gpos(item.analysis.script()).iter().copied().filter(|t| measured.is_none() || t != b"kern").collect();
            let positions = shaping::position(tables(font), shaping::script_tag(item.analysis.script()), [0; 4], &features, &glyphs);
            shaping::placements(&positions, &glyphs, item.analysis.reversed(), &mut advances, font_scale(font))
        } else {
            vec![(0, 0); advances.len()]
        };
        if let Some(measured) = measured.filter(|_| !item.analysis.reversed()) {
            kern_measured(&|a, b| measured.kerning(a, b), font_k, &shaped.glyphs, &shaped.visattrs, &mut advances);
        }
        // On a raster font's DC the bitmap face keeps what TextOutW keeps
        // of a shaped line: a cluster of one character it has, still that
        // character's glyph and not moved, at the face's advance.
        if let Some(measure) = shaper.face_kept {
            codes = vec![0; shaped.glyphs.len()];
            for (start, count, range) in clusters(&shaped.clusters, shaped.glyphs.len(), item.analysis.reversed()) {
                let g = range.start;
                let (Some(&glyph), Some(&unit)) = (shaped.glyphs.get(g), piece.get(start)) else { continue };
                let own = shaper.glyph_at.get(&kept[start]).is_some_and(|l| l.font == glyph.font && l.glyph == glyph.glyph);
                let code = u32::from(unit);
                if glyph.visible && shaped.visattrs[g] & ZERO_WIDTH == 0 && gdi::mixed::kept_byte(code, count == 1 && range.len() == 1, own, offsets[g]).is_some() {
                    codes[g] = code;
                }
            }
            let kept = measure(&codes);
            for (g, &code) in codes.iter().enumerate() {
                if code != 0 {
                    advances[g] = kept[g];
                } else if let Some(device) = shaper.device {
                    advances[g] = device.logical_x(advances[g]);
                }
            }
            if let Some(device) = shaper.device {
                for offset in &mut offsets {
                    *offset = (device.logical_x(offset.0), device.logical_y(offset.1));
                }
            }
        }
        // SSA_TAB: a tab to the next tab stop.
        if flags & SSA_TAB != 0 {
            let x: i32 = runs.iter().flat_map(|r: &RunGlyphs| r.advances.iter()).sum();
            for (i, &unit) in piece.iter().enumerate() {
                if unit == 0x09 {
                    let glyph = usize::from(shaped.clusters[i]);
                    let before: i32 = x + advances[..glyph].iter().sum::<i32>();
                    advances[glyph] = tab_width(&tabs.0, tabs.1, tabs.2, average, before);
                }
            }
        }
        // Every character of the item in a cluster: a hidden prefix in
        // the one of the character after it.
        if kept.len() != end - item.pos {
            let mut all = vec![0u16; end - item.pos];
            let mut next = shaped.clusters.last().copied().unwrap_or(0);
            let mut at = kept.len();
            for i in (item.pos..end).rev() {
                if at > 0 && kept[at - 1] == i {
                    at -= 1;
                    next = shaped.clusters[at];
                }
                all[i - item.pos] = next;
            }
            shaped.clusters = all;
        }
        // piDx: the caller's widths.
        if let Some(dx) = dx {
            apply_logical_widths(&shaped.clusters, &mut advances, item.analysis.reversed(), &dx[item.pos.min(dx.len())..end.min(dx.len())]);
        }
        runs.push(RunGlyphs { shaped, advances, offsets, codes, natural: Vec::new() });
    }
    runs
}

/// A line of GDI's text with a complex script (`lpk`: ExtTextOutW,
/// TextOutW, DrawTextW and the text extents), linked to its fonts, shaped
/// as Windows' language pack shapes it: ScriptStringAnalyse(SSA_GLYPHS |
/// SSA_FALLBACK) with the bidi algorithm run at the paragraph's level
/// (`rtl`: right to left), its items in visual order. `dx`: ExtTextOut's
/// lpDx, each character's width (piDx).
pub fn shape_gdi_line(linked: &ttfont::Linked, units: &[u16], rtl: bool, dx: Option<&[i32]>) -> Option<crate::win32::lpk::Line> {
    shape_gdi_line_with(linked, units, &crate::win32::lpk::Shaping { rtl, dx, ..Default::default() })
}

/// `shape_gdi_line` as `how` says (#819): GetCharacterPlacement's preset
/// classes as pbInClass, its flags as SCRIPT_CONTROL and SCRIPT_STATE
/// bits (fNeutralOverride, fNumericOverride, fInhibitSymSwap,
/// fDigitSubstitute, fDisplayZWG).
pub fn shape_gdi_line_with(linked: &ttfont::Linked, units: &[u16], how: &crate::win32::lpk::Shaping) -> Option<crate::win32::lpk::Line> {
    let (rtl, dx) = (how.rtl, how.dx);
    if linked.fonts.is_empty() || units.is_empty() {
        return None;
    }
    let controls = Controls { control: Some(how.control), state: Some((how.state & !0x1F) | u16::from(rtl)) };
    // DrawText's prefixes: hidden, as SSA_HOTKEY's.
    let hidden: Vec<bool> = match how.hidden {
        Some(hidden) => hidden.iter().copied().chain(core::iter::repeat(false)).take(units.len()).collect(),
        None => vec![false; units.len()],
    };
    let items = itemize_hidden(units, &hidden, &controls, how.classes);
    let text = substituted_text(units, &items);
    let glyph_at: HashMap<usize, LinkedGlyph> = linked.starts.iter().zip(&linked.glyphs).map(|(&start, &g)| (start, g)).collect();
    let shaper = Shaper { fonts: &linked.fonts, glyph_at, raster: None, face_kept: None, device: None };
    let flags = SSA_GLYPHS | SSA_FALLBACK;
    let runs = shape_items(&shaper, &text, &items, flags, &hidden, &(Vec::new(), 0, 0), dx);
    let levels: Vec<u8> = items.iter().map(|it| it.analysis.level()).collect();
    let visual = layout(&levels).0;
    let analysis = StringAnalysis { hdc: 0, flags, text: units.to_vec(), items, runs, fonts: Vec::new(), visual, size: (0, 0), invalid: false, hotkey: None, hidden, raster: None, outline: false };
    let (glyphs, advances, offsets, owners, _) = visual_glyphs(&analysis);
    let widths = (0..analysis.items.len()).flat_map(|k| analysis.item_widths(k)).collect();
    let edges = analysis.edges();
    let mut levels = vec![u8::from(rtl); units.len()];
    for (k, item) in analysis.items.iter().enumerate() {
        let end = analysis.item_end(k);
        levels[item.pos..end].fill(item.analysis.level());
    }
    let classes = units.iter().map(|&u| gcp_class_of(u32::from(u))).collect();
    // Each glyph's uJustification as ScriptShape gives it (Arabic's a
    // space SCRIPT_JUSTIFY_ARABIC_BLANK and its letters' kashida
    // classes), and which are diacritics.
    let attrs = || analysis.visual.iter().flat_map(|&k| analysis.runs[k].shaped.visattrs.iter().copied());
    let kinds = attrs().map(|a| (a & 0xF) as u8).collect();
    let diacritics = attrs().map(|a| a & DIACRITIC != 0).collect();
    Some(crate::win32::lpk::Line { fonts: linked.fonts.clone(), glyphs, advances, offsets, owners, widths, edges, levels, classes, rises: Vec::new(), kinds, diacritics })
}

/// GetCharacterPlacement's class of a character (lpClass, GCPCLASS_*) by
/// its bidi class: left to right letters GCPCLASS_LATIN, Hebrew and
/// Arabic letters GCPCLASS_HEBREW (GCPCLASS_ARABIC is the same value),
/// European digits GCPCLASS_LATINNUMBER, Arabic ones
/// GCPCLASS_LOCALNUMBER, the rest GCPCLASS_NEUTRAL; the inverse of the
/// classes pbInClass reads (`bidi::gcp_class`).
pub fn gcp_class_of(code: u32) -> u8 {
    use crate::win32::lpk::{GCPCLASS_HEBREW, GCPCLASS_LATIN, GCPCLASS_LATINNUMBER, GCPCLASS_LOCALNUMBER, GCPCLASS_NEUTRAL};
    match bidi::class(code, false) {
        bidi::Class::L => GCPCLASS_LATIN,
        bidi::Class::R | bidi::Class::AL => GCPCLASS_HEBREW,
        bidi::Class::EN => GCPCLASS_LATINNUMBER,
        bidi::Class::AN => GCPCLASS_LOCALNUMBER,
        _ => GCPCLASS_NEUTRAL,
    }
}

/// Each raster glyph's advance, its character's in the DC's bitmap face
/// as TextOutW measures it (0: no character, none).
fn raster_advances(ctx: &ApiContext, hdc: u32, codes: &[u32]) -> Vec<i32> {
    let shown: Vec<u32> = codes.iter().copied().filter(|&c| c != 0).collect();
    let units: Vec<u16> = shown.iter().flat_map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}').encode_utf16(&mut [0; 2]).to_vec()).collect();
    // The glyphs as they are: Uniscribe's order, unshaped.
    let mixed = gdi::mixed::layout_on_dc_as(ctx, hdc, &units, false).map(|(m, _)| m.advances).unwrap_or_default();
    let mut next = mixed.into_iter();
    codes.iter().map(|&c| if c == 0 { 0 } else { next.next().unwrap_or(0) }).collect()
}

/// The character count of `text` that fits in `width` (SSA_CLIP).
fn fitting(analysis: &StringAnalysis, width: i32) -> usize {
    let mut used = 0;
    let mut count = 0;
    for k in 0..analysis.items.len() {
        for w in analysis.item_widths(k) {
            if used + w > width {
                return count;
            }
            used += w;
            count += 1;
        }
    }
    count
}

#[allow(clippy::too_many_arguments)]
pub(super) fn string_analyse(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, string, length, charset, flags, req_width) = (a[0] as u32, a[1], a[2] as u32 as i32, a[4] as u32 as i32, a[5] as u32, a[6] as u32 as i32);
    let (state, tabdef, out) = (a[8], a[10], a[12]);
    if length < 1 || string == 0 || out == 0 {
        return E_INVALIDARG;
    }
    if flags & SSA_GLYPHS != 0 && hdc == 0 {
        return E_PENDING;
    }
    let mut text = if charset == -1 {
        read_u16s(memory, string, length as usize)
    } else {
        unicode::ansi_to_wide(&read(memory, string, length as usize))
    };
    if flags & SSA_PASSWORD != 0 {
        let first = text[0];
        text.iter_mut().for_each(|u| *u = first);
    }
    // The items by the caller's SCRIPT_CONTROL and SCRIPT_STATE (none:
    // all 0); the state's uBidiLevel is not the paragraph's, SSA_RTL is.
    let given = read_controls(memory, a[7], state);
    let dc_mirrored = hdc != 0 && ctx.shared.borrow().gdi.dcs.get(&hdc).is_some_and(|dc| dc.attrs.mirrored());
    let level = paragraph_level(flags, dc_mirrored);
    let controls = Controls { control: Some(given.control.unwrap_or(0)), state: Some((given.state.unwrap_or(0) & !0x1F) | level) };
    let tabs = read_tabdef(memory, tabdef);
    let dx = (a[9] != 0).then(|| read_i32s(memory, a[9], text.len()));
    // pbInClass: GetCharacterPlacement's class of each character, the
    // bidi classes the items are made by (#799).
    // (Its bounds, GCPCLASS_PREBOUNDRTL and the like in the first
    // class's high bits, are GetCharacterPlacement's alone: Windows'
    // edges of "! shin lamed" with GCPCLASS_PREBOUNDRTL are those with no
    // classes, #829, run 50315332375.)
    let classes = (a[11] != 0).then(|| read(memory, a[11], text.len()).iter().map(|&c| c & 0x0F).collect::<Vec<u8>>());
    let mut analysis = match analyse(ctx, hdc, text.clone(), flags, &controls, &tabs, dx.as_deref(), req_width, classes.as_deref()) {
        Ok(analysis) => analysis,
        Err(hr) => return hr,
    };
    if flags & SSA_CLIP != 0 && flags & SSA_GLYPHS != 0 && req_width > 0 {
        let fits = fitting(&analysis, req_width);
        if fits < text.len() {
            text.truncate(fits.max(1));
            analysis = match analyse(ctx, hdc, text, flags, &controls, &tabs, dx.as_deref(), req_width, classes.as_deref()) {
                Ok(analysis) => analysis,
                Err(hr) => return hr,
            };
        }
    }
    // Its block: SIZE, the character count out, the SCRIPT_LOGATTRs.
    let n = analysis.text.len();
    let block = alloc(ctx, 16 + n as u32);
    if block == 0 {
        return E_OUTOFMEMORY;
    }
    write_i32s(memory, u64::from(block), &[analysis.size.0, analysis.size.1, n as i32, 0]);
    if flags & SSA_BREAK != 0 {
        let mut attrs = vec![0u8; n];
        for k in 0..analysis.items.len() {
            let (start, end) = (analysis.items[k].pos, analysis.item_end(k));
            attrs[start..end].copy_from_slice(&script_break_for(&analysis.text[start..end], analysis.items[k].analysis));
        }
        write(memory, u64::from(block) + 16, &attrs);
    }
    ctx.shared.borrow_mut().ext.get_mut::<State>().strings.insert(block, analysis);
    write_ptr(memory, out, u64::from(block));
    S_OK
}

/// Something done with the string analysis `ssa`, if it is one.
pub(super) fn with_string<R>(ctx: &ApiContext, ssa: u64, f: impl FnOnce(&mut StringAnalysis) -> R) -> Option<R> {
    let mut shared = ctx.shared.borrow_mut();
    shared.ext.get_mut::<State>().strings.get_mut(&(ssa as u32)).map(f)
}

/// For a string fitted with SSA_FIT whose font has a kashida glyph: the
/// glyph, its advance, and over the glyphs in visual order their
/// advances before the fit and which may have kashidas before them (the
/// glyphs of Arabic items that are no blanks).
fn kashida_plan(analysis: &StringAnalysis) -> Option<(LinkedGlyph, i32, Vec<i32>, Vec<bool>)> {
    let (glyph, width) = font_kashida(analysis.fonts.first()?)?;
    let (mut natural, mut takes) = (Vec::new(), Vec::new());
    let mut fitted = false;
    for &item in &analysis.visual {
        let run = &analysis.runs[item];
        let arabic = analysis.items[item].analysis.script() == script::ARABIC;
        fitted |= !run.natural.is_empty();
        natural.extend(if run.natural.is_empty() { run.advances.iter().copied() } else { run.natural.iter().copied() });
        takes.extend(run.shaped.visattrs.iter().zip(&run.shaped.glyphs).map(|(&a, g)| arabic && g.font == 0 && a & 0xF != JUSTIFY_ARABIC_BLANK && a & 0xF != JUSTIFY_BLANK));
    }
    fitted.then_some((LinkedGlyph { font: 0, glyph, visible: true }, width, natural, takes))
}

/// A string analysis' glyphs in visual order: glyphs, advances,
/// GOFFSETs, owning characters and raster characters.
type VisualGlyphs = (Vec<LinkedGlyph>, Vec<i32>, Vec<(i32, i32)>, Vec<usize>, Vec<u32>);

/// The glyphs of a string analysis in visual order, with their advances,
/// GOFFSETs, the character each is of, and (on a raster font's DC) each
/// one's character.
fn visual_glyphs(analysis: &StringAnalysis) -> VisualGlyphs {
    let (mut glyphs, mut advances, mut offsets, mut owners, mut codes) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for &item in &analysis.visual {
        let run = &analysis.runs[item];
        let reversed = analysis.items[item].analysis.reversed();
        let mut owner = vec![analysis.items[item].pos; run.shaped.glyphs.len()];
        for (start, _, range) in clusters(&run.shaped.clusters, run.shaped.glyphs.len(), reversed) {
            for g in range {
                owner[g] = analysis.items[item].pos + start;
            }
        }
        // (A blank is a glyph that is not `visible`; a mark's fZeroWidth
        // leaves it drawn.)
        glyphs.extend(run.shaped.glyphs.iter().copied());
        advances.extend_from_slice(&run.advances);
        offsets.extend_from_slice(&run.offsets);
        owners.extend(owner);
        codes.extend(run.codes.iter().copied().chain(core::iter::repeat(0)).take(run.shaped.glyphs.len()));
    }
    (glyphs, advances, offsets, owners, codes)
}

/// Glyphs of `fonts` drawn on the DC at (x, y) with these advances, as
/// ExtTextOutW(ETO_GLYPH_INDEX | ETO_PDY) draws them.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, fonts: &[Font], glyphs: &[LinkedGlyph], dx: &[i32]) -> bool {
    let Some((_, attrs)) = ttfont::dc_font(ctx, hdc) else { return false };
    let run = ttfont::layout_linked(fonts, &attrs, x, y, glyphs, Some(dx), true);
    ttfont::draw_run(ctx, memory, hdc, options & (ETO_OPAQUE | ETO_CLIPPED), rect, &run) != 0
}

/// ExtTextOutW's ETO_PDY pairs for glyphs with advances and GOFFSETs:
/// GDI's (`lpk`), which draws shaped lines as ScriptStringOut does.
pub use crate::win32::lpk::offset_dx;

/// Placed glyphs drawn from (x, y): their advances and GOFFSETs.
#[allow(clippy::too_many_arguments)]
fn draw_placed(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, fonts: &[Font], glyphs: &[LinkedGlyph], advances: &[i32], offsets: &[(i32, i32)]) -> bool {
    let ((sx, sy), dx) = offset_dx(advances, offsets, 1);
    draw(ctx, memory, hdc, x + sx, y + sy, options, rect, fonts, glyphs, &dx)
}

/// A raster font's glyphs drawn as ExtTextOutW draws the characters in
/// the DC's bitmap face, each at its advance: what TextOutW draws. A
/// glyph's character (`codes`, 0 none) is the face's (or, when it lacks
/// it, TrueType's as TextOutW takes it); with `outline` (#810) a glyph
/// with none is one of `fonts` (the face's TrueType fallback), moved by
/// its GOFFSET. With `placed` (the DC's attributes) each glyph is at its
/// logical place from x taken to the device, halves up, as ExtTextOutW's
/// lpDx puts it (an item that starts between pixels, #1393).
#[allow(clippy::too_many_arguments)]
fn draw_raster(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect: Option<gfx::Rect>, laid: &RasterLine<'_>, placed: Option<&gdi::DcAttrs>) -> bool {
    let Some((mixed, raster)) = raster_mixed(ctx, hdc, laid) else { return false };
    // The advances are logical (`raster_advances`); the glyphs are drawn
    // on the device, each at its logical place there, as TextOutW draws
    // them (#1289).
    let steps = match placed {
        Some(attrs) => {
            let mut place = x;
            let mut before = attrs.lp_to_dp_ltr(x, y).0;
            laid.advances
                .iter()
                .map(|&a| {
                    place += a;
                    let at = attrs.lp_to_dp_ltr(place, y).0;
                    let step = at - before;
                    before = at;
                    step
                })
                .collect()
        }
        None => raster.device_advances(laid.advances),
    };
    gdi::mixed::draw_laid(ctx, memory, hdc, x, y, options & (ETO_OPAQUE | ETO_CLIPPED), rect, &mixed, raster.face, &steps, true) != 0
}

/// Where GDI leaves TA_UPDATECP's current position along the page after
/// text from logical 0 to logical `end` on a DC whose mapping scales x
/// (measured: usp1289.c 1393b and 1393c, #1393): the end taken to the
/// device and floored to its pixel, then back to logical units through
/// the inverse of the mapping's scale held as a binary fraction of 32
/// significant bits, rounded to the nearest (so, at a viewport origin of
/// 400, 49 units at 3/2 end at 48, 34 at 4/3 at 34 and 4 at 4/7 at 4).
/// The viewport and window origins take part: the origin's own place
/// is taken back the same way and rounded before it is subtracted.
/// None where the mapping does not scale x or GDI's answer is not
/// known (a world transform, a mirrored DC, a flipping or MM_TEXT
/// mapping).
pub(super) fn updated_cp_x(attrs: &gdi::DcAttrs, end: i32) -> Option<i32> {
    let (w, v) = (i128::from(attrs.window_ext.0), i128::from(attrs.viewport_ext.0));
    if attrs.map_mode == 1 || attrs.world != gdi::IDENTITY || attrs.mirrored() || w <= 0 || v <= 0 || w == v {
        return None;
    }
    let (vo, wo) = (i128::from(attrs.viewport_org.0), i128::from(attrs.window_org.0));
    // v / w as m / 2^k with m of 32 bits, rounded to the nearest.
    let bits = |n: i128| 128 - n.leading_zeros() as i32;
    let mut e = bits(v) - bits(w);
    let below = if e >= 0 { v < w << e } else { v << -e < w };
    if below {
        e -= 1;
    }
    let k = 31 - e;
    if !(0..=90).contains(&k) {
        return None;
    }
    let m = ((v << k) * 2 + w).div_euclid(2 * w);
    // The end's device pixel, and the nearest of its and the origin's
    // places back: (d * 2^k + t * m) / m.
    let device = vo + ((i128::from(end) - wo) * v).div_euclid(w);
    let nearest = |num: i128| (2 * num + m).div_euclid(2 * m);
    let t = nearest(wo * m - (vo << k));
    i32::try_from(nearest((device << k) + t * m)).ok()
}

/// Where ScriptStringOut draws each item of a raster font's line drawn
/// from x on a scaled DC (`lengths`: the items' glyphs in visual order),
/// or None where the DC does not scale x (or GDI's answer there is not
/// known: [`updated_cp_x`]). Uniscribe asks GDI
/// where TA_UPDATECP's position ends after the whole line drawn from 0
/// ([`updated_cp_x`]) and spreads what GDI lost or gained over the line:
/// an item is at x plus its logical place times that end over the
/// line's width, halves up. At 3/2 "Hello, World" (49 units, ending at
/// 48) draws "World" from 24, not 25 (measured: usp1289.c 1393, its
/// NtGdiExtTextOutW calls, all 65 cases fresh and with the cache warm;
/// #1393).
pub(super) fn raster_item_starts(attrs: &gdi::DcAttrs, x: i32, advances: &[i32], lengths: &[usize]) -> Option<Vec<i32>> {
    let total: i64 = advances.iter().map(|&a| i64::from(a)).sum();
    if total <= 0 {
        return None;
    }
    let end = i64::from(updated_cp_x(attrs, i32::try_from(total).ok()?)?);
    let mut starts = Vec::with_capacity(lengths.len());
    let mut before = 0i64;
    let mut from = 0;
    for &n in lengths {
        starts.push(x + i32::try_from((2 * before * end + total).div_euclid(2 * total)).ok()?);
        before += advances[from..(from + n).min(advances.len())].iter().map(|&a| i64::from(a)).sum::<i64>();
        from += n;
    }
    Some(starts)
}

/// A raster font's glyphs as `draw_raster` draws them.
pub struct RasterLine<'a> {
    pub fonts: &'a [Font],
    pub outline: bool,
    pub glyphs: &'a [LinkedGlyph],
    pub codes: &'a [u32],
    pub advances: &'a [i32],
    pub offsets: &'a [(i32, i32)],
}

/// A raster font's glyphs as pieces of a line in the DC's bitmap face
/// (`gdi::mixed`): each character as ExtTextOutW(ETO_IGNORELANGUAGE)
/// lays it out, each TrueType glyph (`outline`) of the fonts after
/// those, a blank glyph nothing; its GOFFSETs on the device. And the
/// DC's device font.
pub fn raster_mixed(ctx: &ApiContext, hdc: u32, laid: &RasterLine<'_>) -> Option<(gdi::mixed::Mixed, gdi::DeviceFont)> {
    use gdi::mixed::Piece;
    let shown: Vec<u32> = laid.codes.iter().copied().filter(|&c| c != 0).collect();
    let units: Vec<u16> = shown.iter().flat_map(|&c| char::from_u32(c).unwrap_or('\u{FFFD}').encode_utf16(&mut [0; 2]).to_vec()).collect();
    let (chars, raster) = gdi::mixed::layout_on_dc_as(ctx, hdc, &units, false)?;
    let mut fonts = chars.fonts.clone();
    let first = fonts.len();
    if laid.outline {
        fonts.extend(laid.fonts.iter().cloned());
    }
    let mut next = chars.pieces.into_iter();
    let pieces: Vec<Piece> = laid
        .glyphs
        .iter()
        .zip(laid.codes)
        .map(|(g, &code)| match code {
            0 if laid.outline && g.visible => Piece::Outline { font: first + g.font, glyph: g.glyph },
            0 => Piece::Nothing,
            _ => next.next().unwrap_or(Piece::Nothing),
        })
        .collect();
    let n = pieces.len();
    // (GOFFSETs are logical; the pieces are drawn on the device.)
    let device = |v: i32, scale: f64| gdi::half_up(f64::from(v) * scale);
    let offsets = if laid.outline { laid.offsets.iter().map(|&(du, dv)| (device(du, raster.across), device(dv, raster.up))).collect() } else { vec![(0, 0); n] };
    Some((gdi::mixed::Mixed { fonts, pieces, starts: (0..n).collect(), advances: laid.advances.to_vec(), units: n, shaped: Some((offsets, Vec::new())), rises: Vec::new() }, raster))
}

/// The code units and lpDx a raster run is drawn with: each glyph's
/// character (a blank one a space) at its advance.
pub fn raster_units(codes: &[u32], advances: &[i32]) -> (Vec<u16>, Vec<i32>) {
    let (mut units, mut dx) = (Vec::new(), Vec::new());
    for (&code, &advance) in codes.iter().zip(advances) {
        let c = if code == 0 { ' ' } else { char::from_u32(code).unwrap_or('\u{FFFD}') };
        let mut buf = [0u16; 2];
        let encoded = c.encode_utf16(&mut buf);
        for (k, &u) in encoded.iter().enumerate() {
            units.push(u);
            dx.push(if k == 0 { advance } else { 0 });
        }
    }
    (units, dx)
}

pub(super) fn read_rect(memory: &mut dyn GuestMemory, at: u64) -> Option<gfx::Rect> {
    if at == 0 {
        return None;
    }
    let v = read_i32s(memory, at, 4);
    Some(gfx::Rect::new(v[0], v[1], v[2], v[3]))
}

/// A string analysis' items as SSA_METAFILE writes them: from the left,
/// each item's characters in visual order (a right-to-left item's
/// reversed; a hidden hotkey prefix left out), each at its logical width.
pub type TextRuns = Vec<(Vec<u16>, Vec<i32>)>;

pub(super) fn metafile_runs(s: &mut StringAnalysis) -> TextRuns {
    let hidden = s.hidden.clone();
    s.visual
        .iter()
        .map(|&item| {
            let start = s.items[item].pos;
            let widths = s.drawn_widths(item);
            let mut chars: Vec<(u16, i32)> = (0..widths.len()).filter(|&i| !hidden[start + i]).map(|i| (s.text[start + i], widths[i])).collect();
            if s.items[item].analysis.reversed() {
                chars.reverse();
            }
            chars.into_iter().unzip()
        })
        .collect()
}

/// ScriptCPtoX's and ScriptXtoCP's caret units: a cluster with a
/// diacritic glyph is the one with a combining mark (the calls have no
/// text).
pub(super) fn api_caret_units(clusters: &[u16], visattrs: &[u16], advances: &[i32], analysis: Analysis) -> Vec<CaretUnit> {
    caret_units(clusters, advances, analysis.reversed(), |_, _, glyphs| whole_cluster(analysis.script(), visattrs.get(glyphs).is_some_and(|v| v.iter().any(|&a| a & DIACRITIC != 0))))
}

/// ExtTextOutW(ETO_IGNORELANGUAGE) of each run from `x`, one call per
/// run as SSA_METAFILE writes the items (#799), the DC's horizontal
/// alignment already applied.
#[allow(clippy::too_many_arguments)]
fn write_runs(ctx: &ApiContext, memory: &mut dyn GuestMemory, hdc: u32, x: i32, y: i32, options: u32, rect_at: u64, attrs: &gdi::DcAttrs, runs: &TextRuns) -> bool {
    const ETO_IGNORELANGUAGE: u32 = 0x1000;
    let align = attrs.text_align;
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_align = align & 24;
    }
    let total: i32 = runs.iter().map(|(_, widths)| widths.iter().sum::<i32>()).sum();
    let mut offset = 0;
    let mut ok = true;
    for (chars, widths) in runs {
        if chars.is_empty() {
            continue;
        }
        let size = (chars.len() * 2 + widths.len() * 4) as u32;
        let block = alloc(ctx, size);
        if block == 0 {
            ok = false;
            break;
        }
        write_u16s(memory, u64::from(block), chars);
        let dx_at = block + chars.len() as u32 * 2;
        write_i32s(memory, u64::from(dx_at), widths);
        let width: i32 = widths.iter().sum();
        let left = part_left(attrs.mirrored(), x, total, offset, width);
        let args = [hdc, left as u32, y as u32, (options & (ETO_OPAQUE | ETO_CLIPPED)) | ETO_IGNORELANGUAGE, rect_at as u32, block, chars.len() as u32, dx_at];
        let drawn = crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName("ExtTextOutW".into()), &args, 0).is_some_and(|o| o.value != 0);
        free(ctx, block);
        ok &= drawn;
        offset += width;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.text_align = align;
    }
    ok
}

#[allow(clippy::too_many_arguments)]
pub(super) fn string_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (ssa, x, y, options, rect_at, min_sel, max_sel, disabled) = (a[0], a[1] as u32 as i32, a[2] as u32 as i32, a[3] as u32, a[4], a[5] as u32 as i32, a[6] as u32 as i32, a[7] != 0);
    let Some(Some((hdc, flags, fonts, (glyphs, advances, offsets, owners, codes), hotkey, raster, outline))) = with_string(ctx, ssa, |s| {
        (s.flags & SSA_GLYPHS != 0).then(|| (s.hdc, s.flags, s.fonts.clone(), visual_glyphs(s), s.hotkey.and_then(|h| Some((h, s.hotkey_span(h)?))), s.raster, s.outline))
    }) else {
        return E_INVALIDARG;
    };
    // SSA_FIT's kashidas: glyphs of their own before the Arabic glyphs
    // made wider (`with_kashidas`; a blank is only wider: `sweep5`, the
    // lines widened at their spaces are drawn as GDI draws them).
    let (glyphs, advances, offsets, owners, codes) = match with_string(ctx, ssa, |s| kashida_plan(s)).flatten().filter(|_| raster.is_none()) {
        Some((kashida, width, natural, takes)) => {
            let list = with_kashidas(&advances, &natural, &takes, width);
            let pick = |g: Option<usize>| g.unwrap_or(0);
            (
                list.iter().map(|&(g, _)| g.map_or(kashida, |g| glyphs[g])).collect::<Vec<_>>(),
                list.iter().map(|&(_, a)| a).collect::<Vec<_>>(),
                list.iter().map(|&(g, _)| g.map_or((0, 0), |g| offsets[g])).collect::<Vec<_>>(),
                // (A kashida is its glyph's character's: the next entry
                // that is a glyph.)
                (0..list.len()).map(|k| owners[pick(list[k..].iter().find_map(|e| e.0))]).collect::<Vec<_>>(),
                list.iter().map(|&(g, _)| g.map_or(0, |g| codes[g])).collect::<Vec<_>>(),
            )
        }
        None => (glyphs, advances, offsets, owners, codes),
    };
    let rect = read_rect(memory, rect_at);
    let Some((font, attrs)) = ttfont::dc_font(ctx, hdc) else { return E_INVALIDARG };
    let total: i32 = advances.iter().sum();
    let start_x = if attrs.text_align & 1 != 0 { attrs.pos.0 } else { x };
    let shift = match attrs.text_align & 6 {
        2 => -total,
        6 => -total / 2,
        _ => 0,
    };
    let draw_in = |memory: &mut dyn GuestMemory, left: i32, from: usize, to: usize, options: u32, rect: Option<gfx::Rect>| match raster {
        Some(_) => {
            let laid = RasterLine { fonts: &fonts, outline, glyphs: &glyphs[from..to], codes: &codes[from..to], advances: &advances[from..to], offsets: &offsets[from..to] };
            draw_raster(ctx, memory, hdc, left, y, options, rect, &laid, None)
        }
        None => draw_placed(ctx, memory, hdc, left, y, options, rect, &fonts, &glyphs[from..to], &advances[from..to], &offsets[from..to]),
    };
    let draw_part = |memory: &mut dyn GuestMemory, left: i32, from: usize, to: usize| draw_in(memory, left, from, to, options, rect);
    // SSA_HOTKEYONLY: the underline alone; SSA_METAFILE: the items'
    // characters through ExtTextOutW.
    if flags & SSA_HOTKEYONLY != SSA_HOTKEYONLY {
        if flags & SSA_METAFILE != 0 {
            let Some(runs) = with_string(ctx, ssa, metafile_runs) else { return E_INVALIDARG };
            if !write_runs(ctx, memory, hdc, start_x + shift, y, options, rect_at, &attrs, &runs) {
                return E_INVALIDARG;
            }
        } else {
            // A raster font's line on a scaled DC: its items where
            // Uniscribe puts them after asking GDI, each glyph at its
            // logical place from there (#1393).
            let lengths = with_string(ctx, ssa, |s| s.visual.iter().map(|&i| s.runs[i].shaped.glyphs.len()).collect::<Vec<_>>()).unwrap_or_default();
            // (Uniscribe draws the items TA_LEFT at their places; under
            // another alignment the line is drawn whole as before.)
            let starts = raster
                .filter(|_| attrs.text_align & 7 == 0)
                .and_then(|_| raster_item_starts(&attrs, x, &advances, &lengths))
                .filter(|s| s.len() == lengths.len() && lengths.iter().sum::<usize>() == glyphs.len());
            match starts {
                Some(starts) => {
                    let (mut from, mut filled) = (0, false);
                    for (&left, &n) in starts.iter().zip(&lengths) {
                        let laid = RasterLine { fonts: &fonts, outline, glyphs: &glyphs[from..from + n], codes: &codes[from..from + n], advances: &advances[from..from + n], offsets: &offsets[from..from + n] };
                        from += n;
                        if n == 0 {
                            continue;
                        }
                        // (ETO_OPAQUE's rectangle is filled once, under
                        // the first item.)
                        let options = if filled { options & !ETO_OPAQUE } else { options };
                        filled = true;
                        if !draw_raster(ctx, memory, hdc, left, y, options, rect, &laid, Some(&attrs)) {
                            return E_INVALIDARG;
                        }
                    }
                }
                None if !draw_part(memory, x, 0, glyphs.len()) => return E_INVALIDARG,
                None => {}
            }
        }
    }
    // The hotkey's underline, as DrawText draws a prefixed character's:
    // a line of the text colour under its cell, a pixel below the
    // baseline.
    let hotkey_code = hotkey.and_then(|(h, _)| with_string(ctx, ssa, |s| analyzer::code_points(&s.text[h.min(s.text.len())..]).first().map_or(0, |p| p.1))).unwrap_or(0);
    if let Some((left, width)) = hotkey.map(|(_, span)| crate::win32::lpk::underline_span(span, hotkey_code)) {
        let (ascent, height) = match raster {
            Some(ascent) => (ascent, with_string(ctx, ssa, |s| s.size.1).unwrap_or(0)),
            None => (font.text_metrics().ascent, font.text_metrics().height),
        };
        let top = match attrs.text_align & 24 {
            24 => y - ascent,
            8 => y - height,
            _ => y,
        };
        let clip = rect.filter(|_| options & ETO_CLIPPED != 0);
        // (On a mirrored DC under its glyphs there, #805.)
        let left = part_left(attrs.mirrored(), start_x + shift, total, left, width);
        let line = top + ascent + 1;
        gdi::with_dc(ctx, memory, hdc, |target, dctx| {
            let device_clip = match clip {
                Some(r) => target.clip.intersect_rect(&dctx.rect(r.left, r.top, r.right, r.bottom)),
                None => target.clip.clone(),
            };
            let mut sub = gfx::Target { surface: target.surface, clip: &device_clip };
            let under = dctx.rect(left, line, left + width, line + 1);
            for px in under.left..under.right {
                sub.plot(px, under.top, dctx.text_color(), gfx::R2_COPYPEN);
            }
        });
    }
    // The selection over it, in the highlight colours.
    if !(min_sel < max_sel && (min_sel > 0 || max_sel > 0)) {
        return S_OK;
    }
    let min_sel = min_sel.max(0) as usize;
    let selected: Vec<bool> = owners.iter().map(|&c| (min_sel..max_sel as usize).contains(&c)).collect();
    {
        let mut shared = ctx.shared.borrow_mut();
        if let Some(dc) = shared.gdi.dcs.get_mut(&hdc) {
            dc.attrs.bk_mode = 2;
            dc.attrs.bk_color = gfx::rgb_to_colorref(gdi::sys_color(13));
            if !disabled {
                dc.attrs.text_color = gfx::rgb_to_colorref(gdi::sys_color(14));
            }
            // (A mirrored DC's string is drawn again whole, below.)
            dc.attrs.text_align = if attrs.mirrored() { attrs.text_align } else { attrs.text_align & 24 };
        }
    }
    // The selection's rows: the string's cell.
    let (cell_top, cell_bottom) = {
        let (ascent, height) = match raster {
            Some(ascent) => (ascent, with_string(ctx, ssa, |s| s.size.1).unwrap_or(0)),
            None => (font.text_metrics().ascent, font.text_metrics().height),
        };
        let top = match attrs.text_align & 24 {
            24 => y - ascent,
            8 => y - height,
            _ => y,
        };
        (top, top + height)
    };
    let mut g = 0;
    let mut offset = 0;
    while g < glyphs.len() {
        if !selected[g] {
            offset += advances[g];
            g += 1;
            continue;
        }
        let from = g;
        while g < glyphs.len() && selected[g] {
            g += 1;
        }
        let width = advances[from..g].iter().sum::<i32>();
        if attrs.mirrored() {
            // As Windows draws it (#828, run 50311576625: [2, 7) of a
            // string at 0 is highlighted at 19..52 unmirrored and at
            // 147..180 of 200 mirrored, while the mirrored string is at
            // 120..197; from TA_RIGHT's point at 200 nothing is
            // highlighted): the selection's rectangle is where an
            // unmirrored DC has it from the reference point, whatever
            // the alignment, mirrored as a rectangle; the string, drawn
            // where a mirrored DC draws it, shows through it in the
            // highlight's colours. Not over the selected characters.
            let (left, right) = selection_span(start_x, offset, width);
            let mut cell = gfx::Rect::new(left, cell_top, right, cell_bottom);
            if let Some(r) = rect.filter(|_| options & ETO_CLIPPED != 0) {
                cell = gfx::Rect::new(cell.left.max(r.left), cell.top.max(r.top), cell.right.min(r.right), cell.bottom.min(r.bottom));
            }
            if cell.left < cell.right && cell.top < cell.bottom {
                draw_in(memory, x, 0, glyphs.len(), ETO_OPAQUE | ETO_CLIPPED, Some(cell));
            }
        } else {
            draw_part(memory, part_left(false, start_x + shift, total, offset, width), from, g);
        }
        offset += width;
    }
    if let Some(dc) = ctx.shared.borrow_mut().gdi.dcs.get_mut(&hdc) {
        dc.attrs.bk_mode = attrs.bk_mode;
        dc.attrs.bk_color = attrs.bk_color;
        dc.attrs.text_color = attrs.text_color;
        dc.attrs.text_align = attrs.text_align;
    }
    S_OK
}
