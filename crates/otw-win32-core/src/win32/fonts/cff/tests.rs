//! The CFF reader against fonts made in the tests (`build`): each
//! operator's path worked out by hand here, name-keyed and CID-keyed
//! layouts, `CFF2`'s default instance, and malformed tables refused.

use std::sync::Arc;

use super::build::{self, charstring, Dict, Spec};
use super::Segment::{Cubic, Line};
use super::{quads, Cff, Contour, Glyph, Point, Segment};
use crate::win32::fonts::{self, FaceData};

/// A name-keyed table of these charstrings (glyph 0 first), with the
/// sample's widths (default 500, nominal 600).
fn table(glyphs: &[&str]) -> Vec<u8> {
    build::cff(&Spec {
        glyphs: glyphs.iter().map(|g| charstring(g)).collect(),
        fonts: vec![Dict { default_width: 500, nominal_width: 600, ..Dict::default() }],
        ..Spec::default()
    })
}

fn draw(table: &[u8], glyph: u16) -> Option<Glyph> {
    Cff::parse(table)?.glyph(table, glyph)
}

/// The one contour of a glyph drawn from `text` alone.
fn one(text: &str) -> Contour {
    let glyph = draw(&table(&[text]), 0).expect("drawn");
    assert_eq!(glyph.contours.len(), 1, "{text}");
    glyph.contours[0].clone()
}

fn contour(start: Point, segments: &[Segment]) -> Contour {
    Contour { start, segments: segments.to_vec() }
}

fn sample(glyph: u16) -> Glyph {
    draw(&build::sample_cff(), glyph).expect("a sample glyph")
}

#[test]
fn lines_moves_and_widths() {
    // .notdef: two contours by the alternating forms of hlineto and vlineto.
    let notdef = sample(0);
    assert_eq!(notdef.width, Some(500.0), "the default width");
    assert_eq!(
        notdef.contours,
        [
            contour((100.0, 0.0), &[Line((400.0, 0.0)), Line((400.0, 700.0)), Line((100.0, 700.0))]),
            contour((150.0, 50.0), &[Line((150.0, 650.0)), Line((350.0, 650.0)), Line((350.0, 50.0))]),
        ]
    );
    // A: the width before rmoveto is the nominal width and it.
    let a = sample(1);
    assert_eq!(a.width, Some(700.0));
    assert_eq!(a.contours, [contour((0.0, 0.0), &[Line((100.0, 0.0)), Line((300.0, 500.0)), Line((500.0, 0.0)), Line((600.0, 0.0)), Line((300.0, 700.0))])]);
    // The width before hmoveto and vmoveto, and alone before endchar.
    assert_eq!(sample(3).width, Some(550.0));
    assert_eq!(sample(7), Glyph { contours: vec![], width: Some(250.0) });
    let v = draw(&table(&["-20 30 vmoveto 10 hlineto 10 vlineto endchar"]), 0).unwrap();
    assert_eq!((v.width, v.contours[0].start), (Some(580.0), (0.0, 30.0)));
    // An odd number of stem numbers: the first is the width.
    assert_eq!(draw(&table(&["33 0 50 hstem 10 10 rmoveto 5 hlineto 5 vlineto endchar"]), 0).unwrap().width, Some(633.0));
}

