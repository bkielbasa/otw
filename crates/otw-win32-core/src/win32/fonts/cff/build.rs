//! Small OpenType fonts with CFF outlines made in memory, for tests (no
//! font file is kept for them): charstrings written as text, a `CFF `
//! table of them (name-keyed or CID-keyed, with global and local
//! subroutines), and the `OTTO` file around it with the tables Windows
//! and OTW ask of a font. `sample` is the font the unit tests draw and
//! the Windows probe (`scripts/windows-oracle/cff2443.c`) loads from the
//! same bytes.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

/// A number as a charstring (and a DICT) writes a whole one.
pub fn number(v: i32) -> Vec<u8> {
    match v {
        -107..=107 => vec![(v + 139) as u8],
        108..=1131 => vec![((v - 108) >> 8) as u8 + 247, (v - 108) as u8],
        -1131..=-108 => vec![((-v - 108) >> 8) as u8 + 251, (-v - 108) as u8],
        _ => {
            let b = (v as i16).to_be_bytes();
            vec![28, b[0], b[1]]
        }
    }
}

const OPERATORS: [(&str, u8); 26] = [
    ("hstem", 1),
    ("vstem", 3),
    ("vmoveto", 4),
    ("rlineto", 5),
    ("hlineto", 6),
    ("vlineto", 7),
    ("rrcurveto", 8),
    ("callsubr", 10),
    ("return", 11),
    ("endchar", 14),
    ("vsindex", 15),
    ("blend", 16),
    ("hstemhm", 18),
    ("hintmask", 19),
    ("cntrmask", 20),
    ("rmoveto", 21),
    ("hmoveto", 22),
    ("vstemhm", 23),
    ("rcurveline", 24),
    ("rlinecurve", 25),
    ("vvcurveto", 26),
    ("hhcurveto", 27),
    ("callgsubr", 29),
    ("vhcurveto", 30),
    ("hvcurveto", 31),
    ("escape", 12),
];

const ESCAPED: [(&str, u8); 24] = [
    ("and", 3),
    ("or", 4),
    ("not", 5),
    ("abs", 9),
    ("add", 10),
    ("sub", 11),
    ("div", 12),
    ("neg", 14),
    ("eq", 15),
    ("drop", 18),
    ("put", 20),
    ("get", 21),
    ("ifelse", 22),
    ("random", 23),
    ("mul", 24),
    ("sqrt", 26),
    ("dup", 27),
    ("exch", 28),
    ("index", 29),
    ("roll", 30),
    ("hflex", 34),
    ("flex", 35),
    ("hflex1", 36),
    ("flex1", 37),
];

/// A charstring from text: whole numbers, numbers with a point (written
/// as 16.16), operators by name and `#xx` for a byte as it is (a hint
/// mask's). Panics on a word it does not know: the tests' own typos.
pub fn charstring(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        if let Some(hex) = word.strip_prefix('#') {
            out.push(u8::from_str_radix(hex, 16).expect("a byte"));
        } else if let Some(&(_, op)) = OPERATORS.iter().find(|o| o.0 == word) {
            out.push(op);
        } else if let Some(&(_, op)) = ESCAPED.iter().find(|o| o.0 == word) {
            out.extend_from_slice(&[12, op]);
        } else if word.contains('.') {
            let v: f64 = word.parse().expect("a number");
            out.push(255);
            out.extend_from_slice(&((v * 65536.0).round() as i32).to_be_bytes());
        } else {
            out.extend(number(word.parse().unwrap_or_else(|_| panic!("unknown charstring word {word}"))));
        }
    }
    out
}

/// An INDEX of `items` (two-byte offsets; `wide`: `CFF2`'s 32-bit count).
pub fn index_of(items: &[Vec<u8>], wide: bool) -> Vec<u8> {
    let mut out = if wide { (items.len() as u32).to_be_bytes().to_vec() } else { (items.len() as u16).to_be_bytes().to_vec() };
    if items.is_empty() {
        return out;
    }
    out.push(2);
    let mut at = 1u16;
    out.extend_from_slice(&at.to_be_bytes());
    for item in items {
        at += item.len() as u16;
        out.extend_from_slice(&at.to_be_bytes());
    }
    for item in items {
        out.extend_from_slice(item);
    }
    out
}

