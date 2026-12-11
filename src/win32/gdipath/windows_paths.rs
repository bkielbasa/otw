//! Paths as Windows records them: the calls of Wine's
//! dlls/gdi32/tests/path.c (`test_arcto`, `test_anglearc`,
//! `test_polydraw`, `test_rectangle`, `test_roundrect`, `test_ellipse`,
//! `test_all_functions`) made on OTW, and GetPath's points compared with
//! the ones those tests took on Windows (#324). Like Wine's `ok_path`, the
//! types must match and the points be within 2 of Windows'.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{gdi::DcTarget, nt6::testing::Sparse};

const M: u8 = PT_MOVETO;
const L: u8 = PT_LINETO;
const B: u8 = PT_BEZIERTO;
const LC: u8 = PT_LINETO | PT_CLOSEFIGURE;
const BC: u8 = PT_BEZIERTO | PT_CLOSEFIGURE;

const AD_COUNTERCLOCKWISE: u32 = 1;
const AD_CLOCKWISE: u32 = 2;
const MM_TEXT: u32 = 1;
const MM_ANISOTROPIC: u32 = 8;
const GM_ADVANCED: u32 = 2;

/// A screen-like DC (GetDC(0) in Wine's tests) and the memory its calls
/// read from.
struct Dc {
    ctx: ApiContext,
    memory: Sparse,
    hdc: u32,
}

impl Dc {
    fn new() -> Dc {
        let ctx = ApiContext::default();
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(DcTarget::Info);
        Dc { ctx, memory: Sparse::new(4), hdc }
    }

    fn call(&mut self, name: &str, args: &[u32]) -> u32 {
        let mut all = vec![self.hdc];
        all.extend_from_slice(args);
        crate::win32::dispatch_with_memory(&self.ctx, &mut self.memory, "GDI32.dll", &ImportName::ByName(name.into()), &all, 0)
            .unwrap_or_else(|| panic!("{name} not handled"))
            .value
    }

    fn i(&mut self, name: &str, args: &[i32]) -> u32 {
        self.call(name, &args.iter().map(|&v| v as u32).collect::<Vec<_>>())
    }

    /// The points at 0x1000 (and `kinds` at 0x3000, counts at 0x3800).
    fn points(&mut self, points: &[(i32, i32)]) -> u32 {
        for (i, &(x, y)) in points.iter().enumerate() {
            self.memory.write_u32(0x1000 + i as u32 * 8, x as u32);
            self.memory.write_u32(0x1004 + i as u32 * 8, y as u32);
        }
        0x1000
    }

    fn angle_arc(&mut self, x: i32, y: i32, r: u32, start: f32, sweep: f32) -> u32 {
        self.call("AngleArc", &[x as u32, y as u32, r, start.to_bits(), sweep.to_bits()])
    }

    fn pos(&mut self) -> (i32, i32) {
        self.call("GetCurrentPositionEx", &[0x5000]);
        (self.memory.read_u32(0x5000).unwrap() as i32, self.memory.read_u32(0x5004).unwrap() as i32)
    }

    fn path(&mut self) -> Vec<(i32, i32, u8)> {
        let n = self.call("GetPath", &[0, 0, 0]);
        assert_ne!(n, u32::MAX, "no path");
        self.call("GetPath", &[0x6000, 0x9000, n]);
        let kinds = self.memory.read_bytes(0x9000, n as usize).unwrap();
        (0..n).map(|i| (self.memory.read_u32(0x6000 + i * 8).unwrap() as i32, self.memory.read_u32(0x6004 + i * 8).unwrap() as i32, kinds[i as usize])).collect()
    }
}

/// Wine's `ok_path`: the same number of points, the same types, each
/// point within 2 of Windows'. Beyond Wine's test, at least
/// `at_least_exact` points must be exactly Windows' (948 of the 951 are,
/// #339: two RoundRect points under a mapping that mirrors x, and a
/// Chord's x of 43.44 that Windows takes down where the arcs' rule in
/// `gdipath::Snap::arc` takes it up).
fn ok_path(name: &str, got: &[(i32, i32, u8)], windows: &[(i32, i32, u8)], at_least_exact: usize) {
    let mut wrong = Vec::new();
    for (i, (g, w)) in got.iter().zip(windows).enumerate() {
        if g.2 != w.2 || (g.0 - w.0).abs() > 2 || (g.1 - w.1).abs() > 2 {
            wrong.push(format!("#{i}: {g:?}, Windows {w:?}"));
        }
    }
    assert!(wrong.is_empty() && got.len() == windows.len(), "{name}: {} points, Windows {}; {}", got.len(), windows.len(), wrong.join("; "));
    let exact = got.iter().zip(windows).filter(|(g, w)| g == w).count();
    let off: Vec<String> = got.iter().zip(windows).enumerate().filter(|(_, (g, w))| g != w).map(|(i, (g, w))| format!("#{i}: {g:?}, Windows {w:?}")).collect();
    assert!(exact >= at_least_exact, "{name}: {exact} of {} exact; {}", windows.len(), off.join("; "));
}