#[test]
fn every_curve_operator() {
    let b = sample(2);
    assert_eq!(b.width, Some(500.0));
    assert_eq!(
        b.contours,
        [contour(
            (50.0, 0.0),
            &[
                Cubic((150.0, 0.0), (250.0, 50.0), (300.0, 150.0)),   // rrcurveto
                Cubic((350.0, 150.0), (380.0, 210.0), (380.0, 290.0)), // hvcurveto
                Cubic((380.0, 360.0), (340.0, 420.0), (280.0, 420.0)), // vhcurveto
                Cubic((220.0, 420.0), (180.0, 440.0), (130.0, 440.0)), // hhcurveto
                Cubic((130.0, 500.0), (100.0, 540.0), (100.0, 590.0)), // vvcurveto
                Cubic((80.0, 620.0), (50.0, 640.0), (30.0, 630.0)),    // rcurveline
                Line((20.0, 530.0)),
                Line((30.0, 330.0)), // rlinecurve
                Cubic((35.0, 230.0), (45.0, 130.0), (50.0, 0.0)),
            ]
        )]
    );
    // Their longer forms: two curves of rrcurveto; hhcurveto and
    // vvcurveto with a first step across; hvcurveto and vhcurveto
    // alternating, the last with a step along both.
    assert_eq!(
        one("0 0 rmoveto 1 2 3 4 5 6 7 8 9 10 11 12 rrcurveto endchar").segments,
        [Cubic((1.0, 2.0), (4.0, 6.0), (9.0, 12.0)), Cubic((16.0, 20.0), (25.0, 30.0), (36.0, 42.0))]
    );
    assert_eq!(
        one("0 0 rmoveto 5 10 20 30 40 1 2 3 4 hhcurveto endchar").segments,
        [Cubic((10.0, 5.0), (30.0, 35.0), (70.0, 35.0)), Cubic((71.0, 35.0), (73.0, 38.0), (77.0, 38.0))]
    );
    assert_eq!(
        one("0 0 rmoveto 5 10 20 30 40 1 2 3 4 vvcurveto endchar").segments,
        [Cubic((5.0, 10.0), (25.0, 40.0), (25.0, 80.0)), Cubic((25.0, 81.0), (27.0, 84.0), (27.0, 88.0))]
    );
    assert_eq!(
        one("0 0 rmoveto 10 20 30 40 1 2 3 4 5 hvcurveto endchar").segments,
        [Cubic((10.0, 0.0), (30.0, 30.0), (30.0, 70.0)), Cubic((30.0, 71.0), (32.0, 74.0), (36.0, 79.0))]
    );
    assert_eq!(
        one("0 0 rmoveto 10 20 30 40 1 2 3 4 5 vhcurveto endchar").segments,
        [Cubic((0.0, 10.0), (20.0, 40.0), (60.0, 40.0)), Cubic((61.0, 40.0), (63.0, 43.0), (68.0, 47.0))]
    );
    // rcurveline with two curves, rlinecurve with two lines.
    assert_eq!(one("0 0 rmoveto 1 1 1 1 1 1 2 2 2 2 2 2 5 5 rcurveline endchar").segments.len(), 3);
    assert_eq!(one("0 0 rmoveto 1 1 2 2 1 1 1 1 1 1 rlinecurve endchar").segments, [Line((1.0, 1.0)), Line((3.0, 3.0)), Cubic((4.0, 4.0), (5.0, 5.0), (6.0, 6.0))]);
}

#[test]
fn the_flex_forms() {
    assert_eq!(
        sample(3).contours,
        [contour(
            (100.0, 0.0),
            &[
                // hflex
                Cubic((150.0, 0.0), (200.0, 20.0), (250.0, 20.0)),
                Cubic((300.0, 20.0), (350.0, 0.0), (400.0, 0.0)),
                Line((400.0, 100.0)),
                // flex
                Cubic((380.0, 130.0), (350.0, 150.0), (300.0, 150.0)),
                Cubic((250.0, 150.0), (220.0, 130.0), (200.0, 100.0)),
                Line((200.0, 200.0)),
                // hflex1
                Cubic((230.0, 220.0), (260.0, 230.0), (300.0, 230.0)),
                Cubic((340.0, 230.0), (370.0, 220.0), (400.0, 200.0)),
                Line((400.0, 300.0)),
                // flex1, wider than high: ends at its start's height
                Cubic((370.0, 320.0), (340.0, 330.0), (300.0, 330.0)),
                Cubic((260.0, 330.0), (230.0, 320.0), (100.0, 300.0)),
            ]
        )]
    );
    // flex1 higher than wide ends above its start.
    assert_eq!(
        one("0 0 rmoveto 5 20 5 30 0 40 0 40 -5 30 25 flex1 endchar").segments,
        [Cubic((5.0, 20.0), (10.0, 50.0), (10.0, 90.0)), Cubic((10.0, 130.0), (5.0, 160.0), (0.0, 185.0))]
    );
}

