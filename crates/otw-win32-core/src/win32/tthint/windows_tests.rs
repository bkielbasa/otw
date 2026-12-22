//! The interpreter's arithmetic against Windows' (#966): the probes of
//! scripts/windows-oracle/tthint966.py, each a glyph whose program
//! measures one thing (a unit vector, a projection, a move along a
//! slanted freedom vector, IUP's and IP's interpolation, the halves of
//! each rounding, SHP, ALIGNPTS, ISECT, the twilight zone, the super
//! roundings, GETINFO; #1034's fourth round: the super roundings of
//! many distances in one glyph, ISECT of lines whose crossing is
//! known; its fifth: ISECT along one number at a time, twilight points
//! along other vectors; its sixth and seventh: 5400 crossings, sixteen
//! to a glyph, one line along an axis and one number swept, then lines
//! the rule had not seen and lines of no length), and the points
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

fn probes(text: &str) -> (Vec<i16>, Vec<Probe>) {
    let mut cvt = Vec::new();
    let mut probes: Vec<Probe> = Vec::new();
    for line in text.lines() {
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
    Size::new(&source, probe.ppem, Mode::BlackAndWhite).outline(&source, 0).map(|o| o.points).unwrap_or_default()
}

#[test]
fn the_probes_are_windows() {
    let (cvt, probes) = probes(WINDOWS);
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
    // Every family is Windows' to the 64th (#1034: the super roundings
    // `r`, `R`, `Q`, the twilight points `t`, `T`, and ISECT's crossings
    // `x`, `X`, `I`, `J`, `K`).
    let differ: Vec<(char, usize)> = by_kind.iter().filter(|k| k.2 != 0).map(|k| (k.0, k.2)).collect();
    assert!(differ.is_empty(), "{differ:?} differ of {by_kind:?}:\n{}", wrong.join("\n"));
    let crossings: usize = by_kind.iter().filter(|k| "xXIJK".contains(k.0)).map(|k| k.1).sum();
    assert_eq!(crossings, 20 + 108 + 307 + 270 + 71);
}

/// #1204's probes (scripts/windows-oracle/tthint1204.py): MSIRP moving
/// many points of a glyph along slanted freedom vectors (SFVFS's exact
/// ones, SFVTL's normalised ones) with the projection vector along x,
/// along y and slanted, every move from -16 to 16 and those whose
/// quotient ends nearest a half; then the same vectors through MDRP,
/// MIRP, MIAP, ALIGNRP, SCFS, SHP, SHC and IP. Each point is Windows'.
#[test]
fn the_moves_are_windows() {
    let (cvt, probes) = probes(include_str!("testdata/tthint1204-windows.txt"));
    assert_eq!(probes.len(), 352);
    let mut wrong = Vec::new();
    for probe in &probes {
        let ours = ours(&cvt, probe);
        let same = ours.len() == probe.windows.len() && ours.iter().zip(&probe.windows).all(|(a, b)| b.is_none_or(|b| *a == b));
        if !same {
            wrong.push(format!("{}: {ours:?}\n  Windows {:?}", probe.name, probe.windows));
        }
    }
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), probes.len(), wrong.join("\n"));
}

