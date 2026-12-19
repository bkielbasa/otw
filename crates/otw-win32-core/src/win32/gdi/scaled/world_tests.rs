//! Null-pen rectangles, FillRect and pens under scaling world
//! transforms and mappings (#1036), replayed from what Windows drew:
//! `scripts/windows-oracle/caps1032.c world`, run 50537681171 (Windows
//! Server 2025 and 2022 the same), kept as
//! `testdata/caps1032b-world-windows.txt` (its `rect`, `fillrect` and
//! `pen` cases).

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

fn drawn(ctx: &ApiContext, m: &mut Sparse, dc: u32) -> BTreeSet<(i32, i32)> {
    let mut out = BTreeSet::new();
    for y in 0..SIZE {
        for x in 0..SIZE {
            if gdi(ctx, m, "GetPixel", &[dc, x as u32, y as u32]) & 0xFF_FFFF != 0xFF_FFFF {
                out.insert((x, y));
            }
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
        // The Polyline's corner (above logical y 14): the LineTo below
        // is a one-pixel line whose steps Windows breaks otherwise (#1079).
        let split = {
            let attrs = |m: &mut Sparse| {
                transform(&ctx, m, dc, f[1], f[2]);
                let a = ctx.shared.borrow().gdi.dcs[&dc].attrs.clone();
                untransform(&ctx, m, dc);
                a
            };
            attrs(&mut m).lp_to_dp_exact(0, 14).1
        };
        let above = |p: &BTreeSet<(i32, i32)>| p.iter().copied().filter(|q| (q.1 as f64) < split).collect::<BTreeSet<_>>();
        let ours = drawn(&ctx, &mut m, dc);
        if above(&ours) != above(&windows) {
            wrong.push(format!("{line}\n  OTW:     {:?}\n  Windows: {:?}", above(&ours).difference(&above(&windows)).collect::<Vec<_>>(), above(&windows).difference(&above(&ours)).collect::<Vec<_>>()));
        }
        n += 1;
    }
    assert_eq!(n, 68);
    // Not yet as Windows (#1079): a one-pixel pen's line between
    // fractional points (Windows' steps), a wide pen's polygon at a
    // width that is not whole (7.5 is a circle of radius 60 sixteenths,
    // not the 8-wide one), and some caps at fractional points.
    let known = [
        "world xform 0.75 pen 0",
        "world xform 0.75 pen 1",
        "world xform 0.75 pen 2",
        "world xform 0.75 pen 3",
        "world xform 2.5 pen 3",
        "world xform 48/31,24/23 pen 2",
        "world xform 2+0.25 pen 0",
        "world xform 2+0.25 pen 3",
        "world xform 1+0.5 pen 0",
        "world xform 1+0.5 pen 1",
        "world xform 1+0.5 pen 3",
        "world xform 1+0.25 pen 0",
        "world xform 1+0.25 pen 1",
        "world xform 1+0.25 pen 3",
        "world xform 1.25 pen 0",
        "world xform 1.25 pen 1",
        "world xform 1.25 pen 2",
        "world xform 1.25 pen 3",
        "world map x2.5 pen 3",
    ];
    let names: Vec<&str> = wrong.iter().map(|w| w.lines().next().unwrap()).collect();
    assert_eq!(names, known, "{}", wrong.join("\n"));
}
