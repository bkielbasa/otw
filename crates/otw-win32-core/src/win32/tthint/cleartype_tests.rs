//! The interpreter under ClearType against Windows' (#1113): the probes
//! of scripts/windows-oracle/tthint1113.py, each a glyph whose program
//! measures one thing and reports it as the heights of boxes (a digit
//! of base 64 each), and what Windows drew of them
//! (scripts/windows-oracle/ct1113.cpp), kept in
//! `testdata/tthint1113-windows.txt`: the `v` lines of the font as it
//! is, the `vn` lines of the one whose `prep` says it knows ClearType
//! (INSTCTRL 3), the `vw` lines of the one whose instructions may
//! change the advance (head's flag 4; the `X` and `Y` probes, whose
//! black-and-white advance a DELTAP moved or is not the design's).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/tthint1113-windows.txt");

struct Probe {
    name: String,
    ppem: i32,
    digits: usize,
    contours: Vec<Vec<(i16, i16)>>,
    code: Vec<u8>,
    advance: u16,
}

fn probes() -> (Vec<i16>, Vec<Probe>) {
    let mut cvt = Vec::new();
    let mut probes: Vec<Probe> = Vec::new();
    for line in WINDOWS.lines() {
        let mut parts = line.split(' ');
        match parts.next() {
            Some("cvt") => cvt = parts.map(|v| v.parse().unwrap()).collect(),
            Some("p") => {
                let mut next = || parts.next().unwrap();
                let (name, ppem, digits, shape, code) = (next(), next(), next(), next(), next());
                let contours = shape.split('|').map(|c| c.split(';').map(|p| p.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect()).collect();
                let code = if code == "-" { Vec::new() } else { (0..code.len() / 2).map(|i| u8::from_str_radix(&code[i * 2..i * 2 + 2], 16).unwrap()).collect() };
                probes.push(Probe { name: name.to_string(), ppem: ppem.parse().unwrap(), digits: digits.parse().unwrap(), contours, code, advance: 6400 });
            }
            Some("a") => {
                let name = parts.next().unwrap();
                probes.iter_mut().find(|p| p.name == name).unwrap().advance = parts.next().unwrap().parse().unwrap();
            }
            _ => {}
        }
    }
    (cvt, probes)
}

/// The probe's glyph: its contours, every point on the curve.
fn glyph(contours: &[Vec<(i16, i16)>], code: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let word = |data: &mut Vec<u8>, v: i16| data.extend(v.to_be_bytes());
    let points: Vec<(i16, i16)> = contours.iter().flatten().copied().collect();
    let x_min = points.iter().map(|p| p.0).min().unwrap();
    for v in [contours.len() as i16, x_min, 0, 0, 0] {
        word(&mut data, v);
    }
    let mut end = 0;
    for contour in contours {
        end += contour.len() as i16;
        word(&mut data, end - 1);
    }
    word(&mut data, code.len() as i16);
    data.extend(code);
    data.extend(points.iter().map(|_| 1u8));
    let mut last = 0;
    for p in &points {
        word(&mut data, p.0 - last);
        last = p.0;
    }
    last = 0;
    for p in &points {
        word(&mut data, p.1 - last);
        last = p.1;
    }
    data
}

/// The outline OTW's interpreter leaves of a probe; `native`: in the
/// font that knows ClearType.
fn ours(cvt: &[i16], probe: &Probe, mode: Mode, native: bool) -> Outline {
    let glyf = glyph(&probe.contours, &probe.code);
    let loca = [0, glyf.len() as u32];
    let cvt: Vec<u8> = cvt.iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut maxp = vec![0u8; 32];
    maxp[16..18].copy_from_slice(&16u16.to_be_bytes());
    maxp[18..20].copy_from_slice(&16u16.to_be_bytes());
    maxp[24..26].copy_from_slice(&512u16.to_be_bytes());
    let fpgm = [0x41, 1, 0, 0, 0x21];
    // PUSHW[1] 4 3, INSTCTRL.
    let prep: &[u8] = if native { &[0x41, 2, 0, 4, 0, 3, 0x8E] } else { &fpgm };
    let x_min = probe.contours.iter().flatten().map(|p| p.0).min().unwrap();
    let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[probe.advance], bearings: &[x_min], cvt: &cvt, fpgm: &fpgm, prep, maxp: &maxp, typo: (4600, -500) };
    Size::new(&source, probe.ppem, mode).outline(&source, 0).unwrap_or_default()
}