#[test]
fn hints_are_passed_over_and_subroutines_called() {
    let d = sample(4);
    assert_eq!(d.width, Some(500.0));
    assert_eq!(d.contours, [contour((100.0, 0.0), &[Line((300.0, 0.0)), Line((300.0, 300.0)), Line((100.0, 300.0))])]);
    // Nine stems: a mask of two bytes, which would be operators if read.
    let nine = "1 2 3 4 5 6 7 8 9 10 hstemhm 1 2 3 4 5 6 7 8 hintmask #0e #0e 10 20 rmoveto 30 hlineto 30 vlineto cntrmask #0e #0e endchar";
    assert_eq!(one(nine), contour((10.0, 20.0), &[Line((40.0, 20.0)), Line((40.0, 50.0))]));
    // vstem after hstem, and vstemhm, counted for the mask's length.
    let mixed = "1 2 hstem 3 4 vstem 5 6 hstemhm 7 8 vstemhm 1 1 1 1 1 1 1 1 1 1 hintmask #ff #ff 0 0 rmoveto 9 hlineto 9 vlineto endchar";
    assert_eq!(one(mixed).segments.len(), 2);
}

#[test]
fn an_accented_letter_is_its_base_and_its_accent_moved() {
    let aacute = sample(5);
    assert_eq!(aacute.width, Some(700.0));
    assert_eq!(aacute.contours[0], sample(1).contours[0]);
    assert_eq!(aacute.contours[1..], [contour((300.0, 700.0), &[Line((400.0, 700.0)), Line((350.0, 800.0))])]);
    // A part the charset does not have: refused, not drawn in part.
    let mut spec = Spec { glyphs: vec![charstring("endchar"), charstring("0 0 65 194 endchar")], ..Spec::default() };
    spec.sids = vec![40];
    let lone = build::cff(&spec);
    assert_eq!(draw(&lone, 1), None);
}

#[test]
fn arithmetic_operators() {
    let start = |text: &str| one(&format!("{text} rmoveto 1 hlineto 1 vlineto endchar")).start;
    assert_eq!(start("3 4 add 10 3 sub"), (7.0, 7.0));
    assert_eq!(start("6 7 mul 9 2 div"), (42.0, 4.5));
    assert_eq!(start("-5 abs 5 neg"), (5.0, -5.0));
    assert_eq!(start("16 sqrt 3 3 eq"), (4.0, 1.0));
    assert_eq!(start("1 0 and 1 0 or"), (0.0, 1.0));
    assert_eq!(start("0 not 7 dup drop"), (1.0, 7.0));
    assert_eq!(start("1 2 exch"), (2.0, 1.0));
    assert_eq!(start("10 20 1 2 ifelse 10 20 2 1 ifelse"), (10.0, 20.0));
    assert_eq!(start("11 22 33 2 index exch drop exch drop"), (11.0, 11.0));
    assert_eq!(start("1 2 3 3 1 roll drop"), (3.0, 1.0));
    assert_eq!(start("1 2 3 3 -1 roll drop"), (2.0, 3.0));
    assert_eq!(start("42 5 put 5 get 2.5"), (42.0, 2.5));
    assert_eq!(start("random 0"), (0.5, 0.0));
    assert_eq!(start("1000 -1000"), (1000.0, -1000.0));
    assert_eq!(start("108 -108"), (108.0, -108.0));
}

