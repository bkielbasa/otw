//! OpenType shaping of Uniscribe's runs (#794): which features a script
//! takes by default (Microsoft's script development specifications for
//! OpenType fonts: the standard scripts' `ccmp`, `locl`, `rlig`, `liga`,
//! `clig`, `calt` and `kern`, `mark`, `mkmk`; Arabic's joining forms and
//! `rlig`), the features a program asks for per range of characters
//! (ScriptShapeOpenType's TEXTRANGE_PROPERTIES), GSUB over a run shaped
//! a glyph per character, and GPOS turned into Uniscribe's advances and
//! GOFFSETs in visual order.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::arabic::{self, Form};
use super::opentype::{Engine, Gdef, Glyph, Layout, Position, Tag, BASE, MARK};
use super::{script, Analysis, CLUSTER_START, DIACRITIC, ZERO_WIDTH};
use crate::win32::ttfont::LinkedGlyph;

/// ScriptShape's answer for a complex script the font cannot draw.
pub const USP_E_SCRIPT_NOT_IN_FONT: u32 = 0x8004_0200;

/// The OpenType script tag of a Uniscribe script (0: none of its own).
pub fn script_tag(s: u16) -> Tag {
    use script::*;
    *match s {
        LATIN | NUMERIC | PUNCTUATION | PUNCTUATION2 | SYMBOL | EMOJI | NUMERIC2 | DIACRITICAL | VIETNAMESE_CURRENCY => b"latn",
        ARABIC | ARABIC_NUMERIC | PERSIAN => b"arab",
        HEBREW | HEBREW_CURRENCY => b"hebr",
        SYRIAC => b"syrc",
        THAANA => b"thaa",
        GREEK => b"grek",
        CYRILLIC => b"cyrl",
        ARMENIAN => b"armn",
        GEORGIAN => b"geor",
        SINHALA => b"sinh",
        TIBETAN => b"tibt",
        PHAGS_PA => b"phag",
        THAI | THAI_NUMERIC | THAI_CURRENCY => b"thai",
        LAO | LAO_NUMERIC => b"lao ",
        DEVANAGARI | DEVANAGARI_NUMERIC => b"deva",
        BENGALI | BENGALI_NUMERIC | BENGALI_CURRENCY => b"beng",
        GURMUKHI | GURMUKHI_NUMERIC => b"guru",
        GUJARATI | GUJARATI_NUMERIC | GUJARATI_CURRENCY => b"gujr",
        ORIYA | ORIYA_NUMERIC => b"orya",
        TAMIL | TAMIL_NUMERIC => b"taml",
        TELUGU | TELUGU_NUMERIC => b"telu",
        KANNADA | KANNADA_NUMERIC => b"knda",
        MALAYALAM | MALAYALAM_NUMERIC => b"mlym",
        MYANMAR | MYANMAR_NUMERIC => b"mymr",
        TAI_LE => b"tale",
        NEW_TAI_LUE | NEW_TAI_LUE_NUMERIC => b"talu",
        KHMER | KHMER_NUMERIC => b"khmr",
        CJK_HAN | IDEOGRAPH => b"hani",
        BOPOMOFO => b"bopo",
        KANA => b"kana",
        HANGUL => b"hang",
        YI => b"yi  ",
        ETHIOPIC => b"ethi",
        MONGOLIAN | MONGOLIAN_NUMERIC => b"mong",
        TIFINAGH => b"tfng",
        NKO => b"nko ",
        VAI | VAI_NUMERIC => b"vai ",
        CHEROKEE => b"cher",
        CANADIAN => b"cans",
        OGHAM => b"ogam",
        RUNIC => b"runr",
        BRAILLE => b"brai",
        DESERET => b"dsrt",
        OSMANYA | OSMANYA_NUMERIC => b"osma",
        MATHALPHA => b"math",
        _ => &[0; 4],
    }
}

/// Whether a script is joined as Arabic is.
pub fn is_arabic(s: u16) -> bool {
    matches!(s, script::ARABIC | script::ARABIC_NUMERIC | script::PERSIAN | script::NKO)
}

