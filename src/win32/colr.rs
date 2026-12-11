//! Colour glyphs of OpenType fonts, as DirectWrite hands them out
//! (`dwrite`, #369): COLR version 0 layers (each colour glyph is a stack
//! of ordinary glyphs, each drawn in one colour of a palette), CPAL
//! palettes, SVG documents, and how a glyph run is broken into the runs a
//! program draws instead of it (IDWriteFactory2::TranslateColorGlyphRun).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

fn be16(table: &[u8], at: usize) -> Option<u16> {
    table.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn be32(table: &[u8], at: usize) -> Option<u32> {
    table.get(at..at + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// A layer's palette entry that stands for the text's own colour.
pub const FOREGROUND: u16 = 0xFFFF;

/// The layers of `glyph` in a COLR table (version 0's records, which a
/// version 1 table keeps too), bottom first: each a glyph and its palette
/// entry. None for a glyph without layers.
pub fn layers(colr: &[u8], glyph: u16) -> Option<Vec<(u16, u16)>> {
    let version = be16(colr, 0)?;
    if version > 1 {
        return None;
    }
    let (bases, base_at) = (be16(colr, 2)? as usize, be32(colr, 4)? as usize);
    let (layer_at, layer_count) = (be32(colr, 8)? as usize, be16(colr, 12)? as usize);
    // Base glyph records (glyph, first layer, layer count) are sorted by
    // glyph.
    let (mut low, mut high) = (0, bases);
    while low < high {
        let middle = (low + high) / 2;
        let record = base_at + middle * 6;
        let found = be16(colr, record)?;
        match found.cmp(&glyph) {
            core::cmp::Ordering::Less => low = middle + 1,
            core::cmp::Ordering::Greater => high = middle,
            core::cmp::Ordering::Equal => {
                let (first, count) = (be16(colr, record + 2)? as usize, be16(colr, record + 4)? as usize);
                if count == 0 || first + count > layer_count {
                    return None;
                }
                return (first..first + count)
                    .map(|i| Some((be16(colr, layer_at + i * 4)?, be16(colr, layer_at + i * 4 + 2)?)))
                    .collect();
            }
        }
    }
    None
}

/// A CPAL table's palettes: how many, and how many entries each has.
pub fn palettes(cpal: &[u8]) -> Option<(u16, u16)> {
    let (entries, palettes) = (be16(cpal, 2)?, be16(cpal, 4)?);
    // Every palette's entries within the colour records.
    let (records, records_at) = (be16(cpal, 6)? as usize, be32(cpal, 8)? as usize);
    if cpal.len() < records_at + records * 4 {
        return None;
    }
    for p in 0..palettes as usize {
        if be16(cpal, 12 + p * 2)? as usize + entries as usize > records {
            return None;
        }
    }
    Some((palettes, entries))
}

/// Entry `entry` of palette `palette` as DWRITE_COLOR_F: red, green,
/// blue and alpha from 0 to 1 (CPAL keeps blue, green, red, alpha bytes).
pub fn colour(cpal: &[u8], palette: u16, entry: u16) -> Option<[f32; 4]> {
    let (count, entries) = palettes(cpal)?;
    if palette >= count || entry >= entries {
        return None;
    }
    let first = be16(cpal, 12 + palette as usize * 2)? as usize;
    let at = be32(cpal, 8)? as usize + (first + entry as usize) * 4;
    let bgra = cpal.get(at..at + 4)?;
    Some([bgra[2], bgra[1], bgra[0], bgra[3]].map(|v| f32::from(v) / 255.0))
}

/// Whether a face is a colour font, as DirectWrite has it: COLR layers
/// and a palette to colour them.
pub fn is_colour_font(colr: Option<&[u8]>, cpal: Option<&[u8]>) -> bool {
    let has_layers = colr.is_some_and(|c| be16(c, 0).is_some_and(|v| v <= 1) && be16(c, 2).is_some_and(|n| n > 0));
    has_layers && cpal.and_then(palettes).is_some_and(|(count, _)| count > 0)
}

/// The SVG document of `glyph` in an `SVG ` table: its place in the
/// table (offset, length) and its record's number, which tells documents
/// apart.
pub fn svg_document(svg: &[u8], glyph: u16) -> Option<(usize, usize, usize)> {
    let list = be32(svg, 2)? as usize;
    let count = be16(svg, list)? as usize;
    (0..count).find_map(|i| {
        let record = list + 2 + i * 12;
        let (first, last) = (be16(svg, record)?, be16(svg, record + 2)?);
        if !(first..=last).contains(&glyph) {
            return None;
        }
        let (offset, length) = (list + be32(svg, record + 4)? as usize, be32(svg, record + 8)? as usize);
        (offset + length <= svg.len()).then_some((offset, length, i))
    })
}

/// One of the runs a glyph run is broken into: the program draws each
/// in turn instead of the original.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub glyphs: Vec<u16>,
    pub advances: Vec<f32>,
    pub offsets: Vec<(f32, f32)>,
    /// Where its first glyph goes, from the original run's origin.
    pub origin: (f32, f32),
    /// The palette entry its glyphs are drawn in; FOREGROUND for the
    /// text's colour, and for the run of the glyphs that have no layers.
    pub entry: u16,
    /// A colour glyph's layer (else a run of plain glyphs).
    pub layer: bool,
}

/// A glyph run broken into colour runs, as IDWriteFactory2's
/// TranslateColorGlyphRun does: first one run of the glyphs that have no
/// layers (each colour glyph's advance added to the plain glyph before
/// it, so the others keep their places), then each colour glyph's layers,
/// bottom first, a run of one glyph each at that glyph's place. None when
/// no glyph has layers (DWRITE_E_NOCOLOR). A run right to left goes left
/// from its origin; a sideways one goes down.
pub fn translate(
    glyphs: &[u16],
    advances: &[f32],
    offsets: &[(f32, f32)],
    right_to_left: bool,
    sideways: bool,
    layers_of: impl Fn(u16) -> Option<Vec<(u16, u16)>>,
) -> Option<Vec<Run>> {
    let layered: Vec<Option<Vec<(u16, u16)>>> = glyphs.iter().map(|&g| layers_of(g)).collect();
    if layered.iter().all(Option::is_none) {
        return None;
    }
    // Each glyph's place: the advances before it, along the run.
    let mut places = Vec::with_capacity(glyphs.len());
    let mut pen = 0.0f32;
    for i in 0..glyphs.len() {
        let along = if right_to_left { -pen } else { pen };
        places.push(if sideways { (0.0, along) } else { (along, 0.0) });
        pen += advances.get(i).copied().unwrap_or(0.0);
    }
    let offset = |i: usize| offsets.get(i).copied().unwrap_or((0.0, 0.0));
    let advance = |i: usize| advances.get(i).copied().unwrap_or(0.0);
    let mut runs = Vec::new();
    let mut plain = Run { glyphs: Vec::new(), advances: Vec::new(), offsets: Vec::new(), origin: (0.0, 0.0), entry: FOREGROUND, layer: false };
    for (i, layers) in layered.iter().enumerate() {
        match layers {
            None => {
                if plain.glyphs.is_empty() {
                    plain.origin = places[i];
                }
                plain.glyphs.push(glyphs[i]);
                plain.advances.push(advance(i));
                plain.offsets.push(offset(i));
            }
            Some(_) => {
                if let Some(last) = plain.advances.last_mut() {
                    *last += advance(i);
                }
            }
        }
    }
    if !plain.glyphs.is_empty() {
        runs.push(plain);
    }
    for (i, layers) in layered.into_iter().enumerate() {
        for (glyph, entry) in layers.into_iter().flatten() {
            runs.push(Run { glyphs: vec![glyph], advances: vec![advance(i)], offsets: vec![offset(i)], origin: places[i], entry, layer: true });
        }
    }
    Some(runs)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A COLR version 0 table: each base glyph's layers (glyph, entry),
    /// the base glyphs in the order given (sorted by the caller).
    pub fn colr(bases: &[(u16, &[(u16, u16)])]) -> Vec<u8> {
        let layer_count: usize = bases.iter().map(|b| b.1.len()).sum();
        let base_at = 14;
        let layer_at = base_at + bases.len() * 6;
        let mut t = Vec::new();
        t.extend(0u16.to_be_bytes());
        t.extend((bases.len() as u16).to_be_bytes());
        t.extend((base_at as u32).to_be_bytes());
        t.extend((layer_at as u32).to_be_bytes());
        t.extend((layer_count as u16).to_be_bytes());
        let mut first = 0u16;
        for (glyph, layers) in bases {
            t.extend(glyph.to_be_bytes());
            t.extend(first.to_be_bytes());
            t.extend((layers.len() as u16).to_be_bytes());
            first += layers.len() as u16;
        }
        for (_, layers) in bases {
            for (glyph, entry) in layers.iter() {
                t.extend(glyph.to_be_bytes());
                t.extend(entry.to_be_bytes());
            }
        }
        t
    }

    /// A CPAL version 0 table of palettes of RGBA colours.
    pub fn cpal(palettes: &[&[[u8; 4]]]) -> Vec<u8> {
        let entries = palettes.first().map_or(0, |p| p.len());
        let records_at = 12 + palettes.len() * 2;
        let mut t = Vec::new();
        t.extend(0u16.to_be_bytes());
        t.extend((entries as u16).to_be_bytes());
        t.extend((palettes.len() as u16).to_be_bytes());
        t.extend(((entries * palettes.len()) as u16).to_be_bytes());
        t.extend((records_at as u32).to_be_bytes());
        for p in 0..palettes.len() {
            t.extend(((p * entries) as u16).to_be_bytes());
        }
        for palette in palettes {
            for [r, g, b, a] in palette.iter() {
                t.extend([*b, *g, *r, *a]);
            }
        }
        t
    }

    #[test]
    fn a_base_glyphs_layers_are_found_by_binary_search() {
        let table = colr(&[(5, &[(10, 0), (11, 1)]), (9, &[(12, FOREGROUND)]), (20, &[(13, 2), (14, 0), (15, 1)])]);
        assert_eq!(layers(&table, 5), Some(vec![(10, 0), (11, 1)]));
        assert_eq!(layers(&table, 9), Some(vec![(12, FOREGROUND)]));
        assert_eq!(layers(&table, 20), Some(vec![(13, 2), (14, 0), (15, 1)]));
        for plain in [0, 6, 19, 21, 0xFFFF] {
            assert_eq!(layers(&table, plain), None, "{plain}");
        }
        // Cut short: no layers rather than a panic.
        assert_eq!(layers(&table[..table.len() - 2], 20), None);
        assert_eq!(layers(&[], 5), None);
        let mut version2 = table.clone();
        version2[1] = 2;
        assert_eq!(layers(&version2, 5), None);
    }

    #[test]
    fn palette_entries_are_rgba_from_0_to_1() {
        let table = cpal(&[&[[255, 0, 0, 255], [0, 51, 102, 128]], &[[1, 2, 3, 4], [0, 0, 0, 0]]]);
        assert_eq!(palettes(&table), Some((2, 2)));
        assert_eq!(colour(&table, 0, 0), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(colour(&table, 0, 1), Some([0.0, 0.2, 0.4, 128.0 / 255.0]));
        assert_eq!(colour(&table, 1, 0), Some([1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 4.0 / 255.0]));
        assert_eq!(colour(&table, 2, 0), None);
        assert_eq!(colour(&table, 0, 2), None);
        assert_eq!(palettes(&table[..table.len() - 1]), None, "records cut short");
    }

    #[test]
    fn a_colour_font_has_layers_and_a_palette() {
        let (c, p) = (colr(&[(5, &[(10, 0)])]), cpal(&[&[[0, 0, 0, 255]]]));
        assert!(is_colour_font(Some(&c), Some(&p)));
        assert!(!is_colour_font(Some(&c), None));
        assert!(!is_colour_font(None, Some(&p)));
        assert!(!is_colour_font(Some(&colr(&[])), Some(&p)));
        assert!(!is_colour_font(Some(&c), Some(&cpal(&[]))));
    }

    #[test]
    fn an_svg_document_covers_a_range_of_glyphs() {
        // version, offset of the document list (10), reserved; the list:
        // two records, then the documents.
        let docs = [b"<svg>a</svg>".as_slice(), b"<svg>bb</svg>".as_slice()];
        let mut t = vec![0, 0, 0, 0, 0, 10, 0, 0, 0, 0];
        t.extend(2u16.to_be_bytes());
        let mut at = 2 + 2 * 12;
        for (range, doc) in [((3u16, 5u16), docs[0]), ((8, 8), docs[1])] {
            t.extend(range.0.to_be_bytes());
            t.extend(range.1.to_be_bytes());
            t.extend((at as u32).to_be_bytes());
            t.extend((doc.len() as u32).to_be_bytes());
            at += doc.len();
        }
        for doc in docs {
            t.extend(doc);
        }
        let (offset, length, id) = svg_document(&t, 4).unwrap();
        assert_eq!((&t[offset..offset + length], id), (docs[0], 0));
        let (offset, length, id) = svg_document(&t, 8).unwrap();
        assert_eq!((&t[offset..offset + length], id), (docs[1], 1));
        assert_eq!(svg_document(&t, 6), None);
        assert_eq!(svg_document(&t[..t.len() - 1], 8), None, "the document cut short");
    }

    fn of<'a>(table: &'a [(u16, &'a [(u16, u16)])]) -> impl Fn(u16) -> Option<Vec<(u16, u16)>> + 'a {
        move |g| table.iter().find(|t| t.0 == g).map(|t| t.1.to_vec())
    }

    #[test]
    fn a_run_without_colour_glyphs_is_not_translated() {
        assert_eq!(translate(&[1, 2], &[5.0, 6.0], &[], false, false, of(&[(9, &[(3, 0)])])), None);
    }

    #[test]
    fn plain_glyphs_come_first_keeping_their_places_then_each_layer() {
        // a [colour] b [colour]: the plain run is a, b; a's advance takes
        // the colour glyph's after it, and b's the last one's.
        let colour = [(7, [(70, 1), (71, FOREGROUND)].as_slice()), (8, [(80, 0)].as_slice())];
        let runs = translate(&[1, 7, 2, 8], &[10.0, 20.0, 30.0, 40.0], &[(0.0, 0.0), (1.0, 2.0), (0.0, 0.0), (0.0, 0.0)], false, false, of(&colour)).unwrap();
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0], Run { glyphs: vec![1, 2], advances: vec![30.0, 70.0], offsets: vec![(0.0, 0.0); 2], origin: (0.0, 0.0), entry: FOREGROUND, layer: false });
        assert_eq!(runs[1], Run { glyphs: vec![70], advances: vec![20.0], offsets: vec![(1.0, 2.0)], origin: (10.0, 0.0), entry: 1, layer: true });
        assert_eq!((runs[2].glyphs[0], runs[2].entry, runs[2].origin), (71, FOREGROUND, (10.0, 0.0)), "the top layer, in the text's colour");
        assert_eq!((runs[3].glyphs[0], runs[3].entry, runs[3].origin), (80, 0, (60.0, 0.0)));
    }

    #[test]
    fn a_leading_colour_glyph_moves_the_plain_runs_origin() {
        let colour = [(7, [(70, 0)].as_slice())];
        let runs = translate(&[7, 1], &[10.0, 5.0], &[], false, false, of(&colour)).unwrap();
        assert_eq!((runs[0].glyphs.clone(), runs[0].origin), (vec![1], (10.0, 0.0)));
        assert_eq!(runs[1].origin, (0.0, 0.0));
        // Only colour glyphs: no plain run.
        let runs = translate(&[7, 7], &[10.0, 10.0], &[], false, false, of(&colour)).unwrap();
        assert_eq!(runs.iter().map(|r| r.origin).collect::<Vec<_>>(), [(0.0, 0.0), (10.0, 0.0)]);
        assert!(runs.iter().all(|r| r.layer));
    }

    #[test]
    fn right_to_left_goes_left_and_sideways_goes_down() {
        let colour = [(7, [(70, 0)].as_slice())];
        let runs = translate(&[1, 7], &[10.0, 5.0], &[], true, false, of(&colour)).unwrap();
        assert_eq!(runs[1].origin, (-10.0, 0.0));
        let runs = translate(&[1, 7], &[10.0, 5.0], &[], false, true, of(&colour)).unwrap();
        assert_eq!(runs[1].origin, (0.0, 10.0));
    }
}
