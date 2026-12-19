//! The scan conversion against Windows' (#1033): the probes of
//! scripts/windows-oracle/ttscan1033.py, each a made-up glyph that puts
//! one thing on or beside a pixel centre (an edge, a corner, a curve, a
//! point between two control points, a stretch between two centres),
//! and the bitmap and the 17 levels GetGlyphOutlineW gave of it on
//! Windows, kept in `testdata/ttscan1033-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/ttscan1033-windows.txt");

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

fn probes() -> Vec<Probe> {
    let mut probes = Vec::new();
    for line in WINDOWS.lines().filter(|line| !line.starts_with('#') && !line.is_empty()) {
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

/// Every probe's bitmap and levels are Windows', but for the ampersand's
/// (`e-amp-*`: Carlito's at 13 pixels, where a stretch between two
/// curves turns on the lower pixel of a column though its middle is
/// nearer the upper one).
#[test]
fn the_probes_are_windows() {
    let probes = probes();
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
    assert_eq!(bitmaps, ["e-amp-4", "e-amp-5", "e-amp-framed", "e-amp-turned", "e-amp-mirrored"], "bitmaps");
    assert_eq!(levels, [""; 0], "levels");
}