/// What GSUB sees in place of the blank glyph of a joiner or a control
/// character (the font's space glyph, drawn with no width): no glyph of
/// the font, so that no lookup takes it for a space. Measured on
/// Windows (#913, run 50482272516, `circle9` lines): DejaVu Sans makes
/// a space and a fatha one glyph (5232) but keeps a zero-width joiner
/// and a fatha two (the blank glyph and the fatha).
const NO_GLYPH: u16 = 0xFFFF;

const FORMS: [Tag; 4] = [*b"isol", *b"fina", *b"medi", *b"init"];

/// The GSUB features a script takes by default, in order (the joining
/// forms aside).
pub fn default_gsub(s: u16) -> &'static [Tag] {
    const ARABIC: [Tag; 6] = [*b"ccmp", *b"locl", *b"rlig", *b"calt", *b"liga", *b"mset"];
    const STANDARD: [Tag; 6] = [*b"ccmp", *b"locl", *b"rlig", *b"liga", *b"clig", *b"calt"];
    if is_arabic(s) {
        &ARABIC
    } else {
        &STANDARD
    }
}

/// The GPOS features a script takes by default.
pub fn default_gpos(s: u16) -> &'static [Tag] {
    const ARABIC: [Tag; 4] = [*b"curs", *b"kern", *b"mark", *b"mkmk"];
    const STANDARD: [Tag; 6] = [*b"kern", *b"mark", *b"mkmk", *b"dist", *b"abvm", *b"blwm"];
    if is_arabic(s) {
        &ARABIC
    } else {
        &STANDARD
    }
}

/// Scripts whose letters need a shaping engine: a font without them
/// gives USP_E_SCRIPT_NOT_IN_FONT, as Windows does.
fn needs_engine(s: u16) -> bool {
    use script::*;
    matches!(
        s,
        ARABIC | HEBREW | SYRIAC | THAANA | NKO | SINHALA | TIBETAN | PHAGS_PA | THAI | LAO | DEVANAGARI | BENGALI | GURMUKHI | GUJARATI | ORIYA | TAMIL | TELUGU | KANNADA | MALAYALAM | MYANMAR | TAI_LE | NEW_TAI_LUE | KHMER | MONGOLIAN
    )
}

/// Features a program asks for, per range of characters: each range's
/// length and its (feature, parameter: 0 off, 1 on or the first
/// alternate, n the nth).
pub type Ranges = [(usize, Vec<(Tag, u32)>)];

/// The features to apply (tag, alternate) and each code unit's mask of
/// them: the script's defaults everywhere (Arabic's forms where each
/// letter takes them), then what each range turns on or off.
pub fn plan(s: u16, text: &[u16], ranges: &Ranges) -> (Vec<(Tag, u32)>, Vec<u64>) {
    plan_with(s, text, ranges, Options::default())
}

/// What an item's SCRIPT_ANALYSIS asks of shaping besides its script
/// (#799): its first letter joined to one before it (fLinkBefore), its
/// last to one after it (fLinkAfter), and SCRIPT_STATE's
/// fInhibitLigate (no ligatures in Arabic or Hebrew).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub link_before: bool,
    pub link_after: bool,
    pub inhibit_ligate: bool,
}

impl Options {
    pub fn of(analysis: Analysis) -> Self {
        // SCRIPT_STATE's fInhibitLigate changes nothing on Windows
        // (measured, #829: salam in Tahoma and in DejaVu Sans keeps its
        // lam-alef with it), so an item never inhibits ligatures.
        Self { link_before: analysis.0 & 1 << 12 != 0, link_after: analysis.0 & 1 << 13 != 0, inhibit_ligate: false }
    }
}

/// The ligature features fInhibitLigate turns off.
const LIGATURES: [Tag; 5] = [*b"rlig", *b"liga", *b"clig", *b"dlig", *b"hlig"];

/// Whether fInhibitLigate applies to a script: "Arabic or Hebrew
/// characters" (SCRIPT_STATE).
fn ligates_inhibited(s: u16, options: Options) -> bool {
    options.inhibit_ligate && (is_arabic(s) || matches!(s, script::HEBREW | script::HEBREW_CURRENCY | script::SYRIAC))
}

