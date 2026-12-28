//! The OpenType calls: ScriptShapeOpenType, ScriptPlaceOpenType, the tag lists and ScriptTextOut.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── OpenType shaping ─────────────────────────────────────────────────────

/// A font's OpenType tables.
pub(super) fn tables(font: &Font) -> Tables<'_> {
    Tables { gsub: font.data.table(b"GSUB"), gpos: font.data.table(b"GPOS"), gdef: font.data.table(b"GDEF") }
}

/// Logical units per font unit, across and up.
pub(super) fn font_scale(font: &Font) -> (f32, f32) {
    let s = font.ppem / font.upem();
    (s * font.x_scale, s)
}

/// The code point at a code unit.
fn code_at(text: &[u16], at: usize) -> u32 {
    analyzer::code_points(&text[at.min(text.len())..]).first().map_or(0, |p| p.1)
}

/// ScriptShapeOpenType's shaping of a run in a font: a glyph per
/// character, then the script's (and the ranges') GSUB features; the
/// glyphs in Uniscribe's order, and in logical order for GPOS.
/// USP_E_SCRIPT_NOT_IN_FONT for a complex script the font cannot draw.
pub(super) fn shape_run(font: &Font, text: &[u16], analysis: Analysis, tag: opentype::Tag, lang: opentype::Tag, ranges: &shaping::Ranges) -> Result<(Shaped, Vec<opentype::Glyph>), u32> {
    let composed = |_: usize, code: u32| font.glyph(code);
    let compose: Option<&dyn Fn(usize, u32) -> u16> = if analysis.no_glyph_index() { None } else { Some(&composed) };
    let circles = !analysis.no_glyph_index() && shapes_circles(analysis.script(), tables(font).gsub, tables(font).gpos);
    let logical = shape_logical_how(text, analysis, font.glyph(0x20), compose, circles, |_, code| LinkedGlyph { font: 0, glyph: font.glyph(substituted(code, analysis)), visible: true });
    if analysis.no_glyph_index() {
        return Ok((display_zero_width(finish(logical.unclassed(), analysis), text, analysis, |c| c as u16), Vec::new()));
    }
    let t = tables(font);
    if !shaping::script_in_font(analysis.script(), text, |c| font.glyph(c), t.gsub, t.gpos) {
        return Err(shaping::USP_E_SCRIPT_NOT_IN_FONT);
    }
    let ids: Vec<u16> = logical.glyphs.iter().map(|g| g.glyph).collect();
    let (run, glyphs) = shaping::substitute_with(t, shaping::tag_for(analysis, tag), lang, analysis.script(), text, ranges, &logical, &ids, 0, shaping::Options::of(analysis));
    Ok((display_zero_width(finish(run, analysis), text, analysis, |c| font.glyph(c)), glyphs))
}

/// SCRIPT_STATE's fDisplayZWG on a shaped run (#799): each zero-width
/// character (a joiner, a control character; not a tab) shaped as its
/// own glyph (`glyph_of` the character), visible and of its width.
pub fn display_zero_width(mut shaped: Shaped, text: &[u16], analysis: Analysis, glyph_of: impl Fn(u32) -> u16) -> Shaped {
    if !analysis.display_zwg() {
        return shaped;
    }
    for (i, &unit) in text.iter().enumerate() {
        let Some(&g) = shaped.clusters.get(i) else { continue };
        let g = usize::from(g);
        if g < shaped.glyphs.len() && shaped.visattrs[g] & ZERO_WIDTH != 0 && !shaped.glyphs[g].visible && unit != 0x09 {
            shaped.visattrs[g] &= !ZERO_WIDTH;
            shaped.glyphs[g] = LinkedGlyph { font: 0, glyph: glyph_of(u32::from(unit)), visible: true };
        }
    }
    shaped
}