/// A DICT number always five bytes long, so that a DICT's length does
/// not depend on the offsets in it.
fn long(v: usize) -> Vec<u8> {
    let mut out = vec![29];
    out.extend_from_slice(&(v as u32).to_be_bytes());
    out
}

/// A Font DICT's Private DICT and local subroutines.
#[derive(Clone, Debug, Default)]
pub struct Dict {
    pub subrs: Vec<Vec<u8>>,
    pub default_width: i32,
    pub nominal_width: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// Each glyph's charstring; the first is `.notdef`.
    pub glyphs: Vec<Vec<u8>>,
    /// Name-keyed: the string (a standard one) of each glyph after the
    /// first. Left empty, glyph n is string n.
    pub sids: Vec<u16>,
    pub global_subrs: Vec<Vec<u8>>,
    /// One for a name-keyed font; a CID-keyed one's FDArray.
    pub fonts: Vec<Dict>,
    /// CID-keyed: each glyph's Font DICT (written as FDSelect format 3,
    /// or format 0 with `select_by_glyph`).
    pub select: Option<Vec<u8>>,
    pub select_by_glyph: bool,
}

fn private(dict: &Dict) -> Vec<u8> {
    let mut out = long(dict.default_width as u32 as usize);
    out.push(20);
    out.extend(long(dict.nominal_width as u32 as usize));
    out.push(21);
    if !dict.subrs.is_empty() {
        // The subroutines follow the DICT: their offset is its length.
        let length = out.len() + 6;
        out.extend(long(length));
        out.push(19);
    }
    out
}