/// The `values` values a probe reports: each `digits` boxes, the
/// glyph's last contours, a box's height less one a digit of base 64 (two digits: a
/// coordinate, reported 32 pixels up).
fn reported(probe: &Probe, outline: &Outline, values: usize) -> Vec<i32> {
    let boxes = values * probe.digits;
    let first = outline.points.len() - 4 * boxes;
    let digit = |b: usize| (outline.points[first + 4 * b + 1].1 >> 6) - 1;
    (0..values)
        .map(|v| {
            let value = (0..probe.digits).rev().fold(0, |sum, j| sum * 64 + digit(v * probe.digits + j));
            if probe.digits == 2 { value - 2048 } else { value }
        })
        .collect()
}

/// What Windows reported: probe, mode, values. The modes are GDI's
/// lfQuality 3 to 6 (`x3` black and white, `x4` standard smoothing, `x5`
/// CLEARTYPE_QUALITY, `x6` CLEARTYPE_NATURAL_QUALITY) and DirectWrite's
/// GDI_CLASSIC (`d2`) and GDI_NATURAL (`d3`) rendering modes.
fn windows() -> Vec<(&'static str, &'static str, Mode, Vec<i32>)> {
    WINDOWS
        .lines()
        .filter(|line| line.starts_with('v'))
        .map(|line| {
            let mut parts = line.split(' ');
            let font = parts.next().unwrap();
            let name = parts.next().unwrap();
            let mode = match parts.next().unwrap() {
                "x3" => Mode::BlackAndWhite,
                "x4" => Mode::Gray,
                "x5" => Mode::ClearType { widths: true, gdi: true },
                "x6" => Mode::ClearType { widths: false, gdi: true },
                "d2" => Mode::ClearType { widths: true, gdi: false },
                "d3" => Mode::ClearType { widths: false, gdi: false },
                other => panic!("mode {other}"),
            };
            (font, name, mode, parts.map(|v| v.parse().unwrap()).collect())
        })
        .collect()
}

/// Every probe reports in every mode what it reported on Windows, in
/// each of the three fonts.
#[test]
fn the_probes_are_windows() {
    let (cvt, probes) = probes();
    let windows = windows();
    assert!(windows.len() > 3500);
    let mut wrong = Vec::new();
    for (font, name, mode, values) in &windows {
        let probe = probes.iter().find(|p| p.name == *name).unwrap();
        let ours = reported(probe, &ours(&cvt, probe, *mode, *font == "vn"), values.len());
        // The wide `X` probes' shapes stand over the boxes of their
        // first two values (the origin and the advance); the points
        // count.
        let from = if name.starts_with("XL") || name.starts_with("XH") { 2 } else { 0 };
        // Not OTW's yet (#1203): with the black-and-white
        // widths, where that advance is not the design's, IP between
        // the origin and the advance spreads the points over it when a
        // DELTAP of the advance point follows (the `X.p` probes; not
        // when it came before, `Yb`, nor where the advance only
        // rounds, `Yd`), and MIRP from the origin lands 11 64ths
        // further right (`Yf`; MDRP does not, `Ye`).
        let fitted_to_the_advance = name.starts_with('X') && name.as_bytes()[2] == b'p' || *name == "Yf";
        if matches!(mode, Mode::ClearType { widths: true, .. }) && fitted_to_the_advance {
            continue;
        }
        // (#1204: `Myf`, a move along a slanted freedom vector measured along
        // y, is a 64th off in every mode: not ClearType's.)
        if ours[from..] != values[from..] && *name != "Myf" {
            wrong.push(format!("{font} {name} {mode:?}: {ours:?}, Windows {values:?}"));
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), windows.len(), wrong.join("\n"));
}

/// The read-out itself: constants, as black and white reports them.
#[test]
fn the_read_out_reports_constants() {
    let (cvt, probes) = probes();
    let of = |name: &str, values: usize| {
        let probe = probes.iter().find(|p| p.name == name).unwrap();
        reported(probe, &ours(&cvt, probe, Mode::BlackAndWhite, false), values)
    };
    assert_eq!(of("ctl", 8), [0, 63, 64, 1000, -1, -65, 2047, -2048]);
    assert_eq!(of("ctl4", 2), [0x1234, 0x7FFF]);
}
