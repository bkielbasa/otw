//! Null-pen rectangles, FillRect and pens under scaling world
//! transforms and mappings (#1036), replayed from what Windows drew:
//! `scripts/windows-oracle/caps1032.c world`, run 50537681171 (Windows
//! Server 2025 and 2022 the same), kept as
//! `testdata/caps1032b-world-windows.txt` (its `rect`, `fillrect` and
//! `pen` cases); and one-pixel lines under a transform that only moves
//! and dotted ones (#1104): `caps1032.c line1104`, run 50826682287, kept
//! as `testdata/caps1104-line-windows.txt`.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::{
    kernel::pe::ImportName,
    win32::{nt6::testing::Sparse, ApiContext, GuestMemory},
};
use std::collections::BTreeSet;

const WORLD: &str = include_str!("../../testdata/caps1032b-world-windows.txt");
const LINE1104: &str = include_str!("../../testdata/caps1104-line-windows.txt");
const SIZE: i32 = 64;
const BMI: u32 = 0x00F0_0000;
const BITS: u32 = 0x00F0_0100;
const ARGS: u32 = 0x00F0_0400;

fn gdi(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "GDI32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn user(ctx: &ApiContext, memory: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, memory, "USER32.dll", &ImportName::ByName(name.into()), args, 0)
        .unwrap_or_else(|| panic!("{name} not handled"))
        .value
}

fn canvas(ctx: &ApiContext, m: &mut Sparse) -> u32 {
    let dc = gdi(ctx, m, "CreateCompatibleDC", &[0]);
    let mut bmi: Vec<u8> = [40u32, SIZE as u32, (-SIZE) as u32].iter().flat_map(|v| v.to_le_bytes()).collect();
    bmi.extend(1u16.to_le_bytes());
    bmi.extend(32u16.to_le_bytes());
    bmi.extend([0u8; 24]);
    m.write_bytes(BMI, &bmi);
    let bitmap = gdi(ctx, m, "CreateDIBSection", &[dc, BMI, 0, BITS, 0, 0]);
    gdi(ctx, m, "SelectObject", &[dc, bitmap]);
    gdi(ctx, m, "PatBlt", &[dc, 0, 0, SIZE as u32, SIZE as u32, 0x00FF_0062]);
    dc
}

/// The probe's transforms and mappings by name.
fn transform(ctx: &ApiContext, m: &mut Sparse, dc: u32, kind: &str, name: &str) {
    if kind == "xform" {
        let (sx, sy, dx, dy): (f32, f32, f32, f32) = match name {
            "2" => (2.0, 2.0, 0.0, 0.0),
            "0.5+8,6" => (0.5, 0.5, 8.0, 6.0),
            "1.5" => (1.5, 1.5, 0.0, 0.0),
            "0.75" => (0.75, 0.75, 0.0, 0.0),
            "2.5" => (2.5, 2.5, 0.0, 0.0),
            "48/31,24/23" => (48.0 / 31.0, 24.0 / 23.0, 0.0, 0.0),
            "2+0.25" => (2.0, 2.0, 0.25, 0.25),
            "1+0.5" => (1.0, 1.0, 0.5, 0.5),
            "1+0.25" => (1.0, 1.0, 0.25, 0.75),
            "1.25" => (1.25, 1.25, 0.0, 0.0),
            "1" => (1.0, 1.0, 0.0, 0.0),
            other => panic!("xform {other}"),
        };
        let x: Vec<u8> = [sx, 0.0, 0.0, sy, dx, dy].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes(ARGS, &x);
        gdi(ctx, m, "SetGraphicsMode", &[dc, 2]);
        gdi(ctx, m, "SetWorldTransform", &[dc, ARGS]);
    } else {
        let (wx, wy, vx, vy) = match name {
            "x2" => (1, 1, 2, 2),
            "x0.5" => (2, 2, 1, 1),
            "x1.5" => (2, 2, 3, 3),
            "48/31,24/23" => (31, 23, 48, 24),
            "x0.75" => (4, 4, 3, 3),
            "x2.5" => (2, 2, 5, 5),
            other => panic!("map {other}"),
        };
        gdi(ctx, m, "SetMapMode", &[dc, 8]);
        gdi(ctx, m, "SetWindowExtEx", &[dc, wx, wy, 0]);
        gdi(ctx, m, "SetViewportExtEx", &[dc, vx, vy, 0]);
    }
}