#[test]
fn a_cid_keyed_font_takes_each_glyphs_own_dictionary() {
    for by_glyph in [false, true] {
        let spec = Spec {
            glyphs: ["endchar", "0 0 rmoveto -107 callsubr endchar", "7 0 0 rmoveto -107 callsubr endchar", "0 0 rmoveto -107 callsubr endchar"].iter().map(|g| charstring(g)).collect(),
            fonts: vec![
                Dict { subrs: vec![charstring("10 hlineto 10 vlineto return")], default_width: 400, nominal_width: 100 },
                Dict { subrs: vec![charstring("20 vlineto 20 hlineto return")], default_width: 900, nominal_width: 300 },
            ],
            select: Some(vec![0, 0, 1, 1]),
            select_by_glyph: by_glyph,
            ..Spec::default()
        };
        let t = build::cff(&spec);
        let font = Cff::parse(&t).expect("a CID-keyed font");
        assert_eq!(font.glyph_count(), 4);
        let glyph = |g| font.glyph(&t, g).unwrap();
        assert_eq!((glyph(0).width, glyph(0).contours.len()), (Some(400.0), 0));
        assert_eq!((glyph(1).width, glyph(1).contours[0].segments.clone()), (Some(400.0), vec![Line((10.0, 0.0)), Line((10.0, 10.0))]));
        assert_eq!((glyph(2).width, glyph(2).contours[0].segments.clone()), (Some(307.0), vec![Line((0.0, 20.0)), Line((20.0, 20.0))]));
        assert_eq!((glyph(3).width, glyph(3).contours[0].segments.clone()), (Some(900.0), vec![Line((0.0, 20.0)), Line((20.0, 20.0))]));
        assert_eq!(font.glyph(&t, 4), None, "a glyph past the last");
    }
}

/// A `CFF2` table: a Top DICT, no global subroutines, the charstrings, a
/// VariationStore whose one set of deltas has two regions, one Font DICT.
fn cff2(glyphs: &[&str]) -> Vec<u8> {
    let long = |v: usize| [vec![29], (v as u32).to_be_bytes().to_vec()].concat();
    let charstrings = build::index_of(&glyphs.iter().map(|g| charstring(g)).collect::<Vec<_>>(), true);
    let store: Vec<u8> = [
        vec![0, 26],                            // length
        vec![0, 1, 0, 0, 0, 12, 0, 1, 0, 0, 0, 16], // format, region list at 12, one set at 16
        vec![0, 1, 0, 0],                       // one axis, no regions spelt out
        vec![0, 0, 0, 0, 0, 2, 0, 0, 0, 1],     // no items, two regions: 0 and 1
    ]
    .concat();
    let fonts = build::index_of(&[[long(0), long(0), vec![18]].concat()], true);
    let top_length = 3 * 6 + 1;
    let charstrings_at = 5 + top_length + 4;
    let store_at = charstrings_at + charstrings.len();
    let fonts_at = store_at + store.len();
    let top = [long(charstrings_at), vec![17], long(store_at), vec![24], long(fonts_at), vec![12, 36]].concat();
    assert_eq!(top.len(), top_length);
    [vec![2, 0, 5, 0, top_length as u8], top, vec![0, 0, 0, 0], charstrings, store, fonts].concat()
}

#[test]
fn cff2_draws_its_default_instance() {
    let t = cff2(&["", "100 200 10 20 30 40 2 blend rmoveto 50 hlineto 60 1 2 1 blend vlineto"]);
    let font = Cff::parse(&t).expect("a CFF2 table");
    assert!(font.is_cff2());
    assert_eq!(font.glyph(&t, 0), Some(Glyph { contours: vec![], width: None }));
    let glyph = font.glyph(&t, 1).unwrap();
    assert_eq!(glyph.width, None, "CFF2 widths are hmtx's");
    assert_eq!(glyph.contours, [contour((100.0, 200.0), &[Line((150.0, 200.0)), Line((150.0, 260.0))])]);
    // A blend of more values than the stack holds.
    let short = cff2(&["1 2 3 2 blend rmoveto"]);
    assert_eq!(draw(&short, 0), None);
    // As a font file: listed once, drawn, its widths from hmtx.
    let file = build::sfnt(b"CFF2", &t, &[(500, 0), (640, 100)], &[(0x41, 1)], "OTW Cff2");
    assert_eq!(fonts::describe_all(&file, 0, 0, 0).len(), 1);
    let face = FaceData::parse(Arc::new(file), 0);
    assert!(face.is_cff());
    assert_eq!((face.horizontal(1), face.bounds(1), face.cff_width(1)), ((640, 100), (100, 200, 150, 260), None));
}