/// A string analysis' run (glyphs of the DC's font and those linked to
/// it) shaped in the one font its letters are of, if that font has them
/// all: the run, its glyphs for GPOS and the font. Glyphs GSUB leaves
/// alone stay in their own fonts (a space of the DC's font stays its).
pub(super) fn shape_linked(fonts: &[Font], text: &[u16], analysis: Analysis, run: &Logical) -> Option<(Logical, Vec<opentype::Glyph>, usize)> {
    if analysis.no_glyph_index() || run.glyphs.is_empty() {
        return None;
    }
    let letter = (0..run.glyphs.len()).find(|&g| run.glyphs[g].visible && text[run.unit_of[g]] != 0x20);
    let k = letter.map_or(0, |g| run.glyphs[g].font);
    let font = fonts.get(k)?;
    let rtl = analysis.mirrors();
    let mut ids = Vec::with_capacity(run.glyphs.len());
    for (g, linked) in run.glyphs.iter().enumerate() {
        if linked.font == k {
            ids.push(linked.glyph);
            continue;
        }
        let code = if linked.visible { code_at(text, run.unit_of[g]) } else { 0x20 };
        let code = if rtl { analyzer::mirrored(code) } else { code };
        match font.glyph(code) {
            0 if linked.visible => return None,
            id => ids.push(id),
        }
    }
    let t = tables(font);
    if t.gsub.is_none() && t.gpos.is_none() {
        return None;
    }
    if !shaping::script_in_font(analysis.script(), text, |c| font.glyph(c), t.gsub, t.gpos) {
        return None;
    }
    let (out, glyphs) = shaping::substitute_with(t, shaping::script_tag(analysis.script()), [0; 4], analysis.script(), text, &[], run, &ids, k, shaping::Options::of(analysis));
    Some((out, glyphs, k))
}

/// ScriptPlaceOpenType's GPOS: glyphs and attributes in Uniscribe's
/// order, their advances grown by it; their GOFFSETs.
#[allow(clippy::too_many_arguments)]
pub(super) fn place_run(font: &Font, glyphs: &[u16], visattrs: &[u16], analysis: Analysis, tag: opentype::Tag, lang: opentype::Tag, features: &[opentype::Tag], advances: &mut [i32]) -> Vec<(i32, i32)> {
    let n = glyphs.len().min(advances.len());
    if analysis.no_glyph_index() || n == 0 {
        return vec![(0, 0); advances.len()];
    }
    let t = tables(font);
    let gdef = opentype::Gdef(t.gdef.unwrap_or(&[]));
    let reversed = analysis.reversed();
    let buf: Vec<opentype::Glyph> = (0..n)
        .map(|l| {
            let v = if reversed { n - 1 - l } else { l };
            let id = glyphs[v];
            let mark = visattrs.get(v).is_some_and(|&a| a & DIACRITIC != 0);
            let class = match gdef.class(id) {
                0 if mark => opentype::MARK,
                0 => opentype::BASE,
                c => c,
            };
            opentype::Glyph { id, cluster: l, class, ..Default::default() }
        })
        .collect();
    let positions = shaping::position(t, shaping::tag_for(analysis, tag), lang, features, &buf);
    let mut offsets = shaping::placements(&positions, &buf, reversed, &mut advances[..n], font_scale(font));
    offsets.resize(advances.len(), (0, 0));
    offsets
}

/// TEXTRANGE_PROPERTIES of ScriptShapeOpenType and ScriptPlaceOpenType:
/// each range's length and its OPENTYPE_FEATURE_RECORDs.
fn read_ranges(memory: &mut dyn GuestMemory, lengths: u64, properties: u64, count: i32) -> Vec<(usize, Vec<(opentype::Tag, u32)>)> {
    if lengths == 0 || properties == 0 || count <= 0 {
        return Vec::new();
    }
    let ptr = u64::from(memory.ptr_size());
    (0..count.min(256) as u64)
        .map(|i| {
            let length = read_u32(memory, lengths + 4 * i) as i32;
            let props = read_ptr(memory, properties + ptr * i);
            let records = if props != 0 {
                let at = read_ptr(memory, props);
                let n = (read_u32(memory, props + ptr) as i32).clamp(0, 64) as u64;
                (0..n).map(|k| (read_u32(memory, at + 8 * k).to_le_bytes(), read_u32(memory, at + 8 * k + 4))).collect()
            } else {
                Vec::new()
            };
            (length.max(0) as usize, records)
        })
        .collect()
}

/// An OPENTYPE_TAG (its first letter in the low byte).
pub(super) fn tag(value: u64) -> opentype::Tag {
    (value as u32).to_le_bytes()
}

pub(super) fn tag_value(tag: opentype::Tag) -> u32 {
    u32::from_le_bytes(tag)
}