fn untransform(ctx: &ApiContext, m: &mut Sparse, dc: u32) {
    let id: Vec<u8> = [1.0f32, 0.0, 0.0, 1.0, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
    m.write_bytes(ARGS, &id);
    gdi(ctx, m, "SetWorldTransform", &[dc, ARGS]);
    gdi(ctx, m, "SetGraphicsMode", &[dc, 1]);
    gdi(ctx, m, "SetMapMode", &[dc, 1]);
}

/// The pixels that are not white, from the canvas's bits (a 32-bit
/// top-down section, what GetPixel reads once the DC is back to
/// MM_TEXT: 4096 GetPixel calls a case were most of the tests' time, #937).
fn drawn(_ctx: &ApiContext, m: &mut Sparse, _dc: u32) -> BTreeSet<(i32, i32)> {
    let bits = m.read_u32(BITS).unwrap();
    let pixels = m.read_bytes(bits, (SIZE * SIZE * 4) as usize).unwrap();
    let mut out = BTreeSet::new();
    for (i, pixel) in pixels.chunks_exact(4).enumerate() {
        if pixel[..3] != [0xFF; 3] {
            out.insert((i as i32 % SIZE, i as i32 / SIZE));
        }
    }
    out
}

/// The box and count the probe prints of a set of pixels.
fn summary(p: &BTreeSet<(i32, i32)>) -> String {
    if p.is_empty() {
        return "nothing".into();
    }
    let (l, r) = (p.iter().map(|q| q.0).min().unwrap(), p.iter().map(|q| q.0).max().unwrap());
    let (t, b) = (p.iter().map(|q| q.1).min().unwrap(), p.iter().map(|q| q.1).max().unwrap());
    format!("box {l} {t} {} {} n {}", r + 1, b + 1, p.len())
}

#[test]
fn null_pen_rectangles_and_fill_rect_scale_as_on_windows() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let mut wrong = Vec::new();
    let mut n = 0;
    for line in WORLD.lines().filter(|l| l.starts_with("world ")) {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f[3] != "rect" && f[3] != "fillrect" {
            continue;
        }
        let r: Vec<i32> = f[4].split(',').map(|v| v.parse().unwrap()).collect();
        let dc = canvas(&ctx, &mut m);
        transform(&ctx, &mut m, dc, f[1], f[2]);
        let brush = gdi(&ctx, &mut m, "GetStockObject", &[4]);
        if f[3] == "rect" {
            let null_pen = gdi(&ctx, &mut m, "GetStockObject", &[8]);
            gdi(&ctx, &mut m, "SelectObject", &[dc, null_pen]);
            gdi(&ctx, &mut m, "SelectObject", &[dc, brush]);
            gdi(&ctx, &mut m, "Rectangle", &[dc, r[0] as u32, r[1] as u32, r[2] as u32, r[3] as u32]);
        } else {
            let bytes: Vec<u8> = r.iter().flat_map(|v| v.to_le_bytes()).collect();
            m.write_bytes(ARGS + 0x40, &bytes);
            user(&ctx, &mut m, "FillRect", &[dc, ARGS + 0x40, brush]);
        }
        untransform(&ctx, &mut m, dc);
        let got = format!("{} {}", f[..5].join(" "), summary(&drawn(&ctx, &mut m, dc)));
        if got != line {
            wrong.push(format!("{line}\n  OTW: {got}"));
        }
        n += 1;
    }
    assert_eq!(n, 204);
    assert!(wrong.is_empty(), "{} of {n} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn pens_scale_with_the_world_transform_and_the_mapping() {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let mut wrong = Vec::new();
    let mut lines = WORLD.lines().peekable();
    let mut n = 0;
    while let Some(line) = lines.next() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() != 5 || f[3] != "pen" {
            continue;
        }
        // Windows' grid: a box, then its rows.
        let mut windows = BTreeSet::new();
        let mut left = 0;
        while let Some(l) = lines.peek().filter(|l| !l.starts_with("world ")) {
            if let Some(b) = l.strip_prefix("  box ") {
                left = b.split_whitespace().next().unwrap().parse().unwrap();
            } else if let Some((y, row)) = l.trim_start().split_once(' ') {
                let y: i32 = y.parse().unwrap();
                windows.extend(row.chars().enumerate().filter(|c| c.1 == '#').map(|(i, _)| (left + i as i32, y)));
            }
            lines.next();
        }
        let dc = canvas(&ctx, &mut m);
        transform(&ctx, &mut m, dc, f[1], f[2]);
        let pen = gdi(&ctx, &mut m, "CreatePen", &[0, f[4].parse().unwrap(), 0]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        let pts: Vec<u8> = [2i32, 4, 16, 4, 16, 12].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes(ARGS + 0x80, &pts);
        gdi(&ctx, &mut m, "Polyline", &[dc, ARGS + 0x80, 3]);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, 1, 16, 0]);
        gdi(&ctx, &mut m, "LineTo", &[dc, 13, 19]);
        untransform(&ctx, &mut m, dc);
        // The whole picture, the one-pixel LineTo under the Polyline
        // too (#1104).
        let ours = drawn(&ctx, &mut m, dc);
        if ours != windows {
            wrong.push(format!("{line}\n  OTW:     {:?}\n  Windows: {:?}", ours.difference(&windows).collect::<Vec<_>>(), windows.difference(&ours).collect::<Vec<_>>()));
        }
        n += 1;
    }
    assert_eq!(n, 68);
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The pixels after ` :` of a caps1104-line row.
fn listed(row: &str) -> BTreeSet<(i32, i32)> {
    let pair = |t: &str| t.split_once(',').map(|(x, y)| (x.parse().unwrap(), y.parse().unwrap()));
    row.split_once(" :").unwrap().1.split_whitespace().filter_map(pair).collect()
}