#[test]
fn malformed_tables_and_charstrings_are_refused() {
    let good = build::sample_cff();
    // Cut short anywhere, and with any one byte changed: an answer, no
    // panic, for the table and every glyph.
    for length in 0..good.len() {
        if let Some(font) = Cff::parse(&good[..length]) {
            for glyph in 0..10 {
                let _ = font.glyph(&good[..length], glyph);
            }
        }
    }
    for at in 0..good.len() {
        for value in [0u8, 1, 0x7F, 0xFF] {
            let mut bad = good.clone();
            bad[at] = value;
            if let Some(font) = Cff::parse(&bad) {
                for glyph in 0..10 {
                    let _ = font.glyph(&bad, glyph);
                }
            }
        }
    }
    assert!(Cff::parse(&[]).is_none());
    assert!(Cff::parse(&[3, 0, 4, 1, 0, 0]).is_none(), "another major version");
    // An INDEX whose offsets run backwards or past the table.
    let names_at = 4;
    let mut backwards = good.clone();
    backwards[names_at + 3..names_at + 5].copy_from_slice(&[0, 9]);
    assert!(Cff::parse(&backwards).is_none(), "the first offset is not 1");
    let mut past = good.clone();
    past[names_at + 5..names_at + 7].copy_from_slice(&[0xFF, 0xFF]);
    assert!(Cff::parse(&past).is_none(), "the last offset is past the table");
    // The CharStrings offset past the table.
    let top = build::index_of(&[b"OTWCffSample".to_vec()], false).len() + 4;
    let charstrings_op = good[top..].iter().position(|&b| b == 17).unwrap() + top;
    let mut lost = good.clone();
    lost[charstrings_op - 4..charstrings_op].copy_from_slice(&[0x7F, 0xFF, 0xFF, 0xFF]);
    assert!(Cff::parse(&lost).is_none());

    let refused = |text: &str| assert_eq!(draw(&table(&[text]), 0), None, "{text}");
    // 48 numbers fit the stack, 49 do not.
    let numbers = |n: usize| vec!["1"; n].join(" ");
    assert!(draw(&table(&[&format!("{} rlineto endchar", numbers(48))]), 0).is_some());
    refused(&format!("{} rlineto endchar", numbers(49)));
    // Operators without their operands, unknown ones, a mask past the end.
    refused("rmoveto endchar");
    refused("1 2 rmoveto 5 rcurveline endchar");
    refused("1 2 rmoveto 1 2 3 flex endchar");
    refused("1 2 rmoveto add endchar");
    refused("1 2 rmoveto 3 5 roll endchar");
    refused("1 40 put endchar");
    refused("1 2 rmoveto #02 endchar");
    refused("1 2 rmoveto escape #63 endchar");
    refused("1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 hstemhm hintmask #ff");
    // Subroutines: none to call, one past the last, one that calls
    // itself, and ones nested deeper than ten.
    refused("0 0 rmoveto -107 callsubr endchar");
    refused("0 0 rmoveto -107 callgsubr endchar");
    let with = |global: &[&str], text: &str| {
        let spec = Spec { glyphs: vec![charstring(text)], global_subrs: global.iter().map(|g| charstring(g)).collect(), ..Spec::default() };
        draw(&build::cff(&spec), 0)
    };
    assert_eq!(with(&["1 hlineto return"], "0 0 rmoveto -106 callgsubr endchar"), None, "past the last");
    assert_eq!(with(&["1 hlineto return"], "0 0 rmoveto -108 callgsubr endchar"), None, "before the first");
    assert_eq!(with(&["1 hlineto -107 callgsubr return"], "0 0 rmoveto -107 callgsubr endchar"), None, "calls itself");
    let chain: Vec<String> = (0..12).map(|i| if i < 11 { format!("{} callgsubr return", i - 106) } else { "1 hlineto return".to_string() }).collect();
    let chain: Vec<&str> = chain.iter().map(String::as_str).collect();
    assert_eq!(with(&chain, "0 0 rmoveto -107 callgsubr endchar"), None, "twelve deep");
    assert!(with(&chain, "0 0 rmoveto -98 callgsubr endchar").is_some(), "three deep");
    // Ten levels that each call the next eight times: refused long
    // before the 8^10 lines are drawn.
    let wide: Vec<String> = (0..10).map(|i| if i < 9 { format!("{} return", vec![format!("{} callgsubr", i - 106); 8].join(" ")) } else { "1 hlineto 1 vlineto return".to_string() }).collect();
    let wide: Vec<&str> = wide.iter().map(String::as_str).collect();
    assert_eq!(with(&wide, "0 0 rmoveto -107 callgsubr endchar"), None, "too much to run");
    // FDSelect naming a Font DICT the font lacks.
    let spec = Spec { glyphs: vec![charstring("endchar"); 2], fonts: vec![Dict::default()], select: Some(vec![0, 3]), ..Spec::default() };
    let t = build::cff(&spec);
    assert!(draw(&t, 0).is_some());
    assert_eq!(draw(&t, 1), None);
    // A font file whose CFF table is broken has no outlines and draws
    // nothing; one cut short does not panic.
    let mut file = build::sample();
    let face = FaceData::parse(Arc::new(file.clone()), 0);
    let (at, _) = face.tables[b"CFF "];
    file[at] = 9;
    let broken = FaceData::parse(Arc::new(file.clone()), 0);
    assert!(!broken.is_cff());
    assert!(broken.outline(1).is_empty());
    assert_eq!(broken.bounds(1), (0, 0, 0, 0));
    for length in (0..file.len()).step_by(7) {
        let face = FaceData::parse(Arc::new(build::sample()[..length].to_vec()), 0);
        let _ = (face.outline(2), face.bounds(2), face.horizontal(2));
    }
}

