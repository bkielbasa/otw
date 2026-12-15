//! WidenPath against Windows (#325): each case of
//! scripts/windows-oracle/widenpath.c made on OTW, GetPath's result
//! compared with the one recorded on Windows (`widen_windows.rs`).
//!
//! Lines along the axes, their caps and corners must be Windows' points
//! exactly. For diagonal lines Windows' own rounding of the sides is
//! not followed, so their points may be a pixel off; round caps and
//! joins and curves are arcs of OTW's own points (see `widen`), so those
//! cases must have Windows' figures and cover the same pixels but for a
//! band a pixel wide along Windows' outline.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{gdi::DcTarget, nt6::testing::Sparse};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Pen {
    /// ExtCreatePen with a solid brush.
    Ext,
    /// CreatePen.
    Plain,
    /// A cosmetic pen from ExtCreatePen (WidenPath fails).
    ExtCosmetic,
    /// PS_USERSTYLE {20, 10}.
    ExtUser,
    /// PS_USERSTYLE {10, 5, 20}.
    ExtUserOdd,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Map {
    None,
    /// MM_ANISOTROPIC, a logical unit two device pixels.
    Iso2,
    /// MM_ANISOTROPIC, two pixels across and one down.
    Aniso21,
    /// GM_ADVANCED, a world transform scaling by two.
    World2,
    /// GM_ADVANCED, the identity.
    Advanced,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Figure {
    Polyline,
    Polygon,
    /// Polyline then CloseFigure.
    PolylineClose,
    PolyBezier,
    /// Rectangle and Ellipse of the two points' box.
    Rectangle,
    Ellipse,
    /// MoveToEx/LineTo twice.
    Two,
    /// A Polyline left in a path not ended.
    Open,
    /// RoundRect of the first two points' box, the third the corners'
    /// size.
    RoundRect,
    /// Chord, Pie and Arc of the first two points' box, the third and
    /// fourth points the radials.
    Chord,
    Pie,
    Arc,
}

pub(super) struct Case {
    name: &'static str,
    pen: Pen,
    style: u32,
    width: i32,
    /// SetMiterLimit's (0: the default, 10).
    miter: i32,
    map: Map,
    figure: Figure,
    points: &'static [(i32, i32)],
    /// GetPath's points, or WidenPath's GetLastError.
    windows: Result<&'static [(i32, i32, u8)], u32>,
}

include!("widen_windows.rs");

const PEN_ENTRIES: u32 = 0x2100;

fn call(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    crate::win32::dispatch_with_memory(ctx, m, "GDI32.dll", &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

/// The case made on OTW: WidenPath's GetPath, or its error.
fn run(c: &Case) -> Result<Vec<(i32, i32, u8)>, u32> {
    let ctx = ApiContext::default();
    let mut m = Sparse::new(4);
    let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
    // LOGBRUSH: solid black.
    for i in 0..3 {
        m.write_u32(0x2000 + i * 4, 0);
    }
    let entries: &[u32] = match c.pen {
        Pen::ExtUser => &[20, 10],
        Pen::ExtUserOdd => &[10, 5, 20],
        _ => &[],
    };
    for (i, e) in entries.iter().enumerate() {
        m.write_u32(PEN_ENTRIES + 4 * i as u32, *e);
    }
    let pen = match c.pen {
        Pen::Plain => call(&ctx, &mut m, "CreatePen", &[c.style, c.width as u32, 0]),
        Pen::ExtCosmetic => call(&ctx, &mut m, "ExtCreatePen", &[c.style, 1, 0x2000, 0, 0]),
        _ => call(&ctx, &mut m, "ExtCreatePen", &[c.style, c.width as u32, 0x2000, entries.len() as u32, if entries.is_empty() { 0 } else { PEN_ENTRIES }]),
    };
    assert_ne!(pen, 0, "{}: no pen", c.name);
    if c.miter != 0 {
        call(&ctx, &mut m, "SetMiterLimit", &[hdc, (c.miter as f32).to_bits(), 0]);
    }
    match c.map {
        Map::None => {}
        Map::Iso2 | Map::Aniso21 => {
            call(&ctx, &mut m, "SetMapMode", &[hdc, 8]);
            call(&ctx, &mut m, "SetWindowExtEx", &[hdc, 1, 1, 0]);
            call(&ctx, &mut m, "SetViewportExtEx", &[hdc, 2, if c.map == Map::Iso2 { 2 } else { 1 }, 0]);
        }
        Map::Advanced => {
            call(&ctx, &mut m, "SetGraphicsMode", &[hdc, 2]);
        }
        Map::World2 => {
            call(&ctx, &mut m, "SetGraphicsMode", &[hdc, 2]);
            for (i, v) in [2.0f32, 0.0, 0.0, 2.0, 0.0, 0.0].iter().enumerate() {
                m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
            }
            assert_eq!(call(&ctx, &mut m, "SetWorldTransform", &[hdc, 0x2800]), 1);
        }
    }
    call(&ctx, &mut m, "SelectObject", &[hdc, pen]);
    for (i, &(x, y)) in c.points.iter().enumerate() {
        m.write_u32(0x1000 + i as u32 * 8, x as u32);
        m.write_u32(0x1004 + i as u32 * 8, y as u32);
    }
    let p = |i: usize| [c.points[i].0 as u32, c.points[i].1 as u32];
    let n = c.points.len() as u32;
    call(&ctx, &mut m, "BeginPath", &[hdc]);
    match c.figure {
        Figure::Polyline | Figure::Open => call(&ctx, &mut m, "Polyline", &[hdc, 0x1000, n]),
        Figure::Polygon => call(&ctx, &mut m, "Polygon", &[hdc, 0x1000, n]),
        Figure::PolylineClose => {
            call(&ctx, &mut m, "Polyline", &[hdc, 0x1000, n]);
            call(&ctx, &mut m, "CloseFigure", &[hdc])
        }
        Figure::PolyBezier => call(&ctx, &mut m, "PolyBezier", &[hdc, 0x1000, n]),
        Figure::Rectangle => call(&ctx, &mut m, "Rectangle", &[hdc, p(0)[0], p(0)[1], p(1)[0], p(1)[1]]),
        Figure::Ellipse => call(&ctx, &mut m, "Ellipse", &[hdc, p(0)[0], p(0)[1], p(1)[0], p(1)[1]]),
        Figure::RoundRect => call(&ctx, &mut m, "RoundRect", &[hdc, p(0)[0], p(0)[1], p(1)[0], p(1)[1], p(2)[0], p(2)[1]]),
        Figure::Chord | Figure::Pie | Figure::Arc => {
            let name = match c.figure {
                Figure::Chord => "Chord",
                Figure::Pie => "Pie",
                _ => "Arc",
            };
            call(&ctx, &mut m, name, &[hdc, p(0)[0], p(0)[1], p(1)[0], p(1)[1], p(2)[0], p(2)[1], p(3)[0], p(3)[1]])
        }
        Figure::Two => {
            for k in [0, 2] {
                call(&ctx, &mut m, "MoveToEx", &[hdc, p(k)[0], p(k)[1], 0]);
                call(&ctx, &mut m, "LineTo", &[hdc, p(k + 1)[0], p(k + 1)[1]]);
            }
            1
        }
    };
    if c.figure != Figure::Open {
        call(&ctx, &mut m, "EndPath", &[hdc]);
    }
    ctx.shared.borrow_mut().last_error = 0;
    if call(&ctx, &mut m, "WidenPath", &[hdc]) == 0 {
        return Err(ctx.shared.borrow().last_error);
    }
    let count = call(&ctx, &mut m, "GetPath", &[hdc, 0, 0, 0]);
    call(&ctx, &mut m, "GetPath", &[hdc, 0x10000, 0x20000, count]);
    let kinds = m.read_bytes(0x20000, count as usize).unwrap_or_default();
    Ok((0..count).map(|i| (m.read_u32(0x10000 + i * 8).unwrap() as i32, m.read_u32(0x10004 + i * 8).unwrap() as i32, kinds[i as usize])).collect())
}

/// How a case is compared with Windows.
#[derive(Debug, PartialEq)]
enum Check {
    /// The same points.
    Exact,
    /// The same types, each point within a pixel.
    Pixel,
    /// The same figures, covering the same pixels but for a band a
    /// pixel wide along Windows' outline (as many pixels as the outline
    /// is long): each side within a pixel of Windows'.
    Area,
}

fn check(c: &Case) -> Check {
    // A round join matters only where there are corners.
    let corners = c.points.len() > 2 || matches!(c.figure, Figure::Polygon | Figure::PolylineClose | Figure::Rectangle);
    let round = c.style & gdipen::PS_ENDCAP_MASK == gdipen::PS_ENDCAP_ROUND || (corners && c.style & gdipen::PS_JOIN_MASK == gdipen::PS_JOIN_ROUND);
    let diagonal = c.points.windows(2).any(|w| w[0].0 != w[1].0 && w[0].1 != w[1].1);
    match c.figure {
        Figure::Ellipse | Figure::PolyBezier | Figure::RoundRect | Figure::Chord | Figure::Pie | Figure::Arc => Check::Area,
        _ if round => Check::Area,
        _ if diagonal => Check::Pixel,
        _ => Check::Exact,
    }
}

/// The figures of a path's points (each from its move).
fn figures(points: &[(i32, i32, u8)]) -> Vec<&[(i32, i32, u8)]> {
    let starts: Vec<usize> = points.iter().enumerate().filter(|p| p.1 .2 == PT_MOVETO).map(|p| p.0).collect();
    starts.iter().enumerate().map(|(i, &s)| &points[s..starts.get(i + 1).copied().unwrap_or(points.len())]).collect()
}

/// The pixels a path's points cover, filled by winding.
fn pixels(points: &[(i32, i32, u8)]) -> std::collections::BTreeSet<(i32, i32)> {
    let path = Path { points: points.iter().map(|&(x, y, t)| (x as f32, y as f32, t)).collect(), ..Path::default() };
    let mut set = std::collections::BTreeSet::new();
    for (y, x0, x1) in fill_spans(&path, (0, 0), true) {
        for x in x0..x1 {
            set.insert((x, y));
        }
    }
    set
}

/// The length of a closed figure's outline.
fn perimeter(f: &[(i32, i32, u8)]) -> f64 {
    (0..f.len()).map(|i| {
        let (a, b) = (f[i], f[(i + 1) % f.len()]);
        f64::from((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2)).sqrt()
    }).sum()
}

/// Why OTW's points are not Windows' as the case's check asks, if not.
fn compare(c: &Case, got: &[(i32, i32, u8)], windows: &[(i32, i32, u8)]) -> Option<String> {
    match check(c) {
        Check::Exact => (got != windows).then(|| format!("{got:?}")),
        Check::Pixel => {
            let close = got.len() == windows.len() && got.iter().zip(windows).all(|(g, w)| g.2 == w.2 && (g.0 - w.0).abs() <= 1 && (g.1 - w.1).abs() <= 1);
            (!close).then(|| format!("{got:?}"))
        }
        Check::Area => {
            let (gf, wf) = (figures(got), figures(windows));
            let closed = |f: &[(i32, i32, u8)]| f.last().is_some_and(|p| p.2 & PT_CLOSEFIGURE != 0);
            if gf.len() != wf.len() || !gf.iter().all(|f| closed(f)) {
                return Some(format!("{} figures, Windows {}: {got:?}", gf.len(), wf.len()));
            }
            let (a, b) = (pixels(got), pixels(windows));
            let margin = wf.iter().map(|f| perimeter(f)).sum::<f64>().ceil() as usize;
            let off = a.symmetric_difference(&b).count();
            (off > margin).then(|| format!("{off} pixels differ of {} (margin {margin}): {got:?}", b.len()))
        }
    }
}

#[test]
fn widen_path_makes_windows_outlines() {
    let mut wrong = Vec::new();
    let mut exact = 0;
    for c in CASES {
        match (run(c), c.windows) {
            (Ok(got), Ok(windows)) => {
                if let Some(why) = compare(c, &got, windows) {
                    wrong.push(format!("{} ({:?}): {why}\n    Windows {windows:?}", c.name, check(c)));
                }
                exact += usize::from(got == windows);
            }
            (Err(e), Err(w)) if e == w => exact += 1,
            (got, windows) => wrong.push(format!("{}: {got:?}, Windows {windows:?}", c.name)),
        }
    }
    assert!(wrong.is_empty(), "{} of {} cases unlike Windows:\n{}", wrong.len(), CASES.len(), wrong.join("\n"));
    // Every case but the round, curved and diagonal ones is exact.
    let need = CASES.iter().filter(|c| c.windows.is_err() || check(c) == Check::Exact).count();
    assert!(exact >= need, "{exact} exact, {need} expected");
}

#[test]
fn every_kind_of_case_is_checked() {
    // The cases hold what #325 asked for: each cap and join, odd widths,
    // open and closed figures, dashes, scaling mappings, failures.
    let names: Vec<&str> = CASES.iter().map(|c| c.name).collect();
    for name in ["l4_square_miter", "acute_miter100", "square10_closefigure", "dash4", "userstyle4", "aniso21", "world2", "cosmetic", "open_path", "uturn"] {
        assert!(names.contains(&name), "{name}");
    }
    assert!(CASES.iter().filter(|c| check(c) == Check::Exact).count() >= 30);
}