/// ScriptShapeOpenType(hdc, psc, psa, tagScript, tagLangSys,
/// rcRangeChars, rpRangeProperties, cRanges, pwcChars, cChars,
/// cMaxGlyphs, pwLogClust, pCharProps, pwOutGlyphs, pOutGlyphProps,
/// pcGlyphs).
pub(super) fn script_shape_open_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, psa, script, lang) = (a[0] as u32, a[1], a[2], tag(a[3]), tag(a[4]));
    let (chars, count, max_glyphs, clusters_at, props_at, glyphs_at, glyph_props_at, count_at) = (a[8], a[9] as u32 as i32, a[10] as u32 as i32, a[11], a[12], a[13], a[14], a[15]);
    if glyph_props_at == 0 || count_at == 0 || count < 0 || chars == 0 || !tag_taken(memory, psa, script) {
        return E_INVALIDARG;
    }
    if count > max_glyphs {
        return E_OUTOFMEMORY;
    }
    let ranges = read_ranges(memory, a[5], a[6], a[7] as u32 as i32);
    let (text, shaped) = match item_chain::shape_item(ctx, memory, hdc, psc, psa, chars, count, max_glyphs, clusters_at, (script, lang, &ranges)) {
        Ok(run) => run,
        Err(hr) => return hr,
    };
    write_u16s(memory, glyphs_at, &shaped.glyphs.iter().map(|g| g.glyph).collect::<Vec<u16>>());
    write_u16s(memory, clusters_at, &shaped.clusters);
    // SCRIPT_GLYPHPROP: the SCRIPT_VISATTR and a reserved WORD.
    write_u16s(memory, glyph_props_at, &shaped.visattrs.iter().flat_map(|&v| [v, 0]).collect::<Vec<u16>>());
    write_u16s(memory, props_at, &text.iter().map(|&c| char_prop(c)).collect::<Vec<u16>>());
    write_u32(memory, count_at, shaped.glyphs.len() as u32);
    S_OK
}

/// A character's SCRIPT_CHARPROP: fCanGlyphAlone, set for the space
/// alone (on Windows, usp1289.exe 1444 and 1456, #1456: U+0020 in a
/// space item and after a comma, on TrueType and bitmap faces; not a
/// letter, digit, mark, U+00A0, a tab or a control character).
fn char_prop(c: u16) -> u16 {
    u16::from(c == 0x20)
}

/// Whether ScriptShapeOpenType and ScriptPlaceOpenType take script tag
/// `tag` for the item at `psa` (0: none, eScript 0). On Windows
/// (usp1289.exe 1444, run 51176336529, Server 2025 and 2022; #1444) an
/// item whose own tag (ScriptItemizeOpenType's, `item_tag`) is 0 takes
/// any tag, 0, `arab` and `DFLT` too: spaces, digits, "." "/" "(",
/// marks alone, control characters, a private-use character. Any other
/// item takes its own tag alone; 0, `DFLT` or another script's real tag
/// is E_INVALIDARG (#829 measured 0 on a Latin item). A bare analysis of
/// each eScript is the same: 0 is taken for exactly the scripts whose
/// items are tagged 0, whatever the font and text.
pub(super) fn tag_taken(memory: &mut dyn GuestMemory, psa: u64, tag: opentype::Tag) -> bool {
    let script = if psa != 0 { Analysis(read_u32(memory, psa)).script() } else { script::UNDEFINED };
    let own = item_tag(script);
    own == [0; 4] || own == tag
}

/// ScriptPlaceOpenType(hdc, psc, psa, tagScript, tagLangSys,
/// rcRangeChars, rpRangeProperties, cRanges, pwcChars, pwLogClust,
/// pCharProps, cChars, pwGlyphs, pGlyphProps, cGlyphs, piAdvance,
/// pGoffset, pABC): a feature a range turns on everywhere, one every
/// range turns off nowhere.
pub(super) fn script_place_open_type(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, psa, script, lang) = (a[0] as u32, a[1], a[2], tag(a[3]), tag(a[4]));
    let (glyphs_at, props_at, count, advances_at, offsets_at, abc_at) = (a[12], a[13], a[14] as u32 as i32, a[15], a[16], a[17]);
    if props_at == 0 || advances_at == 0 || !tag_taken(memory, psa, script) {
        return E_INVALIDARG;
    }
    if offsets_at == 0 {
        return E_FAIL;
    }
    let count = count.max(0) as usize;
    let glyphs = read_u16s(memory, glyphs_at, count);
    let visattrs: Vec<u16> = read_u16s(memory, props_at, count * 2).chunks(2).map(|c| c[0]).collect();
    let ranges = read_ranges(memory, a[5], a[6], a[7] as u32 as i32);
    // ScriptPlace's ABC rule too (#1414: in all runs of usp1289.exe 1414
    // the two calls give the same ABC, kern on, off or the default).
    item_chain::place_glyphs(ctx, memory, hdc, psc, psa, &glyphs, &visattrs, Some((script, lang, &ranges)), (advances_at, offsets_at, abc_at))
}