/// A cubic's point at `t`.
fn cubic_at(c: [Point; 4], t: f32) -> Point {
    let mt = 1.0 - t;
    let w = [mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t];
    ((0..4).map(|i| w[i] * c[i].0).sum(), (0..4).map(|i| w[i] * c[i].1).sum())
}

#[test]
fn the_points_handed_on_follow_the_cubics() {
    // B's contour as quadratics: every sampled point of every cubic is
    // within a tenth of a unit of some sampled point of the quadratics.
    let b = sample(2);
    let points = &quads::quadratic(&b.contours)[0];
    let mut flat: Vec<Point> = Vec::new();
    let on: Vec<usize> = (0..points.len()).filter(|&i| points[i].2).collect();
    for (k, &i) in on.iter().enumerate() {
        let next = on[(k + 1) % on.len()];
        let (p0, p2) = ((points[i].0, points[i].1), (points[next].0, points[next].1));
        let between = (next + points.len() - i) % points.len();
        assert!(between <= 2, "never two control points in a row");
        for step in 0..=200 {
            let t = step as f32 / 200.0;
            flat.push(if between == 2 {
                let c = points[(i + 1) % points.len()];
                let mt = 1.0 - t;
                (mt * mt * p0.0 + 2.0 * mt * t * c.0 + t * t * p2.0, mt * mt * p0.1 + 2.0 * mt * t * c.1 + t * t * p2.1)
            } else {
                (p0.0 + (p2.0 - p0.0) * t, p0.1 + (p2.1 - p0.1) * t)
            });
        }
    }
    let mut from = b.contours[0].start;
    let mut worst = 0.0f32;
    for segment in &b.contours[0].segments {
        match *segment {
            Line(p) => from = p,
            Cubic(c1, c2, p) => {
                for step in 0..=50 {
                    let q = cubic_at([from, c1, c2, p], step as f32 / 50.0);
                    let nearest = flat.iter().map(|f| ((f.0 - q.0).powi(2) + (f.1 - q.1).powi(2)).sqrt()).fold(f32::MAX, f32::min);
                    worst = worst.max(nearest);
                }
                from = p;
            }
        }
    }
    assert!(worst < 0.5, "{worst}");
    // Turned the other way round: the first point handed on is the last
    // drawn, and the start comes last.
    let a = &quads::quadratic(&sample(1).contours)[0];
    assert_eq!(a.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(), [(300.0, 700.0), (600.0, 0.0), (500.0, 0.0), (300.0, 500.0), (100.0, 0.0), (0.0, 0.0)]);
    assert!(a.iter().all(|p| p.2));
    // A box is of the curve, not of its control points.
    let arch = [contour((0.0, 0.0), &[Cubic((0.0, 100.0), (100.0, 100.0), (100.0, 0.0))])];
    assert_eq!(quads::bounds(&arch), Some((0.0, 0.0, 100.0, 75.0)));
    assert_eq!(quads::bounds(&[]), None);
}