#[test]
fn arc_to_is_a_line_to_the_arc_and_its_quarter_arcs() {
    let mut dc = Dc::new();
    dc.call("BeginPath", &[]);
    dc.call("SetArcDirection", &[AD_CLOCKWISE]);
    assert_eq!(dc.i("ArcTo", &[200, 200, 400, 300, 200, 200, 400, 300]), 1);
    // The current position is the arc's end, on the ellipse.
    assert_eq!(dc.pos(), (371, 285));
    dc.call("SetArcDirection", &[AD_COUNTERCLOCKWISE]);
    dc.i("ArcTo", &[210, 210, 390, 290, 390, 290, 210, 210]);
    dc.call("CloseFigure", &[]);
    dc.call("EndPath", &[]);
    ok_path("arcto_path", &dc.path(), ARCTO_PATH, 21);
}

#[test]
fn angle_arc_is_an_arc_to_round_its_centre_with_an_empty_last_quarter() {
    let mut dc = Dc::new();
    dc.call("BeginPath", &[]);
    assert_eq!(dc.angle_arc(300, 300, 100, 45.0, 135.0), 1);
    // 45 to 180 degrees: the quarters end at 90 and 180, and Windows adds a
    // Bézier of no length at (200,300) after them, as Wine's PATH_Arc does.
    assert_eq!(dc.pos(), (200, 300));
    dc.angle_arc(300, 300, 80, 150.0, -180.0);
    dc.call("CloseFigure", &[]);
    dc.call("EndPath", &[]);
    ok_path("anglearc_path", &dc.path(), ANGLEARC_PATH, 21);
    // A negative radius fails.
    let mut dc = Dc::new();
    dc.call("BeginPath", &[]);
    assert_eq!(dc.angle_arc(0, 0, u32::MAX, 0.0, 90.0), 0);
}

#[test]
fn poly_draw_in_a_path_fails_on_a_bad_type_keeping_the_points_before_it() {
    const POINTS: [(i32, i32); 27] = [
        (10, 10), (10, 15), (15, 15), (15, 20), (20, 20), (20, 25), (25, 25), (25, 30), (30, 30), (30, 35), (35, 35), (35, 40), (40, 40), (40, 45),
        (45, 45), (45, 50), (50, 50), (50, 55), (45, 50), (55, 60), (60, 60), (60, 65), (65, 65), (70, 70), (75, 70), (75, 75), (80, 80),
    ];
    const KINDS: [u8; 27] = [L, LC, L, B, L, L, M, L, B, B, B, L, M, L, PT_CLOSEFIGURE, L, M | PT_CLOSEFIGURE, L, L, M | PT_CLOSEFIGURE, L, M | L, L, M, M, M, LC];
    let mut dc = Dc::new();
    dc.i("MoveToEx", &[-20, -20, 0]);
    dc.call("BeginPath", &[]);
    let draw = |dc: &mut Dc, from: usize, n: usize| {
        let va = dc.points(&POINTS[from..from + n]);
        dc.memory.write_bytes(0x3000, &KINDS[from..from + n]);
        dc.call("PolyDraw", &[va, 0x3000, n as u32])
    };
    // A close with no move before it.
    assert_eq!(draw(&mut dc, 0, 2), 1);
    assert_eq!(dc.pos(), (10, 15));
    dc.i("LineTo", &[-10, -10]);
    dc.i("MoveToEx", &[100, 100, 0]);
    dc.i("LineTo", &[95, 95]);
    assert_eq!(draw(&mut dc, 0, 2), 1);
    assert_eq!(dc.pos(), (10, 15));
    // Bad Béziers.
    assert_eq!(draw(&mut dc, 2, 4), 0);
    assert_eq!(draw(&mut dc, 6, 4), 0);
    assert_eq!(dc.pos(), (10, 15));
    assert_eq!(draw(&mut dc, 8, 4), 1);
    assert_eq!(dc.pos(), (35, 40));
    // A bare PT_CLOSEFIGURE, and a move with a close, are bad types.
    assert_eq!(draw(&mut dc, 12, 4), 0);
    assert_eq!(draw(&mut dc, 15, 4), 0);
    assert_eq!(draw(&mut dc, 17, 4), 0);
    assert_eq!(dc.pos(), (35, 40));
    assert_eq!(draw(&mut dc, 20, 3), 1);
    assert_eq!(dc.pos(), (65, 65));
    assert_eq!(draw(&mut dc, 23, 4), 1);
    assert_eq!(dc.pos(), (80, 80));
    dc.call("EndPath", &[]);
    ok_path("polydraw_path", &dc.path(), POLYDRAW_PATH, 31);
}