/// Whether the ranges a program gives ScriptShapeOpenType and
/// ScriptPlaceOpenType stand in place of the script's default features:
/// for a script with no shaping engine of its own (Latin) they do.
/// Measured on Windows 10.0.26100 (#829, runs 50312675457 and
/// 50315332375, Calibri and Carlito): "office" with no ranges is 4
/// glyphs (the ffi ligature); with one range of no features, of `liga`
/// off, or of `kern` on alone, 6; of `liga` on, 4. "AV" placed with no
/// ranges or a range of `kern` on is kerned (18 18); with a range of no
/// features, of `liga` on or of `kern` off it is not (19 18). Arabic
/// keeps its forms and lam-alef under a range of no features (salam in
/// DejaVu Sans: 3 glyphs both ways).
pub fn ranges_replace_defaults(s: u16, ranges: usize) -> bool {
    ranges > 0 && !super::has_engine(s)
}

/// `plan` with an item's options.
pub fn plan_with(s: u16, text: &[u16], ranges: &Ranges, options: Options) -> (Vec<(Tag, u32)>, Vec<u64>) {
    let mut features: Vec<(Tag, u32)> = Vec::new();
    let mut masks = vec![0u64; text.len()];
    let bit = |features: &mut Vec<(Tag, u32)>, tag: Tag, param: u32| -> Option<u64> {
        if let Some(k) = features.iter().position(|f| f.0 == tag) {
            return Some(1 << k);
        }
        (features.len() < 64).then(|| {
            features.push((tag, param.max(1)));
            1 << (features.len() - 1)
        })
    };
    let inhibit = ligates_inhibited(s, options);
    let listed_only = ranges_replace_defaults(s, ranges.len());
    for &tag in default_gsub(s).iter().chain(default_gpos(s)) {
        if (inhibit && LIGATURES.contains(&tag)) || listed_only {
            continue;
        }
        if let Some(b) = bit(&mut features, tag, 1) {
            masks.iter_mut().for_each(|m| *m |= b);
        }
    }
    if is_arabic(s) {
        let forms = arabic::forms_linked(text, options.link_before, options.link_after);
        for (k, form) in [Form::Isol, Form::Fina, Form::Medi, Form::Init].into_iter().enumerate() {
            if let Some(b) = bit(&mut features, FORMS[k], 1) {
                for (m, f) in masks.iter_mut().zip(&forms) {
                    if *f == form {
                        *m |= b;
                    }
                }
            }
        }
    }
    let mut at = 0;
    for (count, records) in ranges {
        let end = (at + count).min(text.len());
        for &(tag, param) in records {
            let Some(b) = bit(&mut features, tag, param) else { continue };
            for m in &mut masks[at..end] {
                if param == 0 {
                    *m &= !b;
                } else {
                    *m |= b;
                }
            }
        }
        at = end;
    }
    (features, masks)
}

/// A run's glyphs in logical order as simple shaping makes them, and
/// what complex shaping makes of them: the glyphs, each glyph's visual
/// attributes and the code unit it was made from, and each code unit's
/// glyph (the first of its cluster).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Logical {
    pub glyphs: Vec<LinkedGlyph>,
    pub attrs: Vec<u16>,
    pub unit_of: Vec<usize>,
    pub cluster_of: Vec<usize>,
}

impl Logical {
    /// A run no font's GDEF classes (a raster font's, fNoGlyphIndex's, a
    /// font with no OpenType tables): its combining marks are no
    /// diacritics to ScriptShape (Windows: Verdana's acute is
    /// `zerowidth 0 diacritic 0`, `rebuild`).
    pub fn unclassed(mut self) -> Logical {
        self.attrs.iter_mut().for_each(|a| *a &= !DIACRITIC);
        self
    }
}

