//! Font files that lie (#2473): every table count, offset and program a
//! font can state wrongly, read, described, drawn and measured without a
//! panic (tests run with overflow checks) and in bounded work. The fonts
//! are made here from `installed::testing`'s and `fontvar::test_font`'s
//! small ones, and most would not pass `limits::sound`: the reader is
//! asked anyway.

use super::installed::{testing, Refusal};
use super::*;
use crate::win32::fontvar::test_font;
use crate::win32::gdi::{DcAttrs, LogFont};
use crate::win32::ttfont::{self, Font, State};

fn be(values: &[u16]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn small() -> Vec<u8> {
    testing::font("Probe Sans", "Regular", false, &[])
}

/// `font`'s table `tag` with the 16-bit value at `at` replaced.
fn with_word(font: &[u8], tag: &str, at: usize, value: u16) -> Vec<u8> {
    let mut table = testing::table(font, tag);
    table[at..at + 2].copy_from_slice(&value.to_be_bytes());
    testing::with_tables(font, &[(tag, table)])
}

/// `small` with these glyphs (glyph 0 empty, then `glyphs`).
fn with_glyphs(glyphs: &[Vec<u8>]) -> Vec<u8> {
    let font = small();
    let (mut glyf, mut loca) = (Vec::new(), vec![0u32, 0]);
    for glyph in glyphs {
        glyf.extend_from_slice(glyph);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        loca.push(glyf.len() as u32);
    }
    let count = (glyphs.len() + 1) as u16;
    let font = testing::with_tables(&font, &[("glyf", glyf), ("loca", loca.iter().flat_map(|v| v.to_be_bytes()).collect())]);
    with_word(&with_word(&font, "maxp", 4, count), "head", 50, 1)
}

/// A composite glyph of these components, each at (`dx`, 0).
fn composite(components: &[u16], dx: i16) -> Vec<u8> {
    let mut out = be(&[0xFFFF, 0, 0, 500, 700]);
    for (k, &glyph) in components.iter().enumerate() {
        let more = if k + 1 < components.len() { 0x20 } else { 0 };
        out.extend(be(&[0x0003 | more, glyph, dx as u16, 0]));
    }
    out
}

fn faces(bytes: &[u8]) -> Vec<(Face, Arc<FaceData>)> {
    let data = Arc::new(bytes.to_vec());
    let mut out = Vec::new();
    // (Not `limits::faces`: the reader is asked whatever the gate says.)
    let count = if data.starts_with(b"ttcf") { be32(&data, 8).min(64) as usize } else { 1 };
    for index in 0..count {
        let offset = if data.starts_with(b"ttcf") { be32(&data, 12 + index * 4) as usize } else { 0 };
        for face in describe_all(&data, usize::MAX, offset, index as u32) {
            let parsed = FaceData::parse(data.clone(), index as u32).at(&face.instance);
            out.push((face, Arc::new(parsed)));
        }
    }
    out
}

/// The font of a family in `state` at a LOGFONT's height, width and
/// quality.
fn realized(state: &State, family: &str, (height, width, quality): (i32, i32, u8)) -> (LogFont, Option<Font>) {
    let lf = LogFont {
        height,
        width,
        escapement: 0,
        weight: 400,
        italic: false,
        underline: false,
        strike: false,
        charset: 1,
        pitch: 0,
        quality,
        orientation: 0,
        out_precision: 0,
        clip_precision: 0,
        face: family.as_bytes().to_vec(),
    };
    let font = Font::realize_in(&FontDb::load(&[]), state, &lf);
    (lf, font)
}

/// Everything OTW does with a font, done with this one: checked, listed,
/// its glyphs outlined, drawn and measured, text laid out in it. In how
/// many sizes text was laid out in it.
fn exercise(bytes: &[u8]) -> usize {
    let _ = installed::check(bytes);
    let _ = limits::sound(bytes);
    // (Read though it may describe no face.)
    let raw = FaceData::parse(Arc::new(bytes.to_vec()), 0);
    let count = raw.glyph_count();
    let glyphs: Vec<u16> = (0..count.min(24)).chain([count.saturating_sub(1), count, 0xFFFF]).map(|g| g as u16).collect();
    for &glyph in &glyphs {
        let _ = (raw.outline(glyph), raw.horizontal(glyph), raw.vertical(glyph), raw.bounds(glyph), raw.glyph_metrics(glyph));
        let _ = (raw.outline_at(glyph, &[1.0]), raw.glyph_metrics_at(glyph, &[-1.0]));
        let _ = (raw.cff_width(glyph), raw.outline_in_64ths(glyph, 16), ttfont::glyph_figures(&raw, glyph, &[], |x, y| (x, y)));
    }
    let faces = faces(bytes);
    let Some((first, _)) = faces.first() else { return 0 };
    let family = first.win_family.clone();
    for (_, data) in faces.iter().take(3) {
        for &glyph in &glyphs {
            let _ = (data.outline(glyph), data.glyph_metrics(glyph));
        }
        let _ = render(data, &[(1, 0.0, 12.0), (2, 9.5, 12.0)], [0.012, 0.0, 0.0, 0.012]);
    }
    let mut state = State::default();
    state.add_file_faces("hostile.ttf", true, faces);
    let db = FontDb::load(&[]);
    let mut laid_out = 0;
    for size in [(-12, 0, 5), (-13, 0, 3), (40, 9, 4)] {
        let (lf, Some(font)) = realized(&state, &family, size) else { continue };
        let _ = (font.text_metrics(), font.outline_text_metrics(true, true), font.kerning_pairs(true), font.min_side_bearings());
        for &glyph in &glyphs[..glyphs.len().min(4)] {
            let _ = (font.advance(glyph), font.device_advance(glyph), font.abc(glyph), font.glyph_metrics(glyph, None, true));
            let _ = (font.pixels(glyph, 1, (0, 0)), font.subpixels(glyph, (0, 0)));
            let _ = [false, true].map(|cubic| font.cff_native(glyph, None, (false, false), cubic));
        }
        let text: Vec<u16> = "AbA A".encode_utf16().collect();
        let linked = ttfont::link_text(&db, &state, &lf, &font, &text);
        let widths = ttfont::unit_advances(&linked, &DcAttrs::default(), &text);
        assert_eq!(widths.len(), text.len());
        let _ = ttfont::layout_linked(&linked.fonts, &DcAttrs::default(), 0, 0, &linked.glyphs, None, false);
        laid_out += 1;
    }
    laid_out
}

#[test]
fn the_fonts_the_lies_are_made_from_are_drawn() {
    for font in [small(), hinted(), test_font::full_variable_font(), testing::collection(&[small(), hinted()])] {
        assert_eq!(exercise(&font), 3);
        assert!(!FaceData::parse(Arc::new(font), 0).outline(1).is_empty());
    }
    let hinted = FaceData::parse(Arc::new(hinted()), 0);
    assert!(hinted.hinted_outline(16, 1, crate::win32::tthint::Mode::BlackAndWhite).is_some());
}

/// A seeded generator (xorshift), so a failure is the same every run.
struct Seeded(u64);

impl Seeded {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// `small` with programs that move its points and fit its glyph.
fn hinted() -> Vec<u8> {
    let font = small();
    let mut glyph = testing::table(&font, "glyf");
    // SVTCA[y], MDAP[rnd] 0, MIRP to 1 by control value 0, IUP both ways.
    let program = [0x00, 0xB0, 0, 0x2F, 0xB1, 1, 0, 0xED, 0x30, 0x31];
    glyph.splice(12..14, [&(program.len() as u16).to_be_bytes()[..], &program].concat());
    glyph.resize(glyph.len().next_multiple_of(2), 0);
    let mut maxp = testing::table(&font, "maxp");
    maxp[14..32].copy_from_slice(&be(&[2, 4, 8, 8, 0, 64, 64, 1, 1]));
    let loca = be(&[0, 0, (glyph.len() / 2) as u16]);
    // fpgm: function 0 does nothing; prep: SCANCTRL, WCVTP.
    let fpgm = vec![0xB0, 0, 0x2C, 0x2D];
    let prep = vec![0xB1, 1, 0xFF, 0x85, 0xB1, 0, 64, 0x44];
    testing::with_tables(&font, &[("glyf", glyph), ("loca", loca), ("maxp", maxp), ("fpgm", fpgm), ("prep", prep), ("cvt ", be(&[700, 0]))])
}

/// Where `font`'s table `tag` is in the file.
fn place(font: &[u8], tag: &[u8; 4]) -> std::ops::Range<usize> {
    table_directory(font, 0).get(tag).map_or(0..0, |&(at, length)| at..at + length)
}

#[test]
fn an_em_of_any_size_is_described() {
    // A font without OS/2: its capitals are seven tenths of the em.
    let bare = |em: u16| with_word(&small(), "head", 18, em);
    for (em, capitals) in [(9362, 6553), (9363, 6554), (16384, 11468), (0xFFFF, 45874)] {
        let font = bare(em);
        assert_eq!(faces(&font)[0].0.cap_height, capitals, "{em}");
        exercise(&font);
    }
    for em in [0, 1, 15, 16, 0x7FFF, 0x8000] {
        exercise(&bare(em));
    }
    // Only an em the format allows passes the gate.
    for (em, passes) in [(0, false), (15, false), (16, true), (9363, true), (16384, true), (16385, false), (0xFFFF, false)] {
        assert_eq!(limits::sound(&bare(em)).is_ok(), passes, "{em}");
        assert_eq!(installed::check(&bare(em)).is_ok_and(|f| f.drawable), passes, "{em}");
    }
}

#[test]
fn counts_that_lie_give_empty_glyphs() {
    let font = small();
    for count in [0, 1, 3, 0xFFFF] {
        exercise(&with_word(&font, "maxp", 4, count));
        exercise(&with_word(&font, "hhea", 34, count));
    }
    let many = with_word(&font, "maxp", 4, 0xFFFF);
    let face = FaceData::parse(Arc::new(many), 0);
    assert_eq!(face.glyph_count(), 0xFFFF);
    assert!(!face.outline(1).is_empty() && face.outline(0xFFFE).is_empty());
}

#[test]
fn glyph_offsets_out_of_order_or_past_the_table_are_empty_glyphs() {
    for loca in [vec![0, 0x20, 0x10], vec![0, 0xFFFF, 0xFFFF], vec![0, 0x7000, 0xFFFF], vec![5, 5, 0]] {
        let font = testing::with_tables(&small(), &[("loca", be(&loca))]);
        assert!(FaceData::parse(Arc::new(font.clone()), 0).outline(1).is_empty(), "{loca:?}");
        exercise(&font);
    }
    // No offsets, or not all.
    for loca in [vec![], be(&[0])] {
        exercise(&testing::with_tables(&small(), &[("loca", loca)]));
    }
}

#[test]
fn composite_glyphs_that_never_end_are_not_drawn() {
    let triangle = testing::table(&small(), "glyf");
    let outline = |font: &[u8], glyph: u16| FaceData::parse(Arc::new(font.to_vec()), 0).outline(glyph);
    // An honest one, twice the triangle.
    let honest = with_glyphs(&[triangle.clone(), composite(&[1, 1], 10)]);
    assert_eq!((outline(&honest, 1).len(), outline(&honest, 2).len()), (1, 2));
    exercise(&honest);
    // Of itself, and two of each other.
    for font in [with_glyphs(&[composite(&[1], 1)]), with_glyphs(&[composite(&[2], 0), composite(&[1], 0)])] {
        assert!(outline(&font, 1).is_empty());
        exercise(&font);
    }
    // A chain: glyph n of two hundred of glyph n - 1. Each step is small,
    // the whole is not.
    let mut chain = vec![triangle];
    for below in 1..8u16 {
        chain.push(composite(&[below; 200], 0x7FFF));
    }
    let font = with_glyphs(&chain);
    assert_eq!(outline(&font, 2).len(), 200);
    assert!(outline(&font, 8).is_empty());
    exercise(&font);
    // Components of glyphs there are none of.
    exercise(&with_glyphs(&[composite(&[0xFFFF, 9, 0], i16::MIN)]));
}

#[test]
fn contours_that_lie_are_not_drawn() {
    let header = [1, 0, 0, 500, 700];
    let glyph = |contours: u16, rest: &[u16]| {
        let mut out = be(&header);
        out[..2].copy_from_slice(&contours.to_be_bytes());
        out.extend(be(rest));
        out
    };
    let cases = [
        // A contour of 65,536 points in no bytes; ends that descend; more
        // contours than bytes; a program longer than the glyph; no points.
        glyph(1, &[0xFFFF, 0]),
        glyph(3, &[5, 2, 9, 0, 0x0101, 0x0101]),
        glyph(3, &[0xFFFF, 0, 0xFFFF, 0]),
        glyph(0x7FFF, &[0]),
        glyph(1, &[2, 0xFFFF, 0x0101]),
        glyph(1, &[]),
        // Flags repeated past the last point.
        glyph(1, &[2, 0, 0x09FF, 0x09FF, 0x09FF]),
    ];
    for case in cases {
        let font = with_glyphs(&[case.clone()]);
        exercise(&font);
        let outline = FaceData::parse(Arc::new(font), 0).outline(1);
        assert!(outline.iter().map(Vec::len).sum::<usize>() <= 0x1_0000, "{case:?}");
    }
    // Points as far apart as the numbers go, each step added to the last.
    let mut far = be(&[1, 0x8000, 0x8000, 0x7FFF, 0x7FFF, 63, 0]);
    far.extend([1; 64]);
    far.extend(be(&[0x7FFF; 128]));
    exercise(&with_glyphs(&[far]));
}

/// A `cmap` of one subtable, Windows Unicode.
fn cmap(subtable: &[u8]) -> Vec<u8> {
    let mut out = be(&[0, 1, 3, 10, 0, 12]);
    out.extend_from_slice(subtable);
    out
}

#[test]
fn character_maps_that_lie_are_read_in_bounded_work() {
    // Format 4: segments that end before they start, all the characters
    // again and again, glyph offsets past the table, and more segments
    // than bytes.
    let format4 = |segments: &[(u16, u16, u16, u16)], count: u16| {
        let mut out = be(&[4, 0xFFFF, 0, count.wrapping_mul(2), 0, 0, 0]);
        out.extend(segments.iter().flat_map(|s| s.1.to_be_bytes()));
        out.extend([0, 0]);
        for field in [0, 2, 3] {
            out.extend(segments.iter().flat_map(|s| [s.0, s.1, s.2, s.3][field].to_be_bytes()));
        }
        out
    };
    let whole = vec![(0, 0xFFFF, 1, 0); 600];
    for (segments, count) in [
        (vec![(0x50, 0x41, 0, 0), (0xFFFF, 0xFFFF, 1, 0)], 2),
        (vec![(0x41, 0x5A, 0xFFFF, 0xFFFF), (0xFFFF, 0xFFFF, 1, 0xFFFE)], 2),
        (whole.clone(), 600),
        (whole, 0x7FFF),
    ] {
        exercise(&testing::with_tables(&small(), &[("cmap", cmap(&format4(&segments, count)))]));
    }
    // Format 12: groups of every number there is.
    let format12 = |groups: &[[u32; 3]], count: u32| {
        let mut out = be(&[12, 0]);
        out.extend([0xFFFF_FFFF, 0, count].iter().flat_map(|v: &u32| v.to_be_bytes()));
        out.extend(groups.iter().flatten().flat_map(|v| v.to_be_bytes()));
        out
    };
    for (groups, count) in [
        (vec![[0, u32::MAX, u32::MAX]; 300], 300),
        (vec![[0, u32::MAX, 0]; 3], u32::MAX),
        (vec![[u32::MAX - 1, u32::MAX, 1], [0x41, 0x40, 1], [0x10_FFFF, 0x11_0005, 1]], 3),
    ] {
        let font = testing::with_tables(&small(), &[("cmap", cmap(&format12(&groups, count)))]);
        let face = FaceData::parse(Arc::new(font.clone()), 0);
        assert!(face.characters().keys().all(|&c| c <= 0x10_FFFF));
        exercise(&font);
    }
    // A subtable past the table, and more subtables than bytes.
    let mut past = cmap(&[]);
    past[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    past[2..4].copy_from_slice(&[0xFF, 0xFF]);
    exercise(&testing::with_tables(&small(), &[("cmap", past)]));
}

#[test]
fn names_outside_their_table_are_no_names() {
    let font = small();
    let table = testing::table(&font, "name");
    // The family's record (the second) says its text is elsewhere: the
    // font has no family name, and is no font to list.
    for (at, value) in [(8, 0xFFFF), (10, 0xFFFF)] {
        let bad = with_word(&font, "name", 6 + 12 + at, value);
        assert!(faces(&bad).is_empty());
        exercise(&bad);
    }
    // Another record of the same name that points outside does not hide
    // the good one.
    let mut two = be(&[0, 7, 6 + 12 * 7, 3, 1, 0x409, 1, 20, 0xFFFF]);
    two.extend_from_slice(&table[6..]);
    let two = testing::with_tables(&font, &[("name", two)]);
    assert_eq!(faces(&two)[0].0.win_family, "Probe Sans");
    // More records than bytes; storage past the table; no table to speak of.
    exercise(&with_word(&font, "name", 2, 0xFFFF));
    exercise(&with_word(&font, "name", 4, 0xFFFF));
    exercise(&testing::with_tables(&font, &[("name", vec![0])]));
}

#[test]
fn a_table_directory_that_lies_does_not_pass() {
    let font = small();
    let entry = |k: usize, field: usize| 12 + 16 * k + field;
    for k in 0..8 {
        for (field, value) in [(8, u32::MAX), (12, u32::MAX), (8, 0x7FFF_FFFF), (12, 0x7FFF_FFFF)] {
            let mut bad = font.clone();
            bad[entry(k, field)..entry(k, field) + 4].copy_from_slice(&value.to_be_bytes());
            assert_eq!(limits::sound(&bad), Err(Refusal::Damaged));
            exercise(&bad);
        }
        // Every table where the first is.
        let mut same = font.clone();
        same.copy_within(entry(0, 8)..entry(0, 16), entry(k, 8));
        exercise(&same);
    }
    let mut many = font.clone();
    many[4..6].copy_from_slice(&[0xFF, 0xFF]);
    assert_eq!(limits::sound(&many), Err(Refusal::Damaged));
    exercise(&many);
    // A collection of more faces than bytes, and of itself.
    let mut many = testing::collection(&[font.clone()]);
    many[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
    exercise(&many);
    let mut itself = testing::collection(&[font]);
    itself[12..16].copy_from_slice(&[0; 4]);
    assert!(limits::sound(&itself).is_err());
    exercise(&itself);
}

#[test]
fn programs_that_never_end_or_move_points_away_draw_nothing_or_something() {
    let font = hinted();
    exercise(&font);
    let tables: [(&str, Vec<Vec<u8>>); 2] = [
        (
            "prep",
            vec![
                // Jump back to the start; a loop count of 32,767 for
                // FLIPPT; no operands at all; values past the control
                // values; a function that calls itself.
                vec![0xB8, 0xFF, 0xFD, 0x1C],
                vec![0xB8, 0x7F, 0xFF, 0x17, 0x80],
                vec![0x60, 0x61, 0x62, 0x63, 0x64, 0x26, 0x25],
                vec![0xB9, 0x7F, 0xFF, 0x7F, 0xFF, 0x44, 0xB8, 0x7F, 0xFF, 0x45],
                vec![0xB0, 0, 0x2B],
                // The largest numbers there are, multiplied and rounded.
                vec![0xB9, 0x7F, 0xFF, 0x7F, 0xFF, 0x63, 0x20, 0x63, 0x20, 0x63, 0x68, 0x65, 0x1D],
                vec![0xB9, 0x80, 0, 0x7F, 0xFF, 0x63, 0x20, 0x63, 0x65, 0x64, 0x1A],
            ],
        ),
        ("fpgm", vec![vec![0xB0, 0, 0x2C, 0xB0, 0, 0x2B, 0x2D], vec![0xB0, 0, 0x2C], vec![0x2C; 9]]),
    ];
    for (tag, programs) in tables {
        for program in programs {
            exercise(&testing::with_tables(&font, &[(tag, program)]));
        }
    }
}

/// Fonts the reader would describe, and the gate does not let in: an em
/// of 8 units, a table past the end, a collection with such a face.
fn unsound() -> [Vec<u8>; 3] {
    let em = with_word(&small(), "head", 18, 8);
    let mut past = small();
    let end = past.len();
    // (hmtx, the fifth table: its length.)
    past[12 + 16 * 4 + 12..][..4].copy_from_slice(&(end as u32).to_be_bytes());
    let pair = testing::collection(&[small(), em.clone()]);
    [em, past, pair]
}

#[test]
fn every_way_a_font_comes_in_passes_the_same_checks() {
    use crate::win32::{crt, nt6::testing::Sparse, registry, GuestMemory};
    let drive = crt::TestDir::drive("fonts-gate");
    let ctx = crate::win32::ApiContext::default();
    let mut memory = Sparse::new(4);
    let mut call = |name: &str, bytes: &[u8], args: &[u32]| {
        let _ = memory.write_bytes(0x1_0000, bytes);
        ttfont::dispatch(&ctx, &mut memory, name, args).expect("a font call").value
    };
    std::fs::create_dir_all(drive.join("App")).unwrap();
    std::fs::create_dir_all(drive.join("WINDOWS/Fonts")).unwrap();
    for (k, bad) in unsound().into_iter().chain([small()]).enumerate() {
        let good = k == 3;
        assert!(!faces(&bad).is_empty(), "{k}: the reader itself describes it");
        std::fs::write(drive.join("App/own.ttf"), &bad).unwrap();
        // The program's own: from its memory and from a file.
        assert_eq!(call("AddFontMemResourceEx", &bad, &[0x1_0000, bad.len() as u32, 0, 0x100]) != 0, good, "{k}");
        assert_eq!(call("AddFontResourceExA", b"C:\\App\\own.ttf\0", &[0x1_0000, 0x10, 0]), u32::from(good), "{k}");
        // DirectWrite's loaders: the file is there, with no faces.
        let db = FontDb::from_bytes(vec![("own.ttf".into(), Arc::new(bad.clone()))]);
        assert_eq!((db.files.len(), db.faces.is_empty(), db.families.is_empty()), (1, !good, !good), "{k}");
        // The folders of the start.
        let db = FontDb::load(&[drive.join("App")]);
        assert_eq!(db.faces.iter().any(|f| f.family == "Probe Sans"), good, "{k}");
        // The registry's and the fonts folder's, at a start.
        std::fs::write(drive.join("WINDOWS/Fonts/setup.ttf"), &bad).unwrap();
        registry::set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Fonts", "Probe Sans (TrueType)", 1, b"C:\\App\\own.ttf");
        assert_eq!(installed::load(None, false), good, "{k}");
        assert_eq!(super::db().family_index("Probe Sans").is_some(), good, "{k}");
    }
}

#[test]
fn every_header_byte_at_its_worst_is_read_without_a_panic() {
    let fonts = [small(), hinted(), test_font::full_variable_font()];
    for font in &fonts {
        let directory = 0..12 + 16 * be16(font, 4) as usize;
        let mut places: Vec<usize> = directory.collect();
        for tag in [b"head", b"maxp", b"hhea", b"loca", b"hmtx"] {
            places.extend(place(font, tag));
        }
        for at in places {
            for worst in [0x00, 0x7F, 0x80, 0xFF] {
                if font[at] != worst {
                    let mut bad = font.clone();
                    bad[at] = worst;
                    exercise(&bad);
                }
            }
        }
    }
}

#[test]
fn fonts_changed_at_random_are_read_without_a_panic() {
    let fonts = [small(), hinted(), test_font::full_variable_font(), testing::collection(&[small(), hinted()])];
    let mut random = Seeded(0x2473_2475_0BAD_F047);
    for round in 0..600 {
        let mut font = fonts[round % fonts.len()].clone();
        for _ in 0..1 + random.below(6) {
            let at = random.below(font.len());
            let bytes = random.next().to_be_bytes();
            let worst = [0x00, 0x7F, 0x80, 0xFF][random.below(4)];
            for (k, byte) in font[at..].iter_mut().take(1 + random.below(4)).enumerate() {
                *byte = if bytes[7] & 1 == 0 { bytes[k] } else { worst };
            }
        }
        if round % 5 == 0 {
            font.truncate(random.below(font.len()));
        }
        exercise(&font);
    }
}

#[test]
fn random_programs_and_variations_are_read_without_a_panic() {
    let mut random = Seeded(0x5EED_0000_2473);
    let hinted = hinted();
    for _ in 0..200 {
        let mut program = |length: usize| -> Vec<u8> { (0..length).map(|_| (random.next() >> 32) as u8).collect() };
        let (prep, fpgm, cvt) = (program(48), program(24), program(16));
        exercise(&testing::with_tables(&hinted, &[("prep", prep), ("fpgm", fpgm), ("cvt ", cvt)]));
    }
    // The tables that vary a font, a few bytes of each changed.
    let variable = test_font::full_variable_font();
    let tags = [b"fvar", b"gvar", b"MVAR", b"VVAR", b"STAT", b"glyf", b"vmtx"];
    for round in 0..350 {
        let mut font = variable.clone();
        let place = place(&font, tags[round % tags.len()]);
        for _ in 0..3 {
            let at = place.start + random.below(place.len());
            font[at] = [0x00, 0x01, 0x7F, 0x80, 0xFF, 0x40][random.below(6)];
        }
        exercise(&font);
    }
}

// ── CFF outlines ─────────────────────────────────────────────────────────

use super::cff::build::{self, charstring, Dict, Spec};
use super::cff::Cff;

/// `small` with PostScript outlines: this `CFF ` table and as many glyphs.
fn with_cff(table: Vec<u8>, glyphs: u16) -> Vec<u8> {
    let font = testing::with_tables(&testing::font("Probe Sans", "Regular", true, &[]), &[("CFF ", table)]);
    with_word(&font, "maxp", 4, glyphs)
}

/// The font whose glyph 1 is `glyph`, beside these global subroutines.
fn drawing(glyph: Vec<u8>, global: &[&str]) -> Vec<u8> {
    let glyphs = vec![charstring("endchar"), glyph];
    with_cff(build::cff(&Spec { glyphs, global_subrs: global.iter().map(|g| charstring(g)).collect(), ..Spec::default() }), 2)
}

/// A CID-keyed font: two Font DICTs with a subroutine each, chosen by
/// ranges or glyph by glyph.
fn cid_keyed(select_by_glyph: bool) -> Vec<u8> {
    let dict = |text: &str| Dict { subrs: vec![charstring(text)], default_width: 400, nominal_width: 100 };
    let glyphs = ["endchar", "0 0 rmoveto -107 callsubr endchar", "7 0 0 rmoveto -107 callsubr endchar"].map(charstring).to_vec();
    let fonts = vec![dict("300 hlineto 300 vlineto return"), dict("200 vlineto 200 hlineto return")];
    with_cff(build::cff(&Spec { glyphs, fonts, select: Some(vec![0, 0, 1]), select_by_glyph, ..Spec::default() }), 3)
}

/// The default instance of a `CFF2` font.
fn cff2() -> Vec<u8> {
    let table = cff::tests::cff2(&["", "100 200 10 20 30 40 2 blend rmoveto 50 hlineto 60 1 2 1 blend vlineto"]);
    build::sfnt(b"CFF2", &table, &[(500, 0), (640, 100)], &[(0x41, 1)], "Probe Sans")
}

fn cff_fonts() -> [Vec<u8>; 5] {
    [testing::font("Probe Sans", "Regular", true, &[]), build::sample(), cid_keyed(false), cid_keyed(true), cff2()]
}

/// Glyph 1 as each of its readers has it, none of which draws what
/// another refuses: how many contours.
fn contours_of_glyph_1(font: &[u8]) -> usize {
    let face = FaceData::parse(Arc::new(font.to_vec()), 0);
    assert!(face.is_cff());
    let drawn = face.outline(1).len();
    assert_eq!((face.cubic_outline(1).unwrap().len(), face.outline_in_64ths(1, 16).len(), face.bounds(1) != (0, 0, 0, 0)), (drawn, drawn, drawn > 0));
    drawn
}

#[test]
fn the_cff_fonts_the_lies_are_made_from_pass_and_are_drawn() {
    for font in cff_fonts().into_iter().chain([testing::collection(&cff_fonts()[..2])]) {
        assert!(limits::sound(&font).unwrap().iter().all(|face| face.postscript));
        let checked = installed::check(&font).unwrap();
        assert!(checked.postscript && checked.drawable);
        assert_eq!(exercise(&font), 3);
        assert_eq!(contours_of_glyph_1(&font), 1);
    }
}

#[test]
fn every_byte_of_a_cff_table_at_its_worst_is_read_without_a_panic() {
    // The header, the INDEXes, the DICTs, the charset, FDSelect, the
    // subroutines and the charstrings.
    for font in &cff_fonts() {
        let places = place(font, b"CFF ").chain(place(font, b"CFF2"));
        for at in places {
            for worst in [0x00, 0x01, 0x7F, 0x80, 0xFF] {
                if font[at] != worst {
                    let mut bad = font.clone();
                    bad[at] = worst;
                    exercise(&bad);
                }
            }
        }
    }
}

#[test]
fn a_cff_table_cut_short_is_read_without_a_panic() {
    for font in &cff_fonts() {
        let tag = if font.windows(4).any(|w| w == b"CFF2") { "CFF2" } else { "CFF " };
        let table = testing::table(font, tag);
        for length in (0..table.len()).step_by(3) {
            exercise(&testing::with_tables(font, &[(tag, table[..length].to_vec())]));
        }
    }
}

/// A charstring that leaves infinity on the stack: 32767 squared until it
/// is past the largest number.
const INFINITY: &str = "32767 dup mul dup mul dup mul dup mul";

#[test]
fn charstring_numbers_that_are_none_draw_nothing() {
    let square = "0 0 rmoveto 9 hlineto 9 vlineto endchar";
    assert_eq!(contours_of_glyph_1(&drawing(charstring(square), &["return"])), 1);
    for start in [
        // A subroutine's number, how far down the stack to look, where to
        // keep a number, how many to turn round, and that many that are
        // no number at all: infinity less itself.
        format!("{INFINITY} callgsubr"),
        format!("{INFINITY} neg callgsubr"),
        format!("1 2 {INFINITY} index drop"),
        format!("1 {INFINITY} put"),
        format!("{INFINITY} get drop"),
        format!("1 2 3 {INFINITY} 1 roll"),
        format!("1 2 3 {INFINITY} dup sub 1 roll"),
        format!("1 2 3 {INFINITY} dup sub callgsubr"),
        // A place, and a step from one.
        format!("{INFINITY} 0 rmoveto 5 5 rlineto"),
        format!("0 0 rmoveto {INFINITY} dup sub hlineto"),
        format!("0 0 rmoveto {INFINITY} 0 0 5 5 {INFINITY} neg rrcurveto"),
    ] {
        let font = drawing(charstring(&format!("{start} {square}")), &["return"]);
        assert_eq!(contours_of_glyph_1(&font), 0, "{start}");
        exercise(&font);
    }
    // Any number of places turns as many numbers round, and a width that
    // is no number is none.
    let turned = drawing(charstring(&format!("1 2 3 3 {INFINITY} roll drop drop drop {square}")), &[]);
    assert_eq!(contours_of_glyph_1(&turned), 1);
    let wide = drawing(charstring(&format!("{INFINITY} {square}")), &[]);
    assert_eq!((contours_of_glyph_1(&wide), FaceData::parse(Arc::new(wide), 0).cff_width(1)), (1, None));
    // An accented letter whose accent is nowhere.
    let glyphs = vec![charstring("endchar"), charstring(&format!("{INFINITY} 0 65 194 endchar")), charstring(square), charstring(square)];
    let accented = with_cff(build::cff(&Spec { glyphs, sids: vec![171, 34, 125], ..Spec::default() }), 4);
    assert_eq!(contours_of_glyph_1(&accented), 0);
}

#[test]
fn a_cff_glyph_over_its_budget_is_not_drawn_by_anyone() {
    // A subroutine of eight curves there and back, each bent enough to be
    // handed on as sixteen quadratics: 256 points a call.
    let bent = format!("{} rrcurveto return", ["1000 0 -1000 0 1000 0 -1000 0 1000 0 -1000 0"; 4].join(" "));
    let calls = |n: usize| [charstring("0 0 rmoveto"), charstring("-107 callgsubr").repeat(n), charstring("endchar")].concat();
    assert_eq!(contours_of_glyph_1(&drawing(calls(1000), &[&bent])), 1);
    assert_eq!(contours_of_glyph_1(&drawing(calls(1100), &[&bent])), 0);
    // An accented letter has one budget for both its parts.
    let accented = |n: usize| {
        let glyphs = vec![charstring("endchar"), charstring("10 0 65 194 endchar"), calls(n), calls(n)];
        with_cff(build::cff(&Spec { glyphs, sids: vec![171, 34, 125], global_subrs: vec![charstring(&bent)], ..Spec::default() }), 4)
    };
    assert_eq!((contours_of_glyph_1(&accented(500)), contours_of_glyph_1(&accented(600))), (2, 0));
    // Further out than any glyph reaches, step by step.
    let far = |steps: usize| drawing(charstring(&format!("0 0 rmoveto {} 10 vlineto endchar", ["32767 hlineto"; 4][..steps].join(" "))), &[]);
    assert_eq!((contours_of_glyph_1(&far(2)), contours_of_glyph_1(&far(3))), (1, 0));
}

#[test]
fn font_dictionaries_that_all_name_the_same_bytes_are_refused() {
    // `CFF2`: a Top DICT, one empty glyph, and Font DICTs that each name
    // the one Private DICT.
    let table = |fonts: usize, private: usize| {
        let long = |v: usize| [vec![29], (v as u32).to_be_bytes().to_vec()].concat();
        let (glyphs_at, glyphs) = (5 + 13 + 4, build::index_of(&[Vec::new()], true));
        let fonts_at = glyphs_at + glyphs.len();
        let array = |at: usize| build::index_of(&vec![[long(private), long(at), vec![18]].concat(); fonts], true);
        let private_at = fonts_at + array(0).len();
        let top = [long(glyphs_at), vec![17], long(fonts_at), vec![12, 36]].concat();
        [vec![2, 0, 5, 0, 13], top, vec![0; 4], glyphs, array(private_at), vec![22; private + 1]].concat()
    };
    assert!(Cff::parse(&table(500, 2000)).is_some());
    assert!(Cff::parse(&table(600, 2000)).is_none(), "over a megabyte of dictionaries in a file of {}", table(600, 2000).len());
    assert!(Cff::parse(&table(1, limits::MAX_DICT_BYTES)).is_none());
}

#[test]
fn a_run_of_more_lines_than_a_curve_counts_is_several() {
    // GetGlyphOutline's TTPOLYCURVE counts its points in 16 bits.
    let lines = format!("{} hlineto return", ["1 1 -1 -1"; 12].join(" "));
    let glyph = [charstring("0 0 rmoveto"), charstring("-107 callgsubr").repeat(1400), charstring("endchar")].concat();
    let mut state = State::default();
    state.add_file_faces("hostile.ttf", true, faces(&drawing(glyph, &[&lines])));
    let font = realized(&state, "Probe Sans", (-100, 0, 3)).1.expect("a font");
    let native = font.cff_native(1, None, (false, false), false).expect("a CFF glyph");
    let word = |at: usize| u16::from_le_bytes([native[at], native[at + 1]]) as usize;
    let (mut at, mut points) = (16, 0);
    while at < native.len() {
        assert_eq!(word(at), 1, "TT_PRIM_LINE");
        points += word(at + 2);
        at += 4 + word(at + 2) * 8;
    }
    assert_eq!((at, points), (native.len(), 1400 * 48));
}

#[test]
fn random_charstrings_are_run_without_a_panic() {
    let mut random = Seeded(0x0CFF_2443_2473);
    let mut program = || {
        let mut out = Vec::new();
        for _ in 0..4 + random.below(40) {
            let bytes = random.next().to_be_bytes();
            let worst = [0x00, 0x7F, 0x80, 0xFF][random.below(4)];
            match random.below(10) {
                0..=3 => out.push(32 + bytes[0] % 215),
                4 => out.extend([28, bytes[0], bytes[1]]),
                5 => out.extend([255, worst, bytes[0], worst, bytes[1]]),
                // The two-byte operators, half of them a square.
                6 => out.extend([12, bytes[0] % 38]),
                7 => out.extend([12, 27, 12, 24]),
                // A call of one of the two subroutines there are.
                8 => out.extend([32 + bytes[0] % 2, if bytes[1] % 2 == 0 { 10 } else { 29 }]),
                _ => out.push(bytes[0] % 32),
            }
        }
        out
    };
    for _ in 0..800 {
        let start = charstring("0 0 rmoveto");
        let glyphs = vec![program(), [start.clone(), program()].concat(), [start, program()].concat()];
        let fonts = vec![Dict { subrs: vec![program(), program()], default_width: 500, nominal_width: 600 }];
        exercise(&with_cff(build::cff(&Spec { glyphs, fonts, global_subrs: vec![program(), program()], ..Spec::default() }), 3));
    }
    // The table's own bytes, a few of each changed.
    let fonts = cff_fonts();
    for round in 0..600 {
        let mut font = fonts[round % fonts.len()].clone();
        let place = if place(&font, b"CFF ").is_empty() { place(&font, b"CFF2") } else { place(&font, b"CFF ") };
        for _ in 0..1 + random.below(4) {
            font[place.start + random.below(place.len())] = random.next() as u8;
        }
        exercise(&font);
    }
}
