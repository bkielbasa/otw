//! The scan conversion against Windows' (#1033): the probes of
//! scripts/windows-oracle/ttscan1033.py, each a made-up glyph that puts
//! one thing on or beside a pixel centre (an edge, a corner, a curve, a
//! point between two control points, a stretch between two centres),
//! and the bitmap and the 17 levels GetGlyphOutlineW gave of it on
//! Windows, kept in `testdata/ttscan1033-windows.txt`; and those of
//! scripts/windows-oracle/scan1033.py, in `testdata/scan1033-windows.txt`
//! (a sliver between a curve and a flat edge moved a 64th at a time,
//! and curves through a centre and a hair from one anywhere along them);
//! and those of scripts/windows-oracle/scan1122.py, in
//! `testdata/scan1122-windows.txt` (#1122: curves of every length through
//! a centre and up to half a 64th from one).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/ttscan1033-windows.txt");
const SECOND: &str = include_str!("testdata/scan1033-windows.txt");
const THIRD: &str = include_str!("testdata/scan1122-windows.txt");

type Shape = ((i32, i32, usize, usize), Vec<String>);

struct Probe {
    name: String,
    rule: Option<u8>,
    contours: Vec<Vec<(i32, i32, bool)>>,
    bitmap: Option<Shape>,
    levels: Option<Shape>,
}

fn square(from: i32, to: i32) -> Vec<(i32, i32, bool)> {
    vec![(from, from, true), (from, to, true), (to, to, true), (to, from, true)]
}

fn shape(text: &str) -> Shape {
    let (place, rows) = text.split_once(' ').unwrap_or((text, ""));
    let place: Vec<i32> = place.split(',').map(|v| v.parse().unwrap()).collect();
    ((place[0], place[1], place[2] as usize, place[3] as usize), rows.split('/').filter(|row| !row.is_empty()).map(str::to_string).collect())
}

fn probes(windows: &str) -> Vec<Probe> {
    let mut probes = Vec::new();
    for line in windows.lines().filter(|line| !line.starts_with('#') && !line.is_empty()) {
        let mut fields = line.split(" | ");
        let head = fields.next().unwrap();
        let mut words = head.splitn(3, ' ');
        let (name, rule, outline) = (words.next().unwrap(), words.next().unwrap(), words.next().unwrap());
        let mut contours = Vec::new();
        for contour in outline.split(" ; ") {
            if contour == "F" {
                contours.push(square(448, 512));
                contours.push(square(-192, -128));
                continue;
            }
            contours.push(
                contour
                    .split(' ')
                    .map(|point| {
                        let (on, point) = match point.strip_suffix('c') {
                            Some(point) => (false, point),
                            None => (true, point),
                        };
                        let (x, y) = point.split_once(',').unwrap();
                        (x.parse().unwrap(), y.parse().unwrap(), on)
                    })
                    .collect(),
            );
        }
        let mut probe = Probe { name: name.to_string(), rule: rule.parse().ok(), contours, bitmap: None, levels: None };
        for field in fields {
            match field.split_once(' ').unwrap() {
                ("b", rest) => probe.bitmap = Some(shape(rest)),
                ("a4", rest) => probe.levels = Some(shape(rest)),
                other => panic!("{other:?}"),
            }
        }
        probes.push(probe);
    }
    probes
}

fn bitmap_of(probe: &Probe) -> Shape {
    let bitmap = scan(&probe.contours, probe.rule).unwrap();
    let rows = (0..bitmap.height)
        .map(|row| {
            let mut bytes = vec![0u8; bitmap.width.div_ceil(8)];
            for column in (0..bitmap.width).filter(|&column| bitmap.get(column, row)) {
                bytes[column / 8] |= 0x80 >> (column % 8);
            }
            bytes.iter().map(|b| format!("{b:02x}")).collect()
        })
        .collect();
    ((bitmap.left, bitmap.top, bitmap.width, bitmap.height), rows)
}

fn levels_of(probe: &Probe) -> Shape {
    let levels = smooth(&probe.contours, probe.rule, 4).unwrap();
    let rows = (0..levels.height).map(|row| (0..levels.width).map(|column| char::from_digit(levels.levels[row * levels.width + column] as u32, 17).unwrap()).collect()).collect();
    ((levels.left, levels.top, levels.width, levels.height), rows)
}

