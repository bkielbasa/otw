//! The interpreter's arithmetic against Windows' (#966): the probes of
//! scripts/windows-oracle/tthint966.py, each a glyph whose program
//! measures one thing (a unit vector, a projection, a move along a
//! slanted freedom vector, IUP's and IP's interpolation, the halves of
//! each rounding, SHP, ALIGNPTS, ISECT, the twilight zone, the super
//! roundings, GETINFO; #1034's fourth round: the super roundings of
//! many distances in one glyph, ISECT of lines whose crossing is
//! known; its fifth: ISECT along one number at a time, twilight points
//! along other vectors), and the points
//! GetGlyphOutlineW(GGO_NATIVE) gave of it on Windows, kept in
//! `testdata/tthint966-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const WINDOWS: &str = include_str!("testdata/tthint966-windows.txt");

struct Probe {
    name: String,
    ppem: i32,
    points: Vec<(i16, i16)>,
    code: Vec<u8>,
    /// GGO_NATIVE's points in 64ths (None: not a whole 64th).
    windows: Vec<Option<(i32, i32)>>,
}

fn probes() -> (Vec<i16>, Vec<Probe>) {
    let mut cvt = Vec::new();
    let mut probes: Vec<Probe> = Vec::new();
    for line in WINDOWS.lines() {
        let mut parts = line.split(' ');
        match parts.next() {
            Some("cvt") => cvt = parts.map(|v| v.parse().unwrap()).collect(),
            Some("p") => {
                let (name, ppem, points, code) = (parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap(), parts.next().unwrap_or(""));
                let points = points.split(';').map(|p| p.split_once(',').unwrap()).map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap())).collect();
                let code = (0..code.len() / 2).map(|i| u8::from_str_radix(&code[i * 2..i * 2 + 2], 16).unwrap()).collect();
                probes.push(Probe { name: name.to_string(), ppem: ppem.parse().unwrap(), points, code, windows: Vec::new() });
            }
            Some("w") => {
                let name = parts.next().unwrap();
                let probe = probes.iter_mut().find(|p| p.name == name).unwrap();
                probe.windows = parts
                    .filter(|v| v.contains(','))
                    .map(|v| v.split_once(',').unwrap())
                    .map(|(x, y)| (x.parse::<i64>().unwrap(), y.parse::<i64>().unwrap()))
                    .map(|(x, y)| (x % 1024 == 0 && y % 1024 == 0).then_some(((x / 1024) as i32, (y / 1024) as i32)))
                    .collect();
            }
            _ => {}
        }
    }
    (cvt, probes)
}

/// The probe's glyph: one contour of its points, all on the curve.
fn glyph(points: &[(i16, i16)], code: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let word = |data: &mut Vec<u8>, v: i16| data.extend(v.to_be_bytes());
    let x_min = points.iter().map(|p| p.0).min().unwrap();
    for v in [1, x_min, 0, 0, 0, points.len() as i16 - 1, code.len() as i16] {
        word(&mut data, v);
    }
    data.extend(code);
    data.extend(points.iter().map(|_| 1u8));
    let mut last = 0;
    for p in points {
        word(&mut data, p.0 - last);
        last = p.0;
    }
    last = 0;
    for p in points {
        word(&mut data, p.1 - last);
        last = p.1;
    }
    data
}

/// The points OTW's interpreter leaves.
fn ours(cvt: &[i16], probe: &Probe) -> Vec<(i32, i32)> {
    let glyf = glyph(&probe.points, &probe.code);
    let loca = [0, glyf.len() as u32];
    let cvt: Vec<u8> = cvt.iter().flat_map(|v| v.to_be_bytes()).collect();
    let mut maxp = vec![0u8; 32];
    maxp[16..18].copy_from_slice(&16u16.to_be_bytes());
    maxp[18..20].copy_from_slice(&16u16.to_be_bytes());
    maxp[24..26].copy_from_slice(&512u16.to_be_bytes());
    let prep = [0x41, 1, 0, 0, 0x21];
    let x_min = probe.points.iter().map(|p| p.0).min().unwrap();
    let source = Source { upem: 2048, glyf: &glyf, loca: &loca, advances: &[1024], bearings: &[x_min], cvt: &cvt, fpgm: &prep, prep: &prep, maxp: &maxp, typo: (1800, -500) };
    Size::new(&source, probe.ppem, false).outline(&source, 0).map(|o| o.points).unwrap_or_default()
}

#[test]
fn the_probes_are_windows() {
    let (cvt, probes) = probes();
    assert!(probes.len() > 700);
    let mut wrong: Vec<String> = Vec::new();
    let mut by_kind: Vec<(char, usize, usize)> = Vec::new();
    for probe in &probes {
        let ours = ours(&cvt, probe);
        let same = ours.len() == probe.windows.len() && ours.iter().zip(&probe.windows).all(|(a, b)| Some(*a) == *b);
        let kind = probe.name.chars().next().unwrap();
        match by_kind.iter_mut().find(|k| k.0 == kind) {
            Some(k) => {
                k.1 += 1;
                k.2 += usize::from(!same);
            }
            None => by_kind.push((kind, 1, usize::from(!same))),
        }
        if !same {
            wrong.push(format!("{}: {ours:?}\n  Windows {:?}", probe.name, probe.windows));
        }
    }
    // Still not Windows' (#1034): ISECT's crossing (`x`; `X`: lines
    // whose crossing is known; `I`: one number at a time, the slope of
    // B, the length of A, B's ends, moved, turned, far and nearly
    // parallel). Every other family is Windows' to the 64th: the super
    // roundings (`r`, and `R` and `Q`: 72 distances for each period and
    // phase, 50 for each threshold, the reserved period) and the twilight
    // points (`t`, and `T`: 48 along x, y, a line or the projection
    // vector, with control values far from the points' distances).
    let known = [('x', 11), ('X', 34), ('I', 120)];
    let differ: Vec<(char, usize)> = by_kind.iter().filter(|k| k.2 != 0).map(|k| (k.0, k.2)).collect();
    assert!(differ == known, "{differ:?} differ (known: {known:?}) of {by_kind:?}:\n{}", wrong.join("\n"));
}