/// A `CFF ` table.
pub fn cff(spec: &Spec) -> Vec<u8> {
    let glyphs = spec.glyphs.len();
    let cid = spec.select.is_some();
    let fonts: Vec<Dict> = if spec.fonts.is_empty() { vec![Dict::default()] } else { spec.fonts.clone() };
    let strings: Vec<Vec<u8>> = if cid { vec![b"Adobe".to_vec(), b"Identity".to_vec()] } else { Vec::new() };
    let charset: Vec<u8> = if cid {
        let mut c = vec![2, 0, 1];
        c.extend_from_slice(&(glyphs.saturating_sub(2) as u16).to_be_bytes());
        c
    } else {
        let mut c = vec![0];
        for glyph in 1..glyphs {
            c.extend_from_slice(&spec.sids.get(glyph - 1).copied().unwrap_or(glyph as u16).to_be_bytes());
        }
        c
    };
    let select: Vec<u8> = match &spec.select {
        Some(of) if spec.select_by_glyph => [vec![0], of.clone()].concat(),
        Some(of) => {
            let starts: Vec<usize> = (0..of.len()).filter(|&g| g == 0 || of[g] != of[g - 1]).collect();
            let mut s = vec![3];
            s.extend_from_slice(&(starts.len() as u16).to_be_bytes());
            for &g in &starts {
                s.extend_from_slice(&(g as u16).to_be_bytes());
                s.push(of[g]);
            }
            s.extend_from_slice(&(of.len() as u16).to_be_bytes());
            s
        }
        None => Vec::new(),
    };
    let charstrings = index_of(&spec.glyphs, false);
    let privates: Vec<Vec<u8>> = fonts.iter().map(|f| [private(f), if f.subrs.is_empty() { Vec::new() } else { index_of(&f.subrs, false) }].concat()).collect();
    let private_length = |f: &Dict| private(f).len();
    // The Top DICT with every offset at `places`: written twice, the
    // first time to learn its length.
    let top = |places: [usize; 5]| {
        let [charset_at, select_at, charstrings_at, array_at, private_at] = places;
        let mut t = Vec::new();
        if cid {
            t.extend([number(391), number(392), number(0), vec![12, 30]].concat());
            t.extend([long(glyphs), vec![12, 34]].concat());
        }
        t.extend([number(0), number(-250), number(1000), number(900), vec![5]].concat());
        t.extend([long(charset_at), vec![15]].concat());
        t.extend([long(charstrings_at), vec![17]].concat());
        if cid {
            t.extend([long(select_at), vec![12, 37], long(array_at), vec![12, 36]].concat());
        } else {
            t.extend([long(private_length(&fonts[0])), long(private_at), vec![18]].concat());
        }
        t
    };
    let mut out = vec![1, 0, 4, 2];
    out.extend(index_of(&[b"OTWCffSample".to_vec()], false));
    let after_top = out.len() + index_of(&[top([0; 5])], false).len() + index_of(&strings, false).len() + index_of(&spec.global_subrs, false).len();
    let charset_at = after_top;
    let select_at = charset_at + charset.len();
    let charstrings_at = select_at + select.len();
    let array_at = charstrings_at + charstrings.len();
    // A CID-keyed font's Font DICTs: each names its Private DICT.
    let font_dict = |length: usize, at: usize| [long(length), long(at), vec![18]].concat();
    let array_length = if cid { index_of(&fonts.iter().map(|_| font_dict(0, 0)).collect::<Vec<_>>(), false).len() } else { 0 };
    let private_at = array_at + array_length;
    out.extend(index_of(&[top([charset_at, select_at, charstrings_at, array_at, private_at])], false));
    out.extend(index_of(&strings, false));
    out.extend(index_of(&spec.global_subrs, false));
    out.extend(charset);
    out.extend(select);
    out.extend(charstrings);
    if cid {
        let mut at = private_at;
        let mut dicts = Vec::new();
        for (font, bytes) in fonts.iter().zip(&privates) {
            dicts.push(font_dict(private_length(font), at));
            at += bytes.len();
        }
        out.extend(index_of(&dicts, false));
    }
    for bytes in &privates {
        out.extend_from_slice(bytes);
    }
    out
}