/// Wine's sequence for Rectangle, RoundRect and Ellipse: the same shapes
/// in GM_COMPATIBLE both ways round, under two anisotropic mappings, then
/// in GM_ADVANCED both ways round. `shape` adds one, the corners' size
/// given.
fn shapes(dc: &mut Dc, shape: &dyn Fn(&mut Dc, [i32; 4], (i32, i32)), round_rect: bool) {
    let set = |dc: &mut Dc, all: bool| {
        let sizes: &[(i32, i32)] = if round_rect { &[(10, 10), (-30, -30), (5, 2), (3, 5), (6, 4), (8, 9), (0, 7)] } else { &[(0, 0); 7] };
        let boxes: &[[i32; 4]] = &[[20, 20, 40, 40], [30, 50, 55, 35], [60, 60, 35, 45], [70, 70, 50, 70], [75, 75, 75, 85], [80, 80, 81, 81], [90, 90, 95, 85]];
        // RoundRect's sequence has a seventh box (no corners), the others six.
        let n = if all { if round_rect { 7 } else { 6 } } else { 2 };
        for k in 0..n {
            shape(dc, boxes[k], sizes[k]);
        }
    };
    set(dc, true);
    dc.call("SetArcDirection", &[AD_CLOCKWISE]);
    if round_rect {
        set(dc, false);
    } else {
        set(dc, true);
    }
    dc.call("SetArcDirection", &[AD_COUNTERCLOCKWISE]);
    dc.call("SetMapMode", &[MM_ANISOTROPIC]);
    let scaled: [[(i32, i32); 2]; 3] = if round_rect { [[(15, 12), (7, 9)], [(15, 12), (3, 4)], [(2, 1), (4, 4)]] } else { [[(0, 0); 2]; 3] };
    dc.i("SetViewportExtEx", &[-2, 2, 0]);
    shape(dc, [20, 20, 40, 40], scaled[0][0]);
    shape(dc, [30, 50, 55, 35], scaled[0][1]);
    dc.i("SetViewportExtEx", &[3, -3, 0]);
    shape(dc, [20, 20, 40, 40], scaled[1][0]);
    shape(dc, [30, 50, 55, 35], scaled[1][1]);
    dc.i("SetWindowExtEx", &[-20, 20, 0]);
    shape(dc, [20, 20, 40, 40], scaled[2][0]);
    shape(dc, [24, 22, 21, 20], scaled[2][1]);
    dc.call("SetMapMode", &[MM_TEXT]);
    dc.call("SetGraphicsMode", &[GM_ADVANCED]);
    set(dc, true);
    dc.call("SetArcDirection", &[AD_CLOCKWISE]);
    if round_rect {
        set(dc, false);
    } else {
        set(dc, true);
    }
    dc.call("SetArcDirection", &[AD_COUNTERCLOCKWISE]);
}

fn shapes_path(name: &str, round_rect: bool) -> Vec<(i32, i32, u8)> {
    let mut dc = Dc::new();
    dc.call("BeginPath", &[]);
    let name = name.to_string();
    shapes(&mut dc, &|dc, b, (w, h)| {
        let mut args = b.to_vec();
        if round_rect {
            args.extend([w, h]);
        }
        dc.i(&name, &args);
    }, round_rect);
    dc.call("EndPath", &[]);
    dc.call("SetMapMode", &[MM_TEXT]);
    dc.path()
}

#[test]
fn rectangles_in_a_path_are_windows_points() {
    let got = shapes_path("Rectangle", false);
    ok_path("rectangle_path", &got, RECTANGLE_PATH, 100);
}

#[test]
fn round_rects_in_a_path_are_windows_points() {
    let got = shapes_path("RoundRect", true);
    ok_path("roundrect_path", &got, ROUNDRECT_PATH, 310);
}

#[test]
fn ellipses_in_a_path_are_windows_points() {
    let got = shapes_path("Ellipse", false);
    ok_path("ellipse_path", &got, ELLIPSE_PATH, 325);
}