/// The lookups of these features (each with the mask of the features it
/// is in), in the lookup list's order.
fn lookups(table: &Layout, tag: Tag, lang: Tag, features: &[(Tag, u32)]) -> Vec<(u16, u64, u32)> {
    let mut out: Vec<(u16, u64, u32)> = Vec::new();
    for (k, &(feature, param)) in features.iter().enumerate() {
        for index in table.lookups(tag, lang, feature) {
            match out.iter_mut().find(|l| l.0 == index) {
                Some(l) => l.1 |= 1 << k,
                None => out.push((index, 1 << k, param)),
            }
        }
    }
    out.sort_by_key(|l| l.0);
    out
}

/// The OpenType tables shaping reads.
#[derive(Clone, Copy, Default)]
pub struct Tables<'a> {
    pub gsub: Option<&'a [u8]>,
    pub gpos: Option<&'a [u8]>,
    pub gdef: Option<&'a [u8]>,
}

/// GSUB over a run: `ids` are its glyphs in the font the tables are of
/// (`font`, among the run's fonts), `run` as simple shaping made it.
/// Glyphs GSUB leaves alone keep what they were; the rest are `font`'s.
/// The result, and the glyphs GPOS is to place (logical order).
#[allow(clippy::too_many_arguments)]
pub fn substitute(tables: Tables, tag: Tag, lang: Tag, s: u16, text: &[u16], ranges: &Ranges, run: &Logical, ids: &[u16], font: usize) -> (Logical, Vec<Glyph>) {
    substitute_with(tables, tag, lang, s, text, ranges, run, ids, font, Options::default())
}

/// `substitute` with an item's options.
#[allow(clippy::too_many_arguments)]
pub fn substitute_with(tables: Tables, tag: Tag, lang: Tag, s: u16, text: &[u16], ranges: &Ranges, run: &Logical, ids: &[u16], font: usize, options: Options) -> (Logical, Vec<Glyph>) {
    let gsub = Layout::gsub(tables.gsub);
    let gdef = Gdef(tables.gdef.unwrap_or(&[]));
    let mut engine = Engine::new(gsub, gdef);
    let (features, masks) = plan_with(s, text, ranges, options);
    // Each glyph's cluster: the first code unit of its owner's.
    let mut first_unit = vec![usize::MAX; run.glyphs.len()];
    for (u, &g) in run.cluster_of.iter().enumerate() {
        if g < first_unit.len() {
            first_unit[g] = first_unit[g].min(u);
        }
    }
    let mut buf: Vec<Glyph> = (0..run.glyphs.len())
        .map(|g| {
            let unit = run.unit_of[g];
            let owner = run.cluster_of.get(unit).copied().unwrap_or(g);
            let cluster = first_unit.get(owner).copied().filter(|&c| c != usize::MAX).unwrap_or(unit);
            let fallback = if run.attrs[g] & DIACRITIC != 0 { MARK } else { BASE };
            // A joiner's blank glyph is no glyph to GSUB (`NO_GLYPH`).
            let id = if run.glyphs[g].visible { ids[g] } else { NO_GLYPH };
            Glyph { id, cluster, mask: masks.get(unit).copied().unwrap_or(0), class: engine.class(ids[g], fallback), data: g as u32, ..Glyph::default() }
        })
        .collect();
    let script = gsub.find_script(&[tag]);
    if let Some(script) = script {
        let lookups = lookups(&gsub, script, lang, &features);
        engine.substitute(&mut buf, &lookups);
    }
    for g in &mut buf {
        if g.id == NO_GLYPH {
            g.id = ids[g.data as usize];
        }
    }
    // A mark whose letter went into a ligature with the letter before
    // it is of the ligature's cluster. Measured on Windows (#913, run
    // 50468559694, `gcpshape` lines): lam, alef, fatha in DejaVu Sans is
    // the lam-alef and the fatha, clusters 1 1 1, the fatha no cluster
    // start.
    for k in 1..buf.len() {
        let from = buf[k].data as usize;
        if run.attrs[from] & CLUSTER_START == 0 && buf[k].cluster != buf[k - 1].cluster && !buf[..k].iter().any(|g| g.cluster == buf[k].cluster) {
            buf[k].cluster = buf[k - 1].cluster;
        }
    }
    (rebuild(run, ids, font, &buf, text.len(), gdef), buf)
}