fn u16s(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, c| {
        let mut word = [0u8; 4];
        word[..c.len()].copy_from_slice(c);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// An OpenType file around the outline table `outlines` (`tag`: `CFF ` or
/// `CFF2`), 1000 units to the em, ascent 800, descent 200: each glyph's
/// advance and left side bearing, the characters' glyphs (in character
/// order) and the family's name.
pub fn sfnt(tag: &[u8; 4], outlines: &[u8], metrics: &[(u16, i16)], cmap: &[(u16, u16)], family: &str) -> Vec<u8> {
    let glyphs = metrics.len() as u16;
    let widest = metrics.iter().map(|m| m.0).max().unwrap_or(0);
    let mut head = Vec::new();
    head.extend_from_slice(&[0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0x5F, 0x0F, 0x3C, 0xF5]);
    head.extend(u16s(&[3, 1000]));
    head.extend_from_slice(&[0; 16]);
    head.extend(u16s(&[0, (-250i16) as u16, 1000, 900, 0, 8, 2, 0, 0]));
    let mut hhea = vec![0, 1, 0, 0];
    hhea.extend(u16s(&[800, (-200i16) as u16, 90, widest, 0, 0, widest, 1, 0, 0, 0, 0, 0, 0, 0, glyphs]));
    let mut maxp = vec![0, 0, 0x50, 0];
    maxp.extend(u16s(&[glyphs]));
    let (first, last) = (cmap.first().map_or(0, |c| c.0), cmap.last().map_or(0, |c| c.0));
    let mut os2 = u16s(&[3, 500, 400, 5, 0, 650, 600, 0, 75, 650, 600, 0, 350, 50, 250, 0]);
    os2.extend_from_slice(&[0; 10]);
    os2.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    os2.extend_from_slice(b"OTW ");
    os2.extend(u16s(&[0x40, first, last, 800, (-200i16) as u16, 90, 800, 200]));
    os2.extend_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
    os2.extend(u16s(&[500, 700, 0, 32, 0]));
    let hmtx: Vec<u8> = metrics.iter().flat_map(|&(advance, lsb)| [advance.to_be_bytes(), lsb.to_be_bytes()].concat()).collect();
    // A format 4 subtable with a segment for each character.
    let segments = cmap.len() as u16 + 1;
    let log = 15 - segments.leading_zeros() as u16;
    let mut sub = u16s(&[4, 16 + 8 * segments, 0, segments * 2, 2 << log, log, segments * 2 - (2 << log)]);
    sub.extend(u16s(&cmap.iter().map(|c| c.0).chain([0xFFFF]).collect::<Vec<_>>()));
    sub.extend(u16s(&[0]));
    sub.extend(u16s(&cmap.iter().map(|c| c.0).chain([0xFFFF]).collect::<Vec<_>>()));
    sub.extend(u16s(&cmap.iter().map(|c| c.1.wrapping_sub(c.0)).chain([1]).collect::<Vec<_>>()));
    sub.extend(u16s(&vec![0; segments as usize]));
    let mut cmap_table = u16s(&[0, 1, 3, 1, 0, 12]);
    cmap_table.extend(sub);
    let postscript: String = family.chars().filter(|c| !c.is_whitespace()).collect();
    let names: [(u16, String); 6] =
        [(1, family.into()), (2, "Regular".into()), (3, format!("OTW:{family}")), (4, family.into()), (5, "Version 1.000".into()), (6, postscript)];
    let mut name = u16s(&[0, names.len() as u16, 6 + 12 * names.len() as u16]);
    let mut strings = Vec::new();
    for (id, text) in &names {
        let bytes: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        name.extend(u16s(&[3, 1, 0x409, *id, bytes.len() as u16, strings.len() as u16]));
        strings.extend(bytes);
    }
    name.extend(strings);
    let mut post = vec![0, 3, 0, 0, 0, 0, 0, 0];
    post.extend(u16s(&[(-100i16) as u16, 50]));
    post.extend_from_slice(&[0; 20]);
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*tag, outlines.to_vec()),
        (*b"OS/2", os2),
        (*b"cmap", cmap_table),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"maxp", maxp),
        (*b"name", name),
        (*b"post", post),
    ];
    tables.sort_by_key(|t| t.0);
    let count = tables.len() as u16;
    let log = 15 - count.leading_zeros() as u16;
    let mut out = b"OTTO".to_vec();
    out.extend(u16s(&[count, 16 << log, log, count * 16 - (16 << log)]));
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, bytes) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(bytes).to_be_bytes());
        out.extend_from_slice(&(at as u32).to_be_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        body.extend_from_slice(bytes);
        body.resize(body.len().next_multiple_of(4), 0);
        at = 12 + 16 * tables.len() + body.len();
    }
    out.extend(body);
    // head's checkSumAdjustment makes the whole file sum to 0xB1B0AFBA.
    let head_at = tables.iter().position(|t| &t.0 == b"head").map(|i| 12 + 16 * i + 8).map(|record| u32::from_be_bytes([out[record], out[record + 1], out[record + 2], out[record + 3]]) as usize);
    if let Some(head_at) = head_at {
        let adjustment = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    out
}

/// A collection (`ttcf`) of whole font files, each moved to its place.
pub fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"ttcf".to_vec();
    out.extend_from_slice(&[0, 1, 0, 0]);
    out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
    let mut at = 12 + 4 * fonts.len();
    for font in fonts {
        out.extend_from_slice(&(at as u32).to_be_bytes());
        at += font.len().next_multiple_of(4);
    }
    for font in fonts {
        let base = out.len() as u32;
        let mut moved = font.clone();
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        for record in (0..count).map(|i| 12 + 16 * i + 8) {
            let offset = u32::from_be_bytes([font[record], font[record + 1], font[record + 2], font[record + 3]]);
            moved[record..record + 4].copy_from_slice(&(offset + base).to_be_bytes());
        }
        moved.resize(moved.len().next_multiple_of(4), 0);
        out.extend(moved);
    }
    out
}