#[test]
fn every_call_that_draws_in_a_path_adds_windows_points() {
    let pts = [(10, 10), (20, 10), (10, 20), (20, 20), (30, 30), (40, 20), (20, 30), (30, 40), (10, 50)];
    let kinds = [M, L, B, B, B, L, LC, M, L];
    let mut dc = Dc::new();
    let va = dc.points(&pts);
    for (i, n) in [4u32, 5, 0, 1, 2].iter().enumerate() {
        dc.memory.write_u32(0x3800 + i as u32 * 4, *n);
    }
    dc.memory.write_bytes(0x3000, &kinds);
    dc.call("BeginPath", &[]);
    dc.i("LineTo", &[50, 150]);
    dc.i("MoveToEx", &[50, 50, 0]);
    dc.i("LineTo", &[150, 150]);
    dc.i("LineTo", &[150, 50]);
    dc.i("LineTo", &[50, 50]);
    dc.angle_arc(37, 36, 23, 90.0, 180.0);
    dc.call("Polyline", &[va, 4]);
    dc.i("Arc", &[21, 21, 39, 29, 39, 29, 21, 21]);
    dc.call("PolylineTo", &[va, 4]);
    dc.i("ArcTo", &[23, 23, 37, 27, 37, 27, 23, 23]);
    dc.call("PolyPolyline", &[va, 0x3800, 2]);
    dc.i("Chord", &[42, 43, 57, 66, 39, 29, 21, 21]);
    dc.call("PolyDraw", &[va, 0x3000, 9]);
    dc.i("Pie", &[52, 54, 65, 68, 39, 29, 21, 21]);
    dc.call("Polygon", &[va, 9]);
    dc.i("Ellipse", &[22, 33, 44, 66]);
    dc.i("Rectangle", &[60, 70, 80, 90]);
    dc.i("RoundRect", &[100, 100, 200, 200, 35, 45]);
    dc.call("PolyBezier", &[va, 7]);
    dc.call("PolyPolygon", &[va, 0x3800, 2]);
    dc.call("PolyBezierTo", &[va, 9]);
    dc.i("LineTo", &[150, 150]);
    dc.call("EndPath", &[]);
    let got = dc.path();
    ok_path("all_funcs_path", &got, ALL_FUNCS_PATH, 140);
}

// Windows' points, from Wine's dlls/gdi32/tests/path.c.

/// `arcto_path` (21 points).
pub const ARCTO_PATH: &[(i32, i32, u8)] = &[
    (0, 0, M), (229, 215, L), (248, 205, B), (273, 200, B), (300, 200, B), (355, 200, B), (399, 222, B), (399, 250, B),
    (399, 263, B), (389, 275, B), (370, 285, B), (363, 277, L), (380, 270, B), (389, 260, B), (389, 250, B), (389, 228, B),
    (349, 210, B), (300, 210, B), (276, 210, B), (253, 214, B), (236, 222, BC),
];

/// `anglearc_path` (21 points).
pub const ANGLEARC_PATH: &[(i32, i32, u8)] = &[
    (0, 0, M), (371, 229, L), (352, 211, B), (327, 200, B), (300, 200, B), (245, 200, B), (200, 245, B), (200, 300, B),
    (200, 300, B), (200, 300, B), (200, 300, B), (231, 260, L), (245, 235, B), (271, 220, B), (300, 220, B), (344, 220, B),
    (380, 256, B), (380, 300, B), (380, 314, B), (376, 328, B), (369, 340, BC),
];

/// `polydraw_path` (31 points).
pub const POLYDRAW_PATH: &[(i32, i32, u8)] = &[
    (-20, -20, M), (10, 10, L), (10, 15, LC), (-20, -20, M), (-10, -10, L), (100, 100, M), (95, 95, L), (10, 10, L),
    (10, 15, LC), (100, 100, M), (15, 15, L), (25, 25, M), (25, 30, L), (100, 100, M), (30, 30, B), (30, 35, B),
    (35, 35, B), (35, 40, L), (40, 40, M), (40, 45, L), (35, 40, M), (45, 50, L), (35, 40, M), (50, 55, L),
    (45, 50, L), (35, 40, M), (60, 60, L), (60, 65, M), (65, 65, L), (75, 75, M), (80, 80, LC),
];