/// A move whose freedom vector's x is the product of the two vectors
/// (the projection vector along x; along y with the freedom vector at
/// 45 degrees) moves x by the distance itself, also when it is negative;
/// any other quotient's x is biased by a half and cut off (#1204: Myf).
#[test]
fn a_move_whose_x_is_the_product_is_exact() {
    let source_free = |free: Point, proj: Point| {
        let mut exec = Exec {
            ppem: 32,
            font_scale: 0x10000,
            scale: 0x10000,
            stack: Vec::new(),
            stack_limit: 0,
            mode: Mode::BlackAndWhite,
            cvt: Vec::new(),
            storage: Vec::new(),
            fdefs: Vec::new(),
            idefs: Vec::new(),
            gs: Gs { free, proj, ..DEFAULT_GS },
            zones: [Zone::default(), Zone::default()],
            code: [&[], &[], &[]],
            started: GLYPH,
            range: GLYPH,
            ip: 0,
            calls: Vec::new(),
            period: 64 << 8,
            phase: 0,
            threshold: 0,
            f_dot_p: 0x4000,
            steps: 0,
            iup_y: false,
        };
        exec.compute_funcs();
        exec
    };
    // Projection along y, freedom at 45 degrees: Windows -110, not -109.
    let exec = source_free((11585, 11585), Y_AXIS);
    assert_eq!(exec.shift(-110), (-110, -110));
    assert_eq!(exec.shift(-1), (-1, -1));
    assert_eq!(exec.shift(37), (37, 37));
    // Projection along x: x is the distance whatever the freedom vector.
    let exec = source_free((14189, 8192), X_AXIS);
    assert_eq!(exec.shift(-181), (-181, -105));
    // The same at 135 degrees: x is minus the product, biased and cut
    // off (Windows 0 for -1, -7 for -8).
    let exec = source_free((-11585, 11585), Y_AXIS);
    assert_eq!(exec.shift(1), (0, 1));
    assert_eq!(exec.shift(8), (-7, 8));
    // At 30 degrees from x: -48.497 is -47, -675.5 is -675.
    let exec = source_free((14189, 8192), Y_AXIS);
    assert_eq!(exec.shift(-28), (-47, -28));
    assert_eq!(exec.shift(-390), (-675, -390));
}

/// ISECT's crossing is the rasteriser's own, not the exact one (#1034):
/// B's slope, rounded divisions, and what lines of no length give.
#[test]
fn a_crossing_goes_by_the_slope_of_b() {
    let b = ((0, -37), (333, 111));
    // B climbs 4 in 9 and crosses y = 0 at x = 83.25. A long A finds
    // it to the 64th or nearly; a short one does not: its two 64ths
    // against the slope are 8/9, taken for 1, and 37 times 2 is 74.
    assert_eq!(crossing((-5000, 0), (5000, 0), b.0, b.1), (83, 0));
    assert_eq!(crossing((-300, 0), (300, 0), b.0, b.1), (82, 0));
    assert_eq!(crossing((-1, 0), (1, 0), b.0, b.1), (73, 0));
    assert_eq!(crossing((0, 0), (2, 0), b.0, b.1), (74, 0));
    assert_eq!(crossing((0, 0), (3, 0), b.0, b.1), (111, 0));
    // The same turned: B's shorter side over its longer one.
    assert_eq!(crossing((0, -1), (0, 1), (-37, 0), (111, 333)), (0, 73));
    // A's direction the other way round: the same from its other end.
    assert_eq!(crossing((300, 0), (-300, 0), b.0, b.1), (84, 0));
    // Halves go away from zero (2.5 is 3, 355.5 from -300 is 56).
    assert_eq!(crossing((-300, 0), (300, 0), (0, -37), (10, 111)), (3, 0));
    assert_eq!(crossing((-300, 0), (300, 0), (0, -37), (222, 111)), (56, 0));
    // A B along an axis is exact, a slanted A rounded once.
    assert_eq!(crossing((0, 0), (512, 256), (15, -200), (15, 400)), (15, 8));
    // Nearly parallel lines cross far away: x4 of the probes.
    assert_eq!(crossing((340, -564), (482, 29), (88, 198), (78, 157)), (21072, 86014));
    // A's two 64ths against a slope of 4 in 9 round to nothing at one
    // 64th: no crossing, the middle of the middles (halves down).
    assert_eq!(crossing((0, 0), (-1, 0), b.0, b.1), (82, 18));
    assert_eq!(crossing((0, 0), (100, 50), (10, 5), (110, 55)), (55, 27));
    // Lines of no length: a B of none is a line along x; an A of none
    // meets a B along an axis at its own place, and no other B.
    assert_eq!(crossing((-91, -41), (41, 70), (69, -50), (69, -50)), (-102, -50));
    assert_eq!(crossing((-63, -11), (-63, -11), (-64, 28), (-64, 28)), (-63, 28));
    assert_eq!(crossing((59, 4), (59, 4), (92, 63), (74, 63)), (59, 63));
    assert_eq!(crossing((-36, -23), (-36, -23), (15, -72), (15, -32)), (15, -23));
    assert_eq!(crossing((-67, 56), (-67, 56), (-21, 57), (-12, 66)), (-42, 58));
    assert_eq!(crossing((-12, -92), (-41, -92), (10, 45), (10, 45)), (-9, -24));
}