/// ScriptPlaceOpenType's GPOS features for its ranges: the script's
/// defaults (none when ranges replace them), a feature a range turns on
/// added, one every range turns off taken out.
pub(super) fn range_features(script: u16, ranges: &shaping::Ranges) -> Vec<opentype::Tag> {
    let mut features: Vec<opentype::Tag> = if shaping::ranges_replace_defaults(script, ranges.len()) { Vec::new() } else { shaping::default_gpos(script).to_vec() };
    for (_, records) in ranges {
        for &(t, param) in records {
            if param != 0 && !features.contains(&t) {
                features.push(t);
            }
        }
    }
    if !ranges.is_empty() {
        features.retain(|&t| !ranges.iter().all(|(_, records)| records.iter().any(|&(r, p)| r == t && p == 0)));
    }
    features
}

/// A font's script tag for `psa` and `asked`: the asked one, else the
/// analysis' script's, else none (all of them).
fn asked_script(memory: &mut dyn GuestMemory, psa: u64, asked: opentype::Tag) -> opentype::Tag {
    if asked != [0; 4] {
        return asked;
    }
    if psa == 0 {
        return [0; 4];
    }
    shaping::script_tag(Analysis(read_u32(memory, psa)).script())
}

/// Tags out to (max, &tags, &count): E_OUTOFMEMORY when they do not fit.
fn write_tags(memory: &mut dyn GuestMemory, tags: &[opentype::Tag], max: i32, tags_at: u64, count_at: u64) -> u32 {
    let fits = tags.len().min(max.max(0) as usize);
    write_i32s(memory, tags_at, &tags[..fits].iter().map(|&t| tag_value(t) as i32).collect::<Vec<i32>>());
    write_u32(memory, count_at, tags.len() as u32);
    if tags.len() > max.max(0) as usize {
        E_OUTOFMEMORY
    } else {
        S_OK
    }
}