/// `rectangle_path` (100 points).
pub const RECTANGLE_PATH: &[(i32, i32, u8)] = &[
    (39, 20, M), (20, 20, L), (20, 39, L), (39, 39, LC), (54, 35, M), (30, 35, L), (30, 49, L), (54, 49, LC),
    (59, 45, M), (35, 45, L), (35, 59, L), (59, 59, LC), (80, 80, M), (80, 80, L), (80, 80, L), (80, 80, LC),
    (39, 39, M), (20, 39, L), (20, 20, L), (39, 20, LC), (54, 49, M), (30, 49, L), (30, 35, L), (54, 35, LC),
    (59, 59, M), (35, 59, L), (35, 45, L), (59, 45, LC), (80, 80, M), (80, 80, L), (80, 80, L), (80, 80, LC),
    (-41, 40, M), (-80, 40, L), (-80, 79, L), (-41, 79, LC), (-61, 70, M), (-110, 70, L), (-110, 99, L), (-61, 99, LC),
    (119, -120, M), (60, -120, L), (60, -61, L), (119, -61, LC), (164, -150, M), (90, -150, L), (90, -106, L), (164, -106, LC),
    (-4, -6, M), (-6, -6, L), (-6, -4, L), (-4, -4, LC), (40, 20, M), (20, 20, L), (20, 40, L), (40, 40, LC),
    (55, 35, M), (30, 35, L), (30, 50, L), (55, 50, LC), (60, 45, M), (35, 45, L), (35, 60, L), (60, 60, LC),
    (70, 70, M), (50, 70, L), (50, 70, L), (70, 70, LC), (75, 75, M), (75, 75, L), (75, 85, L), (75, 85, LC),
    (81, 80, M), (80, 80, L), (80, 81, L), (81, 81, LC), (40, 40, M), (20, 40, L), (20, 20, L), (40, 20, LC),
    (55, 50, M), (30, 50, L), (30, 35, L), (55, 35, LC), (60, 60, M), (35, 60, L), (35, 45, L), (60, 45, LC),
    (70, 70, M), (50, 70, L), (50, 70, L), (70, 70, LC), (75, 85, M), (75, 85, L), (75, 75, L), (75, 75, LC),
    (81, 81, M), (80, 81, L), (80, 80, L), (81, 80, LC),
];