/// The sample font's glyphs: the charstring, the advance width it names
/// and the left side bearing `hmtx` gives it, and its character.
/// Private DICT: default width 500, nominal width 600.
pub const SAMPLE_GLYPHS: [(&str, u16, i16, u16); 8] = [
    // .notdef: a box and its counter, by rmoveto, hlineto and vlineto
    // (each in its alternating form).
    ("100 0 rmoveto 300 700 -300 hlineto 50 -650 rmoveto 600 200 -600 vlineto endchar", 500, 100, 0),
    // A: lines, the width before rmoveto.
    ("100 0 0 rmoveto 100 hlineto 200 500 rlineto 200 -500 rlineto 100 hlineto -300 700 rlineto endchar", 700, 0, 0x41),
    // B: every curve operator once.
    (
        "50 0 rmoveto 100 0 100 50 50 100 rrcurveto 50 30 60 80 hvcurveto 70 -40 60 -60 vhcurveto -60 -40 20 -50 hhcurveto \
         60 -30 40 50 vvcurveto -20 30 -30 20 -20 -10 -10 -100 rcurveline 10 -200 5 -100 10 -100 5 -130 rlinecurve endchar",
        500,
        20,
        0x42,
    ),
    // C: the four flex forms, the width before hmoveto.
    (
        "-50 100 hmoveto 50 50 20 50 50 50 50 hflex 0 100 rlineto -20 30 -30 20 -50 0 -50 0 -30 -20 -20 -30 50 flex 0 100 rlineto \
         30 20 30 10 40 40 30 -10 30 hflex1 0 100 rlineto -30 20 -30 10 -40 0 -40 0 -30 -10 -130 flex1 endchar",
        550,
        100,
        0x43,
    ),
    // D: stem hints and masks passed over, a local subroutine, and a
    // global one that calls another.
    ("0 50 hstemhm 100 50 hintmask #c0 cntrmask #80 100 0 rmoveto -107 callsubr hintmask #40 -107 callgsubr endchar", 500, 100, 0x44),
    // Aacute: `endchar`'s accented letter, A with the acute 100 higher.
    ("100 0 100 65 194 endchar", 700, 0, 0xC1),
    // acute.
    ("300 600 rmoveto 100 hlineto -50 100 rlineto endchar", 500, 300, 0xB4),
    // space: the width alone.
    ("-350 endchar", 250, 0, 0x20),
];

/// The sample font's `CFF ` table.
pub fn sample_cff() -> Vec<u8> {
    cff(&Spec {
        glyphs: SAMPLE_GLYPHS.iter().map(|g| charstring(g.0)).collect(),
        // A, B, C, D, Aacute, acute, space.
        sids: vec![34, 35, 36, 37, 171, 125, 1],
        global_subrs: vec![charstring("300 vlineto -106 callgsubr return"), charstring("-200 hlineto return")],
        fonts: vec![Dict { subrs: vec![charstring("200 hlineto return")], default_width: 500, nominal_width: 600 }],
        ..Spec::default()
    })
}

pub const SAMPLE_FAMILY: &str = "OTW Cff Sample";

/// The sample font: `SAMPLE_GLYPHS` as an `.otf` file's bytes.
pub fn sample() -> Vec<u8> {
    let metrics: Vec<(u16, i16)> = SAMPLE_GLYPHS.iter().map(|g| (g.1, g.2)).collect();
    let mut cmap: Vec<(u16, u16)> = SAMPLE_GLYPHS.iter().enumerate().filter(|(_, g)| g.3 != 0).map(|(i, g)| (g.3, i as u16)).collect();
    cmap.sort();
    sfnt(b"CFF ", &sample_cff(), &metrics, &cmap, SAMPLE_FAMILY)
}