/// The OpenType calls but shaping and placing: their result, or None
/// for another name.
pub(super) fn open_type_call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u32> {
    let int = |v: u64| v as u32 as i32;
    let hdc = a[0] as u32;
    let font = |memory: &mut dyn GuestMemory| cache_font(ctx, memory, hdc, a[1]);
    let both = |font: &Font, f: &dyn Fn(opentype::Layout) -> Vec<opentype::Tag>| {
        let t = tables(font);
        let mut tags = f(opentype::Layout::gsub(t.gsub));
        for extra in f(opentype::Layout::gpos(t.gpos)) {
            if !tags.contains(&extra) {
                tags.push(extra);
            }
        }
        tags
    };
    // The script a font uses for a tag (falling back as shaping does).
    let resolve = |layout: opentype::Layout, script: opentype::Tag| layout.find_script(&[script]);
    Some(match name {
        // (hdc, psc, psa, cMaxTags, pScriptTags, pcTags)
        "ScriptGetFontScriptTags" => {
            if a[4] == 0 || a[5] == 0 || int(a[3]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let tags = both(&font, &|l| l.scripts());
            let wanted = asked_script(memory, a[2], [0; 4]);
            if wanted != [0; 4] {
                if !tags.contains(&wanted) {
                    return Some(shaping::USP_E_SCRIPT_NOT_IN_FONT);
                }
                write_tags(memory, &[wanted], int(a[3]), a[4], a[5])
            } else {
                write_tags(memory, &tags, int(a[3]), a[4], a[5])
            }
        }
        // (hdc, psc, psa, tagScript, cMaxTags, pLangsysTags, pcTags)
        "ScriptGetFontLanguageTags" => {
            if a[5] == 0 || a[6] == 0 || int(a[4]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let script = asked_script(memory, a[2], tag(a[3]));
            let tags = both(&font, &|l| resolve(l, script).map(|s| l.languages(s)).unwrap_or_default());
            write_tags(memory, &tags, int(a[4]), a[5], a[6])
        }
        // (hdc, psc, psa, tagScript, tagLangSys, cMaxTags, pFeatureTags,
        // pcTags)
        "ScriptGetFontFeatureTags" => {
            if a[6] == 0 || a[7] == 0 || int(a[5]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]));
            let tags = both(&font, &|l| resolve(l, script).map(|s| l.features(s, lang)).unwrap_or_default());
            write_tags(memory, &tags, int(a[5]), a[6], a[7])
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, wGlyphId,
        // cMaxAlternates, pAlternateGlyphs, pcAlternates): the glyph,
        // then its alternates.
        "ScriptGetFontAlternateGlyphs" => {
            if a[8] == 0 || a[9] == 0 || int(a[7]) <= 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u16);
            let gsub = opentype::Layout::gsub(tables(&font).gsub);
            let mut out = vec![glyph];
            if let Some(s) = resolve(gsub, script) {
                out.extend(opentype::alternates(gsub, &gsub.lookups(s, lang, feature), glyph));
            }
            let fits = out.len().min(int(a[7]) as usize);
            write_u16s(memory, a[8], &out[..fits]);
            write_u32(memory, a[9], out.len() as u32);
            if out.len() > fits {
                E_OUTOFMEMORY
            } else {
                S_OK
            }
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, lParameter,
        // wGlyphId, pwOutGlyphId)
        "ScriptSubstituteSingleGlyph" => {
            if a[8] == 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, param, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u32, a[7] as u16);
            let t = tables(&font);
            let gsub = opentype::Layout::gsub(t.gsub);
            let mut out = glyph;
            if let (Some(s), true) = (resolve(gsub, script), param != 0) {
                let lookups: Vec<(u16, u64, u32)> = gsub.lookups(s, lang, feature).into_iter().map(|l| (l, 1, param)).collect();
                let mut engine = opentype::Engine::new(gsub, opentype::Gdef(t.gdef.unwrap_or(&[])));
                let mut buf = vec![opentype::Glyph { id: glyph, mask: 1, class: engine.class(glyph, opentype::BASE), ..Default::default() }];
                engine.substitute(&mut buf, &lookups);
                out = buf.first().map_or(glyph, |g| g.id);
            }
            write_u16s(memory, a[8], &[out]);
            S_OK
        }
        // (hdc, psc, psa, tagScript, tagLangSys, tagFeature, lParameter,
        // wGlyphId, iAdvance, GOFFSET (two slots), piOutAdvance,
        // pOutGoffset)
        "ScriptPositionSingleGlyph" => {
            if a[11] == 0 || a[12] == 0 {
                return Some(E_INVALIDARG);
            }
            let font = match font(memory) {
                Ok(font) => font,
                Err(hr) => return Some(hr),
            };
            let (script, lang, feature, param, glyph) = (asked_script(memory, a[2], tag(a[3])), tag(a[4]), tag(a[5]), a[6] as u32, a[7] as u16);
            let (mut advance, mut du, mut dv) = (int(a[8]), int(a[9]), int(a[10]));
            if param != 0 {
                let t = tables(&font);
                let gdef = opentype::Gdef(t.gdef.unwrap_or(&[]));
                let buf = [opentype::Glyph { id: glyph, mask: 1, class: match gdef.class(glyph) {
                    0 => opentype::BASE,
                    c => c,
                }, ..Default::default() }];
                let p = shaping::position(t, script, lang, &[feature], &buf)[0];
                let (sx, sy) = font_scale(&font);
                advance = advance.saturating_add((p.x_advance as f32 * sx).round() as i32);
                du = du.saturating_add((p.x_offset as f32 * sx).round() as i32);
                dv = dv.saturating_add((p.y_offset as f32 * sy).round() as i32);
            }
            write_u32(memory, a[11], advance as u32);
            write_i32s(memory, a[12], &[du, dv]);
            S_OK
        }
        _ => return None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn script_text_out(ctx: &ApiContext, memory: &mut dyn GuestMemory, a: &[u64]) -> u32 {
    let (hdc, psc, mut x, mut y, options, rect_at, psa) = (a[0] as u32, a[1], a[2] as u32 as i32, a[3] as u32 as i32, a[4] as u32, a[5], a[6]);
    let (glyphs_at, count, advances_at, justify_at, offsets_at) = (a[9], a[10] as u32 as i32, a[11], a[12], a[13]);
    if hdc == 0 || psc == 0 || advances_at == 0 || psa == 0 || glyphs_at == 0 {
        return E_INVALIDARG;
    }
    if let Err(hr) = cache_font(ctx, memory, hdc, psc) {
        return hr;
    }
    let count = count.max(0) as usize;
    // Drawn with the DC's font as it is now, not the cache's (#1376).
    let raster = dc_raster(ctx, hdc);
    let analysis = analysis_with(memory, psa, raster);
    let mut glyphs = read_u16s(memory, glyphs_at, count);
    let mut advances = read_i32s(memory, if justify_at != 0 { justify_at } else { advances_at }, count);
    let mut natural = read_i32s(memory, advances_at, count);
    let mut offsets: Vec<(i32, i32)> = if offsets_at != 0 { read_i32s(memory, offsets_at, count * 2).chunks_exact(2).map(|c| (c[0], c[1])).collect() } else { vec![(0, 0); count] };
    let mut dir = 1;
    if analysis.rtl() && analysis.logical_order() {
        glyphs.reverse();
        advances.reverse();
        natural.reverse();
        offsets.reverse();
        dir = -1;
    }
    // piJustify on an Arabic item: kashidas before the glyphs made
    // wider by a kashida's width or more (`with_kashidas`).
    if justify_at != 0 && analysis.script() == script::ARABIC && !analysis.no_glyph_index() {
        if let Some((kashida, width)) = dc_font(ctx, hdc).and_then(|(font, _)| font_kashida(&font).map(|k| (k, font.glyph(0x20)))).map(|((glyph, width), blank)| ((glyph, blank), width)) {
            let takes: Vec<bool> = glyphs.iter().map(|&g| g != kashida.1).collect();
            let list = with_kashidas(&advances, &natural, &takes, width);
            glyphs = list.iter().map(|&(g, _)| g.map_or(kashida.0, |g| glyphs[g])).collect();
            offsets = list.iter().map(|&(g, _)| g.map_or((0, 0), |g| offsets[g])).collect();
            advances = list.iter().map(|&(_, a)| a).collect();
        }
    }
    // ExtTextOut's ETO_PDY pairs, the glyph offsets moved into them.
    let ((sx, sy), dx) = offset_dx(&advances, &offsets, dir);
    x += sx;
    y += sy;
    let rect = read_rect(memory, rect_at);
    let drawn = if analysis.no_glyph_index() && raster {
        // Characters in the DC's bitmap face, as ExtTextOutW draws them
        // (#799): each at its advance, in Uniscribe's order and unshaped
        // (ETO_IGNORELANGUAGE: GDI does not shape them again, #798).
        let steps: Vec<i32> = dx.iter().step_by(2).copied().collect();
        let options = options & (ETO_OPAQUE | ETO_CLIPPED) | crate::win32::lpk::ETO_IGNORELANGUAGE;
        // The glyphs are bytes, any number drawn (#1442).
        let chars: Vec<u16> = match gdi::mixed::raster_on_dc(ctx, hdc) {
            Some(face) => glyphs.iter().map(|&g| gdi::mixed::bitmap_drawn_char(&face.font, g)).collect(),
            None => glyphs,
        };
        gdi::mixed::text_out(ctx, memory, hdc, x, y, options, rect, &chars, Some(&steps)) != 0
    } else if analysis.no_glyph_index() {
        // Characters, with the fonts linked to the DC's.
        let Some((base, attrs)) = ttfont::dc_font(ctx, hdc) else { return E_INVALIDARG };
        let linked = ttfont::link_on_dc(ctx, &attrs, &base, &glyphs);
        let dx = ttfont::glyph_dx(&dx, &linked.starts, glyphs.len(), true);
        draw(ctx, memory, hdc, x, y, options, rect, &linked.fonts, &linked.glyphs, &dx)
    } else {
        let Some((font, _)) = dc_font(ctx, hdc) else { return E_INVALIDARG };
        let glyphs: Vec<LinkedGlyph> = glyphs.iter().map(|&glyph| LinkedGlyph { font: 0, glyph, visible: true }).collect();
        draw(ctx, memory, hdc, x, y, options, rect, core::slice::from_ref(&font), &glyphs, &dx)
    };
    if drawn {
        S_OK
    } else {
        S_FALSE
    }
}