/// Every probe's bitmap and levels are Windows'.
#[test]
fn the_probes_are_windows() {
    let probes = probes(WINDOWS);
    assert_eq!(probes.len(), 2601);
    let (mut bitmaps, mut levels) = (Vec::new(), Vec::new());
    for probe in &probes {
        if probe.bitmap.as_ref().is_some_and(|windows| *windows != bitmap_of(probe)) {
            bitmaps.push(probe.name.as_str());
        }
        if probe.levels.as_ref().is_some_and(|windows| *windows != levels_of(probe)) {
            levels.push(probe.name.as_str());
        }
    }
    assert_eq!(bitmaps, [""; 0], "bitmaps");
    assert_eq!(levels, [""; 0], "levels");
}

/// The second round's (`scan1033.py`). The slivers (`s-`) are all
/// Windows': the whole 64th the smart rules take a curve's crossing for
/// (`halved`). The curves through a centre (`q-`) and a hair from one
/// (`h-`, up to 20 parts in 64516 of a 64th either side) are four pixels
/// long, and there Windows has the curve a little outside its bend
/// (`outside`, #1122): the rule kept is the nearest measured, not
/// Windows' arithmetic, and the counts are what it leaves (they were h
/// 1187 and q 401 bitmaps and 1 level with the exact curve).
#[test]
fn the_second_round_is_windows() {
    let probes = probes(SECOND);
    assert_eq!(probes.len(), 3854);
    let mut differ = std::collections::BTreeMap::new();
    for probe in &probes {
        let family = &probe.name[..1];
        let count: &mut (usize, usize, usize) = differ.entry(family).or_default();
        count.0 += 1;
        count.1 += usize::from(probe.bitmap.as_ref().is_some_and(|windows| *windows != bitmap_of(probe)));
        count.2 += usize::from(probe.levels.as_ref().is_some_and(|windows| *windows != levels_of(probe)));
    }
    let differ: Vec<_> = differ.into_iter().map(|(family, (probes, bitmaps, levels))| (family, probes, bitmaps, levels)).collect();
    assert_eq!(differ, [("h", 2472, 255, 0), ("q", 615, 65, 0), ("s", 767, 0, 0)]);
}

/// How long a probe's curve is: the longer of its two extents, in 64ths.
fn length(probe: &Probe) -> i32 {
    let contour = &probe.contours[0];
    let at = contour.iter().position(|p| !p.2).unwrap();
    let (a, b) = (contour[(at + contour.len() - 1) % contour.len()], contour[(at + 1) % contour.len()]);
    (b.0 - a.0).abs().max((b.1 - a.1).abs())
}

/// `scan1122.py`'s (#1122), by family and by the curve's length (under
/// 128 64ths, under 512, under 1024, longer): how many probes, and how
/// many bitmaps are not Windows'.
///
/// - Under 128 the curve is followed exactly, and a centre on it is
///   outside its bend: all Windows'.
/// - From 128 Windows has the curve up to about 8192 of `q` outside its
///   bend (`outside`): the kept rule is right for nine in ten of the
///   curves through a centre (`e-`, `g-`) and of those a hair from one
///   (`z-`: 0.0003 to 0.03 of a 64th; `w-`: up to half a 64th). With the
///   exact curve 1302 of the `e-` and 776 of the `g-` of 128 to 511
///   64ths were not Windows'.
/// - From 512, and more so from 1024, Windows is off either way by more
///   than the probes' 0.03 of a 64th, and nothing is known of how.
#[test]
fn the_third_round_is_windows() {
    let probes = probes(THIRD);
    assert_eq!(probes.len(), 10600);
    let mut differ = std::collections::BTreeMap::new();
    for probe in &probes {
        let class = match length(probe) {
            ..128 => 0,
            128..512 => 1,
            512..1024 => 2,
            _ => 3,
        };
        let count: &mut (usize, usize) = differ.entry((&probe.name[..1], class)).or_default();
        count.0 += 1;
        count.1 += usize::from(probe.bitmap.as_ref().is_some_and(|windows| *windows != bitmap_of(probe)));
    }
    let differ: Vec<_> = differ.into_iter().map(|((family, class), (probes, bitmaps))| (family, class, probes, bitmaps)).collect();
    assert_eq!(
        differ,
        [
            ("e", 0, 543, 0),
            ("e", 1, 2373, 99),
            ("g", 0, 200, 0),
            ("g", 1, 2000, 224),
            ("g", 2, 400, 68),
            ("g", 3, 200, 167),
            ("w", 1, 1284, 91),
            ("z", 0, 300, 0),
            ("z", 1, 2400, 236),
            ("z", 2, 600, 44),
            ("z", 3, 300, 239)
        ]
    );
}