/// The area inside closed polygons (shoelace), counted once whichever
/// way round each runs: outer contours less the counters inside them.
fn area(polygons: &[Vec<Point>]) -> f32 {
    polygons.iter().map(|p| (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f32>() / 2.0).sum::<f32>().abs()
}

#[test]
fn a_cff_face_is_measured_and_drawn_as_a_truetype_one() {
    let bytes = build::sample();
    let described = fonts::describe_all(&bytes, 0, 0, 0);
    assert_eq!(described.len(), 1);
    let d = &described[0];
    assert_eq!((d.family.as_str(), d.win_subfamily.as_str(), d.postscript.as_str()), (build::SAMPLE_FAMILY, "Regular", "OTWCffSample"));
    assert_eq!((d.units_per_em, d.win_ascent, d.win_descent, d.glyph_count, d.weight, d.symbol), (1000, 800, 200, 8, 400, false));
    assert_eq!((d.x_height, d.cap_height, d.underline_position, d.strikeout_position), (500, 700, -100, 250));

    let face = FaceData::parse(Arc::new(bytes), 0);
    assert!(face.is_cff());
    assert_eq!(face.glyph_count(), 8);
    assert_eq!(['A', 'B', 'C', 'D', '\u{C1}', '\u{B4}', ' ', 'Z'].map(|c| face.glyph_index(c as u32)), [1, 2, 3, 4, 5, 6, 7, 0]);
    // hmtx's widths are the charstrings'.
    for (glyph, sample) in build::SAMPLE_GLYPHS.iter().enumerate() {
        assert_eq!(face.horizontal(glyph as u16), (sample.1, sample.2), "glyph {glyph}");
        assert_eq!(face.cff_width(glyph as u16), Some(f32::from(sample.1)), "glyph {glyph}");
    }
    assert_eq!(face.bounds(0), (100, 0, 400, 700));
    assert_eq!(face.bounds(1), (0, 0, 600, 700));
    assert_eq!(face.bounds(5), (0, 0, 600, 800));
    assert_eq!(face.bounds(7), (0, 0, 0, 0));
    assert_eq!(face.bounds(99), (0, 0, 0, 0));
    let (x0, y0, x1, y1) = face.bounds(2);
    assert!((20, 0) == (x0, y0) && (380..=385).contains(&x1) && (590..=640).contains(&y1), "{:?}", face.bounds(2));
    // DWRITE_GLYPH_METRICS of A: bearings from the box.
    assert_eq!(face.glyph_metrics(1)[..3], [0, 700, 100]);
    assert_eq!(face.cubic_outline(1).unwrap(), sample(1).contours);
    assert_eq!(face.cubic_outline(99).unwrap(), []);
    assert!(face.hinted_outline(16, 1, crate::win32::tthint::Mode::BlackAndWhite).is_none(), "no TrueType instructions");

    // Drawn a tenth of the size: the ink is the polygon's area, and the
    // box with its counter is the box less the counter.
    let ink = |glyph: u16| {
        let drawn = fonts::render(&face, &[(glyph, 0.0, 100.0)], [0.1, 0.0, 0.0, 0.1]);
        (drawn.coverage.iter().map(|&c| f32::from(c)).sum::<f32>() / 255.0, drawn)
    };
    let (a_ink, a) = ink(1);
    let a_area = area(&[vec![(0.0, 0.0), (10.0, 0.0), (30.0, 50.0), (50.0, 0.0), (60.0, 0.0), (30.0, 70.0)]]);
    assert!((a_ink - a_area).abs() < a_area * 0.02, "{a_ink} of {a_area}");
    assert_eq!((a.left, a.top), (0, 30), "the apex 70 above the baseline at 100");
    let (box_ink, _) = ink(0);
    assert!((box_ink - (30.0 * 70.0 - 20.0 * 60.0)).abs() < 20.0, "{box_ink}");
    let (b_ink, _) = ink(2);
    let outline: Vec<Point> = face.outline(2)[0].iter().map(|p| (p.0 / 10.0, p.1 / 10.0)).collect();
    assert!(b_ink > 900.0 && (b_ink - area(&[outline])).abs() < b_ink * 0.1, "{b_ink}");
    assert!(ink(7).1.coverage.is_empty(), "a space draws nothing");
    // At a size: each point to a 64th of a pixel.
    let at_16 = face.outline_in_64ths(1, 16);
    assert_eq!(at_16[0][0], ((300.0f32 * 16.0 * 64.0 / 1000.0 + 0.5).floor(), (700.0f32 * 16.0 * 64.0 / 1000.0 + 0.5).floor(), true));
}

/// The Windows probe measured the sample font: the bytes in its source
/// are the ones `build::sample` makes. (When the sample changes, this
/// prints the array to put there, and the probe is to be run again.)
#[test]
fn the_windows_probe_loads_the_same_bytes() {
    let source = include_str!("../../../../../../scripts/windows-oracle/cff2443.c");
    let array = source.split("/* FONT BEGIN */").nth(1).and_then(|rest| rest.split("/* FONT END */").next()).expect("the array");
    let probed: Vec<u8> = array.split(',').filter_map(|v| u8::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()).collect();
    let lines: Vec<String> = build::sample().chunks(20).map(|line| line.iter().map(|b| format!("0x{b:02x},")).collect::<String>()).collect();
    assert!(probed == build::sample(), "the probe's array should be:\n{}", lines.join("\n"));
}

#[test]
fn a_collection_with_cff_members() {
    let other = build::sfnt(b"CFF ", &table(&["endchar", "0 0 rmoveto 50 hlineto 50 vlineto endchar"]), &[(500, 0), (300, 0)], &[(0x58, 1)], "OTW Cff Other");
    let file = build::collection(&[build::sample(), other]);
    let faces = crate::win32::ttfont::parse_faces(file);
    assert_eq!(faces.iter().map(|f| f.0.family.as_str()).collect::<Vec<_>>(), [build::SAMPLE_FAMILY, "OTW Cff Other"]);
    assert_eq!(faces.iter().map(|f| f.0.index).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(faces[0].1.bounds(1), (0, 0, 600, 700));
    assert_eq!((faces[1].1.glyph_index('X' as u32), faces[1].1.bounds(1), faces[1].1.horizontal(1)), (1, (0, 0, 50, 50), (300, 0)));
}