/// A run's glyphs, attributes and clusters after GSUB.
///
/// A combining mark's glyph is fDiacritic and fZeroWidth when the font's
/// GDEF classes it as a mark (class 3), and neither when it does not.
/// Measured on Windows (#850, runs 50315332375 and 50334625634): DejaVu
/// Sans' dagesh (1309), fatha (1399) and acute (690), Tahoma's and
/// Caladea's acutes are `zerowidth 1 diacritic 1`; Liberation Sans'
/// acute (707, GDEF class 1), Verdana's (589) and Carlito's missing
/// glyph are `0 0`. (The mark is still drawn: fZeroWidth is not "blank".)
fn rebuild(run: &Logical, ids: &[u16], font: usize, buf: &[Glyph], units: usize, gdef: Gdef) -> Logical {
    let mut out = Logical::default();
    for (k, g) in buf.iter().enumerate() {
        let from = g.data as usize;
        let was = run.glyphs[from];
        out.glyphs.push(if g.id == ids[from] { was } else { LinkedGlyph { font, glyph: g.id, visible: was.visible } });
        let first = k == 0 || buf[k - 1].cluster != g.cluster;
        let justify = run.attrs[from] & 0xF;
        let zero = run.attrs[from] & ZERO_WIDTH;
        out.attrs.push(if first {
            // (A mark that starts a cluster is a character; an Arabic
            // letter of no class stays one.)
            // A glyph the font classes as a mark is a diacritic of no
            // width where it starts a cluster too (Windows, #913, run
            // 50482272516: Liberation Sans' sof pasuq, GDEF class 3, is
            // `clusterstart 1 diacritic 1 zerowidth 1`, its advance 0).
            let mark = if gdef.class(g.id) == MARK { DIACRITIC | ZERO_WIDTH } else { 0 };
            (if justify == 0 && run.attrs[from] & DIACRITIC != 0 { super::JUSTIFY_CHARACTER } else { justify }) | CLUSTER_START | zero | mark
        } else if gdef.class(g.id) == MARK {
            DIACRITIC | ZERO_WIDTH
        } else if g.class == MARK || run.attrs[from] & DIACRITIC != 0 {
            // A mark the font does not class as one.
            zero
        } else {
            justify | zero
        });
        out.unit_of.push(run.unit_of[from]);
    }
    out.cluster_of = (0..units)
        .map(|u| {
            // The cluster this unit is in: the last that starts at or
            // before it.
            let start = buf.iter().map(|g| g.cluster).filter(|&c| c <= u).max();
            start.and_then(|c| buf.iter().position(|g| g.cluster == c)).unwrap_or(0)
        })
        .collect();
    out
}

/// GPOS over glyphs in logical order: each one's placement, in font
/// units.
pub fn position(tables: Tables, tag: Tag, lang: Tag, features: &[Tag], buf: &[Glyph]) -> Vec<Position> {
    let gpos = Layout::gpos(tables.gpos);
    let gdef = Gdef(tables.gdef.unwrap_or(&[]));
    let mut positions = vec![Position::default(); buf.len()];
    let Some(script) = gpos.find_script(&[tag]) else { return positions };
    let records: Vec<(Tag, u32)> = features.iter().map(|&t| (t, 1)).collect();
    let lookups: Vec<(u16, u64)> = lookups(&gpos, script, lang, &records).into_iter().map(|(i, m, _)| (i, m)).collect();
    let all: Vec<Glyph> = buf.iter().map(|g| Glyph { mask: u64::MAX, ..*g }).collect();
    Engine::new(gpos, gdef).position(&all, &mut positions, &lookups);
    positions
}

