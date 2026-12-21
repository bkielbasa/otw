//! Wide pens with a brush against Windows (#1194): the `brush1194` round
//! of scripts/windows-oracle/caps1032.c (testdata/caps1194-brush, notes
//! caps1194.md). A closed shape drawn with a brush, and StrokeAndFillPath,
//! widen the path after flattening it: every point of a flattened curve
//! is a vertex with a join of the pen's, where the same shape without a
//! brush (and StrokePath) widens the curve as one smooth line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const BRUSHES: &str = include_str!("../../testdata/caps1194-brush-windows.txt");

/// One `brush1194` case: the figure, and each picture by its label
/// (`pen`, `brushed pen`, `strokefill brush`, ...).
struct Brushed {
    case: Case,
    pictures: BTreeMap<String, Pixels>,
}

fn brushed_cases() -> Vec<Brushed> {
    let mut out: Vec<Brushed> = Vec::new();
    for l in BRUSHES.lines() {
        if let Some(head) = l.strip_prefix("brush1194 ") {
            let f: Vec<&str> = head.split_whitespace().collect();
            let case = Case {
                head: l.to_string(),
                setup: f[0].to_string(),
                pen: f[1].to_string(),
                width: f[2].parse().unwrap(),
                figure: f[3].to_string(),
                points: f[4..].iter().map(|s| pt(s)).collect(),
                path16: None,
                flat16: None,
                outline16: Vec::new(),
                grid: None,
                alternate: None,
                brushed: None,
                strokefill_same: false,
                strokefill: None,
                path_same: false,
            };
            out.push(Brushed { case, pictures: BTreeMap::new() });
        } else if let Some((label, rest)) = l.trim_start().split_once(" pen ").map(|(a, b)| (format!("{a} pen"), b)).or_else(|| l.trim_start().split_once(" brush ").map(|(a, b)| (format!("{a} brush"), b))) {
            out.last_mut().unwrap().pictures.insert(label, runs(rest));
        } else if let Some(rest) = l.trim_start().strip_prefix("pen ") {
            // The call without a brush: its picture `pen`.
            out.last_mut().unwrap().pictures.insert("pen pen".into(), runs(rest));
        }
    }
    out
}

/// What OTW draws for each picture of a case: (pen, brush).
fn draw(c: &Case, picture: &str) -> (Pixels, Pixels) {
    let mut dc = Dc::new(c);
    let hdc = dc.hdc;
    dc.call("SetPolyFillMode", &[hdc, 1]);
    let grey = !matches!(picture, "pen" | "hollow" | "flatstroke");
    dc.brush(grey.then_some(0x80_8080));
    match picture {
        "pen" | "brushed" => dc.figure(c),
        "strokefill" | "hollow" => {
            dc.path(c);
            assert_eq!(dc.call("StrokeAndFillPath", &[hdc]), 1, "{}", c.head);
        }
        "flatstroke" => {
            dc.path(c);
            assert_eq!(dc.call("FlattenPath", &[hdc]), 1, "{}", c.head);
            assert_eq!(dc.call("StrokePath", &[hdc]), 1, "{}", c.head);
        }
        other => panic!("picture {other}"),
    }
    dc.pixels()
}

/// What Windows' pictures of the 160 closed shapes say of each other:
/// with a brush the pen is StrokePath's of the flattened path, the
/// call's and StrokeAndFillPath's the same; with NULL_BRUSH
/// StrokeAndFillPath's pen is the call's without a brush (the path not
/// flattened); and the flattening changes the pen of most of them.
#[test]
fn windows_widens_the_flattened_path_only_with_a_brush() {
    let all = brushed_cases();
    assert_eq!(all.len(), 240);
    let (mut closed, mut flattening_shows) = (0, 0);
    for b in all.iter().filter(|b| b.pictures.contains_key("brushed pen")) {
        let p = |label: &str| b.pictures.get(label).unwrap_or_else(|| panic!("{}: {label}", b.case.head));
        assert_eq!(p("strokefill pen"), p("flatstroke pen"), "{}", b.case.head);
        assert_eq!(p("hollow pen"), p("pen pen"), "{}", b.case.head);
        assert_eq!((p("brushed pen"), p("brushed brush")), (p("strokefill pen"), p("strokefill brush")), "{}", b.case.head);
        closed += 1;
        flattening_shows += u32::from(p("pen pen") != p("flatstroke pen"));
    }
    assert_eq!((closed, flattening_shows), (160, 135), "closed shapes, those the flattening changes");
}

/// Each picture of the round, pixel by pixel: the call without a brush
/// and with one, StrokeAndFillPath with the brush and with NULL_BRUSH,
/// and StrokePath of the flattened path.
#[test]
fn shapes_with_a_brush_widen_their_flattened_paths_as_windows_does() {
    // setup and pen: cases, pictures, pictures that are Windows'.
    const PICTURES: [&str; 5] = ["pen", "brushed", "strokefill", "hollow", "flatstroke"];
    let mut tally: BTreeMap<String, [u32; 3]> = BTreeMap::new();
    for b in brushed_cases() {
        let c = &b.case;
        let t = tally.entry(format!("{} {}", c.setup, c.pen)).or_default();
        t[0] += 1;
        for picture in PICTURES {
            let Some(pen) = b.pictures.get(&format!("{picture} pen")) else { continue };
            let brush = b.pictures.get(&format!("{picture} brush")).cloned().unwrap_or_default();
            t[1] += 1;
            let mine = draw(c, picture);
            t[2] += u32::from(mine == (pen.clone(), brush));
        }
    }
    assert_eq!(
        table(&tally),
        "clockwise inside: 12 56 56\nclockwise miter: 12 56 56\nmap1.25,1.5 inside: 12 56 56\nmap1.25,1.5 miter: 12 56 56\ntext bevel: 24 112 112\ntext inside: 24 112 112\ntext miter: 24 112 112\ntext pen: 24 112 112\ntext roundj: 24 112 112\ntext square: 24 112 112\nworld1.25+0.375,0.625 inside: 12 56 56\nworld1.25+0.375,0.625 miter: 12 56 56\nworld1.5 inside: 12 56 56\nworld1.5 miter: 12 56 56\n",
        "setup pen: cases, pictures, Windows'"
    );
}