#[test]
fn line_to_under_a_transform_that_only_moves_draws_between_whole_pixels() {
    // `move1104 CALL FX,FY : x,y ...` (`caps1032.c line1104`, run
    // 50826682287): a line from 2,3 to 9,3 and on to 9,8 on a new DC
    // moved FX,FY sixteenths. LineTo cuts the move's fraction off (moved
    // back a quarter it is a pixel left and up); Polyline, PolylineTo
    // and a stroked path keep it. A DC that had a scaling transform
    // before (`used`) is no different, and GM_COMPATIBLE cannot be set
    // while the transform is (`compat`).
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let mut wrong = Vec::new();
    let mut n = 0;
    for row in LINE1104.lines().filter(|l| l.starts_with("move1104 ")) {
        let f: Vec<&str> = row.split_whitespace().collect();
        let (fx, fy) = f[2].split_once(',').unwrap();
        let (fx, fy): (f32, f32) = (fx.parse().unwrap(), fy.parse().unwrap());
        let dc = canvas(&ctx, &mut m);
        let pen = gdi(&ctx, &mut m, "CreatePen", &[0, 0, 0]);
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SetGraphicsMode", &[dc, 2]);
        let set = |m: &mut Sparse, x: [f32; 6]| {
            let bytes: Vec<u8> = x.iter().flat_map(|v| v.to_le_bytes()).collect();
            m.write_bytes(ARGS, &bytes);
            gdi(&ctx, m, "SetWorldTransform", &[dc, ARGS])
        };
        if f[1] == "used" {
            set(&mut m, [2.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
        }
        set(&mut m, [1.0, 0.0, 0.0, 1.0, fx / 16.0, fy / 16.0]);
        if f[1] == "compat" {
            assert_eq!(gdi(&ctx, &mut m, "SetGraphicsMode", &[dc, 1]), 0, "{row}");
        }
        let pts: Vec<u8> = [2i32, 3, 9, 3, 9, 8].iter().flat_map(|v| v.to_le_bytes()).collect();
        m.write_bytes(ARGS + 0x80, &pts);
        match f[1] {
            "polyline" => {
                gdi(&ctx, &mut m, "Polyline", &[dc, ARGS + 0x80, 3]);
            }
            "polylineto" => {
                gdi(&ctx, &mut m, "MoveToEx", &[dc, 2, 3, 0]);
                gdi(&ctx, &mut m, "PolylineTo", &[dc, ARGS + 0x88, 2]);
            }
            call => {
                if call == "path" {
                    gdi(&ctx, &mut m, "BeginPath", &[dc]);
                }
                gdi(&ctx, &mut m, "MoveToEx", &[dc, 2, 3, 0]);
                gdi(&ctx, &mut m, "LineTo", &[dc, 9, 3]);
                gdi(&ctx, &mut m, "LineTo", &[dc, 9, 8]);
                if call == "path" {
                    gdi(&ctx, &mut m, "EndPath", &[dc]);
                    gdi(&ctx, &mut m, "StrokePath", &[dc]);
                }
            }
        }
        untransform(&ctx, &mut m, dc);
        let (ours, windows) = (drawn(&ctx, &mut m, dc), listed(row));
        if ours != windows {
            wrong.push(format!("{row}\n  OTW:     {:?}\n  Windows: {:?}", ours.difference(&windows).collect::<Vec<_>>(), windows.difference(&ours).collect::<Vec<_>>()));
        }
        n += 1;
    }
    assert_eq!(n, 42);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn dotted_one_pixel_lines_count_their_dots_along_windows_pixels() {
    // `dot1104 STYLE X0,Y0 X1,Y1 : x,y ...`: LineTo in MM_TEXT with a
    // PS_DOT (2) or PS_DASH (1) CreatePen or a cosmetic PS_ALTERNATE (8)
    // ExtCreatePen, the background transparent: the pattern runs along
    // the pixels a solid line has, the upper or left one where the line
    // passes between two (#1104).
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let mut wrong = Vec::new();
    let mut n = 0;
    for row in LINE1104.lines().filter(|l| l.starts_with("dot1104 ")) {
        let f: Vec<&str> = row.split_whitespace().collect();
        let point = |t: &str| t.split_once(',').map(|(x, y)| (x.parse::<u32>().unwrap(), y.parse::<u32>().unwrap())).unwrap();
        let (style, a, b) = (f[1].parse::<u32>().unwrap(), point(f[2]), point(f[3]));
        let dc = canvas(&ctx, &mut m);
        let pen = if style == 8 {
            let brush: Vec<u8> = [0u32, 0, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
            m.write_bytes(ARGS, &brush);
            gdi(&ctx, &mut m, "ExtCreatePen", &[8, 1, ARGS, 0, 0])
        } else {
            gdi(&ctx, &mut m, "CreatePen", &[style, 1, 0])
        };
        gdi(&ctx, &mut m, "SelectObject", &[dc, pen]);
        gdi(&ctx, &mut m, "SetBkMode", &[dc, 1]);
        gdi(&ctx, &mut m, "MoveToEx", &[dc, a.0, a.1, 0]);
        gdi(&ctx, &mut m, "LineTo", &[dc, b.0, b.1]);
        let (ours, windows) = (drawn(&ctx, &mut m, dc), listed(row));
        if ours != windows {
            wrong.push(format!("{row}\n  OTW:     {:?}\n  Windows: {:?}", ours.difference(&windows).collect::<Vec<_>>(), windows.difference(&ours).collect::<Vec<_>>()));
        }
        n += 1;
    }
    assert_eq!(n, 24);
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}