/// `roundrect_path` (312 points).
pub const ROUNDRECT_PATH: &[(i32, i32, u8)] = &[
    (39, 25, M), (39, 22, B), (37, 20, B), (34, 20, B), (25, 20, L), (22, 20, B), (20, 22, B), (20, 25, B),
    (20, 34, L), (20, 37, B), (22, 39, B), (25, 39, B), (34, 39, L), (37, 39, B), (39, 37, B), (39, 34, BC),
    (54, 42, M), (54, 38, B), (49, 35, B), (42, 35, B), (42, 35, L), (35, 35, B), (30, 38, B), (30, 42, B),
    (30, 42, L), (30, 46, B), (35, 49, B), (42, 49, B), (42, 49, L), (49, 49, B), (54, 46, B), (54, 42, BC),
    (59, 46, M), (59, 45, B), (58, 45, B), (57, 45, B), (37, 45, L), (36, 45, B), (35, 45, B), (35, 46, B),
    (35, 58, L), (35, 59, B), (36, 59, B), (37, 59, B), (57, 59, L), (58, 59, B), (59, 59, B), (59, 58, BC),
    (80, 80, M), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, L), (80, 80, B), (80, 80, B), (80, 80, B),
    (80, 80, L), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, L), (80, 80, B), (80, 80, B), (80, 80, BC),
    (94, 85, M), (90, 85, L), (90, 89, L), (94, 89, LC), (39, 34, M), (39, 37, B), (37, 39, B), (34, 39, B),
    (25, 39, L), (22, 39, B), (20, 37, B), (20, 34, B), (20, 25, L), (20, 22, B), (22, 20, B), (25, 20, B),
    (34, 20, L), (37, 20, B), (39, 22, B), (39, 25, BC), (54, 42, M), (54, 46, B), (49, 49, B), (42, 49, B),
    (42, 49, L), (35, 49, B), (30, 46, B), (30, 42, B), (30, 42, L), (30, 38, B), (35, 35, B), (42, 35, B),
    (42, 35, L), (49, 35, B), (54, 38, B), (54, 42, BC), (-41, 52, M), (-41, 45, B), (-47, 40, B), (-56, 40, B),
    (-65, 40, L), (-73, 40, B), (-80, 45, B), (-80, 52, B), (-80, 67, L), (-80, 74, B), (-73, 79, B), (-65, 79, B),
    (-56, 79, L), (-47, 79, B), (-41, 74, B), (-41, 67, BC), (-61, 79, M), (-61, 74, B), (-64, 70, B), (-68, 70, B),
    (-103, 70, L), (-107, 70, B), (-110, 74, B), (-110, 79, B), (-110, 90, L), (-110, 95, B), (-107, 99, B), (-103, 99, B),
    (-68, 99, L), (-64, 99, B), (-61, 95, B), (-61, 90, BC), (119, -102, M), (119, -112, B), (109, -120, B), (97, -120, B),
    (82, -120, L), (70, -120, B), (60, -112, B), (60, -102, B), (60, -79, L), (60, -69, B), (70, -61, B), (82, -61, B),
    (97, -61, L), (109, -61, B), (119, -69, B), (119, -79, BC), (164, -144, M), (164, -147, B), (162, -150, B), (160, -150, B),
    (94, -150, L), (92, -150, B), (90, -147, B), (90, -144, B), (90, -112, L), (90, -109, B), (92, -106, B), (94, -106, B),
    (160, -106, L), (162, -106, B), (164, -109, B), (164, -112, BC), (-4, -6, M), (-4, -6, B), (-4, -6, B), (-4, -6, B),
    (-6, -6, L), (-6, -6, B), (-6, -6, B), (-6, -6, B), (-6, -4, L), (-6, -4, B), (-6, -4, B), (-6, -4, B),
    (-4, -4, L), (-4, -4, B), (-4, -4, B), (-4, -4, BC), (40, 25, M), (40, 22, B), (38, 20, B), (35, 20, B),
    (25, 20, L), (22, 20, B), (20, 22, B), (20, 25, B), (20, 35, L), (20, 38, B), (22, 40, B), (25, 40, B),
    (35, 40, L), (38, 40, B), (40, 38, B), (40, 35, BC), (55, 43, M), (55, 38, B), (49, 35, B), (43, 35, B),
    (43, 35, L), (36, 35, B), (30, 38, B), (30, 43, B), (30, 43, L), (30, 47, B), (36, 50, B), (43, 50, B),
    (43, 50, L), (49, 50, B), (55, 47, B), (55, 43, BC), (60, 46, M), (60, 46, B), (59, 45, B), (58, 45, B),
    (38, 45, L), (36, 45, B), (35, 46, B), (35, 46, B), (35, 59, L), (35, 60, B), (36, 60, B), (38, 60, B),
    (58, 60, L), (59, 60, B), (60, 60, B), (60, 59, BC), (70, 70, M), (70, 70, B), (70, 70, B), (70, 70, B),
    (50, 70, L), (50, 70, B), (50, 70, B), (50, 70, B), (50, 70, L), (50, 70, B), (50, 70, B), (50, 70, B),
    (70, 70, L), (70, 70, B), (70, 70, B), (70, 70, BC), (75, 75, M), (75, 75, B), (75, 75, B), (75, 75, B),
    (75, 75, L), (75, 75, B), (75, 75, B), (75, 75, B), (75, 85, L), (75, 85, B), (75, 85, B), (75, 85, B),
    (75, 85, L), (75, 85, B), (75, 85, B), (75, 85, BC), (81, 81, M), (81, 80, B), (81, 80, B), (81, 80, B),
    (81, 80, L), (80, 80, B), (80, 80, B), (80, 81, B), (80, 81, L), (80, 81, B), (80, 81, B), (81, 81, B),
    (81, 81, L), (81, 81, B), (81, 81, B), (81, 81, BC), (95, 85, M), (90, 85, L), (90, 90, L), (95, 90, LC),
    (40, 35, M), (40, 38, B), (38, 40, B), (35, 40, B), (25, 40, L), (22, 40, B), (20, 38, B), (20, 35, B),
    (20, 25, L), (20, 22, B), (22, 20, B), (25, 20, B), (35, 20, L), (38, 20, B), (40, 22, B), (40, 25, BC),
    (55, 43, M), (55, 47, B), (49, 50, B), (43, 50, B), (43, 50, L), (36, 50, B), (30, 47, B), (30, 43, B),
    (30, 43, L), (30, 38, B), (36, 35, B), (43, 35, B), (43, 35, L), (49, 35, B), (55, 38, B), (55, 43, BC),
];