/// Placements (logical order, font units) as Uniscribe gives them:
/// `advances` (visual order, logical units) grown by them, an attached
/// mark's advance none, and each glyph's GOFFSET (visual order; dv up)
/// that puts it where its anchors say. `scale`: logical units per font
/// unit, across and up.
pub fn placements(positions: &[Position], buf: &[Glyph], reversed: bool, advances: &mut [i32], scale: (f32, f32)) -> Vec<(i32, i32)> {
    let n = advances.len().min(positions.len());
    let v = |l: usize| if reversed { n - 1 - l } else { l };
    // (Bounded, whatever the font says: a run of 65,536 glyphs still
    // adds up in 32 bits, #2473.)
    let widest = |pixels: i32| pixels.clamp(-32_000, 32_000);
    let x = |value: i32| widest((value as f32 * scale.0).round() as i32);
    let y = |value: i32| widest((value as f32 * scale.1).round() as i32);
    for l in 0..n {
        let p = &positions[l];
        if p.attach.is_some() && buf.get(l).is_some_and(|g| g.class == MARK) {
            advances[v(l)] = 0;
        } else {
            advances[v(l)] = widest(advances[v(l)]) + x(p.x_advance);
            advances[v(l)] = widest(advances[v(l)]);
        }
    }
    // Each glyph's pen position, from the run's left.
    let mut pen = vec![0; n];
    let mut at = 0;
    for (k, p) in pen.iter_mut().enumerate() {
        *p = at;
        at = i32::saturating_add(at, advances[k]);
    }
    let mut absolute = vec![(0i32, 0i32); n];
    let mut offsets = vec![(0, 0); advances.len()];
    for l in 0..n {
        let p = &positions[l];
        let (dx, dy) = (x(p.x_offset), y(p.y_offset));
        absolute[l] = match p.attach {
            Some(base) if base < l => (absolute[base].0.saturating_add(dx), absolute[base].1.saturating_add(dy)),
            _ => (pen[v(l)].saturating_add(dx), dy),
        };
        offsets[v(l)] = (absolute[l].0.saturating_sub(pen[v(l)]), absolute[l].1);
    }
    offsets
}

/// Whether a font can draw a run of a complex script (ScriptShape's
/// USP_E_SCRIPT_NOT_IN_FONT when not): some of its letters are in the
/// font and, for Arabic, the font's GSUB has its joining forms.
pub fn script_in_font(s: u16, text: &[u16], glyph: impl Fn(u32) -> u16, gsub: Option<&[u8]>, gpos: Option<&[u8]>) -> bool {
    if !needs_engine(s) {
        return true;
    }
    // Thai in a font that lists `thai` among its OpenType scripts is
    // shaped all the same, with the missing glyph; in one that does not
    // and has none of the text's Thai characters it is the error, a mark
    // alone too (#950, run 50482272516: DejaVu Sans, which has no Thai
    // character and lists `thai`, shapes ko kai, mai han-akat and the
    // mark alone; Liberation Sans, which lists no `thai`, refuses both).
    if s == script::THAI {
        let listed = [Layout::gsub(gsub), Layout::gpos(gpos)].iter().any(|t| t.scripts().contains(&script_tag(s)));
        let thai: Vec<u32> = super::analyzer::code_points(text).into_iter().map(|(_, c, _)| c).filter(|c| (0x0E00..=0x0E7F).contains(c)).collect();
        return listed || thai.is_empty() || thai.iter().any(|&c| glyph(c) != 0);
    }
    let letters: Vec<u32> = super::analyzer::code_points(text)
        .into_iter()
        .map(|(_, c, _)| c)
        .filter(|&c| char::from_u32(c).is_some_and(|ch| ch.is_alphabetic()) && !super::analyzer::is_mark(c))
        .collect();
    if !letters.is_empty() && letters.iter().all(|&c| glyph(c) == 0) {
        return false;
    }
    // (An Arabic item with no letter in it too: Liberation Sans, which
    // has no Arabic, gives the error for a fatha alone, a space and a
    // fatha, the Arabic comma and a fatha; #913, the same run.)
    if s == script::ARABIC {
        let table = Layout::gsub(gsub);
        let Some(script) = table.find_script(&[script_tag(s)]) else { return false };
        return [*b"init", *b"medi", *b"fina", *b"rlig"].iter().any(|&f| !table.lookups(script, [0; 4], f).is_empty());
    }
    true
}

/// The script tag shaping uses: the caller's, else the analysis'.
pub fn tag_for(analysis: Analysis, asked: Tag) -> Tag {
    if asked != [0; 4] {
        asked
    } else {
        script_tag(analysis.script())
    }
}