/// `ellipse_path` (325 points).
pub const ELLIPSE_PATH: &[(i32, i32, u8)] = &[
    (39, 30, M), (39, 24, B), (35, 20, B), (30, 20, B), (24, 20, B), (20, 24, B), (20, 30, B), (20, 35, B),
    (24, 39, B), (30, 39, B), (35, 39, B), (39, 35, B), (39, 30, BC), (54, 42, M), (54, 38, B), (49, 35, B),
    (42, 35, B), (35, 35, B), (30, 38, B), (30, 42, B), (30, 46, B), (35, 49, B), (42, 49, B), (49, 49, B),
    (54, 46, B), (54, 42, BC), (59, 52, M), (59, 48, B), (54, 45, B), (47, 45, B), (40, 45, B), (35, 48, B),
    (35, 52, B), (35, 56, B), (40, 59, B), (47, 59, B), (54, 59, B), (59, 56, B), (59, 52, BC), (80, 80, M),
    (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B),
    (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, BC), (39, 30, M), (39, 35, B), (35, 39, B), (30, 39, B),
    (24, 39, B), (20, 35, B), (20, 30, B), (20, 24, B), (24, 20, B), (30, 20, B), (35, 20, B), (39, 24, B),
    (39, 30, BC), (54, 42, M), (54, 46, B), (49, 49, B), (42, 49, B), (35, 49, B), (30, 46, B), (30, 42, B),
    (30, 38, B), (35, 35, B), (42, 35, B), (49, 35, B), (54, 38, B), (54, 42, BC), (59, 52, M), (59, 56, B),
    (54, 59, B), (47, 59, B), (40, 59, B), (35, 56, B), (35, 52, B), (35, 48, B), (40, 45, B), (47, 45, B),
    (54, 45, B), (59, 48, B), (59, 52, BC), (80, 80, M), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B),
    (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, B), (80, 80, BC),
    (-41, 60, M), (-41, 49, B), (-50, 40, B), (-60, 40, B), (-71, 40, B), (-80, 49, B), (-80, 60, B), (-80, 70, B),
    (-71, 79, B), (-60, 79, B), (-50, 79, B), (-41, 70, B), (-41, 60, BC), (-61, 85, M), (-61, 77, B), (-72, 70, B),
    (-85, 70, B), (-99, 70, B), (-110, 77, B), (-110, 85, B), (-110, 93, B), (-99, 99, B), (-85, 99, B), (-72, 99, B),
    (-61, 93, B), (-61, 85, BC), (119, -90, M), (119, -107, B), (106, -120, B), (90, -120, B), (73, -120, B), (60, -107, B),
    (60, -90, B), (60, -74, B), (73, -61, B), (90, -61, B), (106, -61, B), (119, -74, B), (119, -90, BC), (164, -128, M),
    (164, -140, B), (147, -150, B), (127, -150, B), (107, -150, B), (90, -140, B), (90, -128, B), (90, -116, B), (107, -106, B),
    (127, -106, B), (147, -106, B), (164, -116, B), (164, -128, BC), (-4, -5, M), (-4, -5, B), (-4, -6, B), (-5, -6, B),
    (-6, -6, B), (-6, -5, B), (-6, -5, B), (-6, -4, B), (-6, -4, B), (-5, -4, B), (-4, -4, B), (-4, -4, B),
    (-4, -5, BC), (40, 30, M), (40, 25, B), (36, 20, B), (30, 20, B), (24, 20, B), (20, 25, B), (20, 30, B),
    (20, 36, B), (24, 40, B), (30, 40, B), (36, 40, B), (40, 36, B), (40, 30, BC), (55, 43, M), (55, 38, B),
    (49, 35, B), (43, 35, B), (36, 35, B), (30, 38, B), (30, 43, B), (30, 47, B), (36, 50, B), (43, 50, B),
    (49, 50, B), (55, 47, B), (55, 43, BC), (60, 53, M), (60, 48, B), (54, 45, B), (48, 45, B), (41, 45, B),
    (35, 48, B), (35, 53, B), (35, 57, B), (41, 60, B), (48, 60, B), (54, 60, B), (60, 57, B), (60, 53, BC),
    (70, 70, M), (70, 70, B), (66, 70, B), (60, 70, B), (54, 70, B), (50, 70, B), (50, 70, B), (50, 70, B),
    (54, 70, B), (60, 70, B), (66, 70, B), (70, 70, B), (70, 70, BC), (75, 80, M), (75, 77, B), (75, 75, B),
    (75, 75, B), (75, 75, B), (75, 77, B), (75, 80, B), (75, 83, B), (75, 85, B), (75, 85, B), (75, 85, B),
    (75, 83, B), (75, 80, BC), (81, 81, M), (81, 80, B), (81, 80, B), (81, 80, B), (80, 80, B), (80, 80, B),
    (80, 81, B), (80, 81, B), (80, 81, B), (81, 81, B), (81, 81, B), (81, 81, B), (81, 81, BC), (40, 30, M),
    (40, 36, B), (36, 40, B), (30, 40, B), (24, 40, B), (20, 36, B), (20, 30, B), (20, 24, B), (24, 20, B),
    (30, 20, B), (36, 20, B), (40, 24, B), (40, 30, BC), (55, 43, M), (55, 47, B), (49, 50, B), (43, 50, B),
    (36, 50, B), (30, 47, B), (30, 43, B), (30, 38, B), (36, 35, B), (43, 35, B), (49, 35, B), (55, 38, B),
    (55, 43, BC), (60, 53, M), (60, 57, B), (54, 60, B), (48, 60, B), (41, 60, B), (35, 57, B), (35, 53, B),
    (35, 48, B), (41, 45, B), (48, 45, B), (54, 45, B), (60, 48, B), (60, 53, BC), (70, 70, M), (70, 70, B),
    (66, 70, B), (60, 70, B), (54, 70, B), (50, 70, B), (50, 70, B), (50, 70, B), (54, 70, B), (60, 70, B),
    (66, 70, B), (70, 70, B), (70, 70, BC), (75, 80, M), (75, 83, B), (75, 85, B), (75, 85, B), (75, 85, B),
    (75, 83, B), (75, 80, B), (75, 77, B), (75, 75, B), (75, 75, B), (75, 75, B), (75, 77, B), (75, 80, BC),
    (81, 81, M), (81, 81, B), (81, 81, B), (81, 81, B), (80, 81, B), (80, 81, B), (80, 81, B), (80, 80, B),
    (80, 80, B), (81, 80, B), (81, 80, B), (81, 80, B), (81, 81, BC),
];

/// `all_funcs_path` (141 points).
pub const ALL_FUNCS_PATH: &[(i32, i32, u8)] = &[
    (0, 0, M), (50, 150, L), (50, 50, M), (150, 150, L), (150, 50, L), (50, 50, L), (37, 13, L), (24, 13, B),
    (14, 23, B), (14, 36, B), (14, 49, B), (24, 59, B), (37, 59, B), (37, 59, B), (37, 59, B), (37, 59, B),
    (10, 10, M), (20, 10, L), (10, 20, L), (20, 20, L), (36, 27, M), (37, 26, B), (38, 25, B), (38, 25, B),
    (38, 23, B), (34, 21, B), (30, 21, B), (27, 21, B), (25, 21, B), (24, 22, B), (37, 59, M), (10, 10, L),
    (20, 10, L), (10, 20, L), (20, 20, L), (34, 26, L), (35, 25, B), (36, 25, B), (36, 25, B), (36, 24, B),
    (33, 23, B), (30, 23, B), (28, 23, B), (26, 23, B), (25, 23, B), (10, 10, M), (20, 10, L), (10, 20, L),
    (20, 20, L), (30, 30, M), (40, 20, L), (20, 30, L), (30, 40, L), (10, 50, L), (45, 45, M), (45, 45, B),
    (44, 46, B), (43, 47, BC), (10, 10, M), (20, 10, L), (10, 20, B), (20, 20, B), (30, 30, B), (40, 20, L),
    (20, 30, LC), (30, 40, M), (10, 50, L), (55, 55, M), (54, 55, B), (54, 56, B), (54, 56, B), (58, 61, LC),
    (10, 10, M), (20, 10, L), (10, 20, L), (20, 20, L), (30, 30, L), (40, 20, L), (20, 30, L), (30, 40, L),
    (10, 50, LC), (43, 49, M), (43, 40, B), (38, 33, B), (33, 33, B), (27, 33, B), (22, 40, B), (22, 49, B),
    (22, 58, B), (27, 65, B), (33, 65, B), (38, 65, B), (43, 58, B), (43, 49, BC), (79, 70, M), (60, 70, L),
    (60, 89, L), (79, 89, LC), (199, 122, M), (199, 110, B), (191, 100, B), (182, 100, B), (117, 100, L), (108, 100, B),
    (100, 110, B), (100, 122, B), (100, 177, L), (100, 189, B), (108, 199, B), (117, 199, B), (182, 199, L), (191, 199, B),
    (199, 189, B), (199, 177, BC), (10, 10, M), (20, 10, B), (10, 20, B), (20, 20, B), (30, 30, B), (40, 20, B),
    (20, 30, B), (10, 10, M), (20, 10, L), (10, 20, L), (20, 20, LC), (30, 30, M), (40, 20, L), (20, 30, L),
    (30, 40, L), (10, 50, LC), (10, 50, M), (10, 10, B), (20, 10, B), (10, 20, B), (20, 20, B), (30, 30, B),
    (40, 20, B), (20, 30, B), (30, 40, B), (10, 50, B), (150, 150, L),
];

