//! Rectangle, Ellipse and RoundRect with PS_INSIDEFRAME pens 0 to 5
//! wide without a turn and under scales uneven in x and y, against
//! Windows (#1372): the scripts/windows-oracle/caps1032.c probe's
//! `inside1372` round (notes caps1372.md).
//! testdata/caps1372-inside-windows.txt has, for CreatePen's and
//! ExtCreatePen's (geometric, flat, mitred) PS_INSIDEFRAME pens and the
//! solid pen 1 wide, three boxes and 43 setups, the call's path in
//! sixteenths and, drawn with a grey brush on a fresh DC 160 pixels
//! square, the count and box of the pen's and of the brush's pixels.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Cases whose pen's or brush's box differs from Windows' (#1458).
const EXCUSED_PIXELS: usize = 13;
/// Cases whose pen's or brush's count or box differs (#1458).
const EXCUSED_COUNTS: usize = 34;

const LINES: &str = include_str!("../../testdata/caps1372-inside-windows.txt");

/// The probe's setups: GM_ADVANCED's world transform, or an
/// MM_ANISOTROPIC mapping (window and viewport extents, viewport
/// origin), and AD_CLOCKWISE.
struct Setup {
    world: Option<[f32; 6]>,
    map: Option<[u32; 6]>,
    clockwise: bool,
}

fn setup(name: &str) -> Setup {
    let w = |x: [f32; 6]| Setup { world: Some(x), map: None, clockwise: false };
    let m = |x: [i32; 6]| Setup { world: None, map: Some(x.map(|v| v as u32)), clockwise: false };
    match name {
        "text" => Setup { world: None, map: None, clockwise: false },
        "textcw" => Setup { world: None, map: None, clockwise: true },
        "advanced" => w([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        "x2" => w([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        "x2y1" => w([2.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        "x1y2" => w([1.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        "x3y2" => w([3.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
        "x1.5" => w([1.5, 0.0, 0.0, 1.5, 0.0, 0.0]),
        "x0.5" => w([0.5, 0.0, 0.0, 0.5, 0.0, 0.0]),
        "x0.5y2" => w([0.5, 0.0, 0.0, 2.0, 0.0, 0.0]),
        "x2y0.5" => w([2.0, 0.0, 0.0, 0.5, 0.0, 0.0]),
        "flipx" => w([-1.0, 0.0, 0.0, 1.0, 60.0, 0.0]),
        "flipy" => w([1.0, 0.0, 0.0, -1.0, 0.0, 60.0]),
        "map2,1" => m([1, 1, 2, 1, 0, 0]),
        "map1.5,2" => m([2, 2, 3, 4, 0, 0]),
        "map0.5,1.5" => m([4, 4, 2, 6, 0, 0]),
        "map1,-1" => m([1, 1, 1, -1, 0, 60]),
        "x2y1rot30" => w([1.732_051, 1.0, -0.5, 0.866_025, 55.0, 43.0]),
        "rot30x2y1" => w([1.732_051, 0.5, -1.0, 0.866_025, 65.0, 53.0]),
        "x0.5y2rot30" => w([0.433_013, 0.25, -1.0, 1.732_051, 91.0, 40.0]),
        "x2y0.5rot30" => w([1.732_051, 1.0, -0.25, 0.433_013, 50.0, 51.0]),
        "rot30x0.5y2" => w([0.433_013, 1.0, -0.25, 1.732_051, 76.0, 25.0]),
        "rot30x2y0.5" => w([1.732_051, 0.25, -1.0, 0.433_013, 65.0, 66.0]),
        "x1.5y0.8rot30" => w([1.299_038, 0.75, -0.4, 0.692_82, 62.0, 51.0]),
        "x0.8y1.5rot30" => w([0.692_82, 0.4, -0.75, 1.299_038, 81.0, 46.0]),
        "shear" => w([1.0, 0.0, 0.5, 1.0, 50.0, 60.0]),
        "sheary" => w([1.0, 0.5, 0.0, 1.0, 60.0, 50.0]),
        "x1.25" => w([1.25, 0.0, 0.0, 1.25, 0.0, 0.0]),
        "x1.375" => w([1.375, 0.0, 0.0, 1.375, 0.0, 0.0]),
        "x1.45" => w([1.45, 0.0, 0.0, 1.45, 0.0, 0.0]),
        "x1.49" => w([1.49, 0.0, 0.0, 1.49, 0.0, 0.0]),
        "shear0.8" => w([1.0, 0.0, 0.8, 1.0, 20.0, 20.0]),
        "shear0.9" => w([1.0, 0.0, 0.9, 1.0, 20.0, 20.0]),
        "shear1" => w([1.0, 0.0, 1.0, 1.0, 20.0, 20.0]),
        "sheary0.9" => w([1.0, 0.9, 0.0, 1.0, 20.0, 20.0]),
        "map1.25" => m([4, 4, 5, 5, 0, 0]),
        "map1.375" => m([8, 8, 11, 11, 0, 0]),
        "map1.45" => m([20, 20, 29, 29, 0, 0]),
        "map1.25,3" => m([4, 4, 5, 12, 0, 0]),
        "map3,0.5" => m([2, 2, 6, 1, 0, 0]),
        "advmap0.5,2" => Setup { world: Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), map: Some([2, 2, 1, 4, 0, 0]), clockwise: false },
        "advmap2,0.5" => Setup { world: Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), map: Some([2, 2, 4, 1, 0, 0]), clockwise: false },
        "x0.5y2map2,0.5" => Setup { world: Some([0.5, 0.0, 0.0, 2.0, 0.0, 0.0]), map: Some([2, 2, 4, 1, 0, 0]), clockwise: false },
        other => panic!("setup {other}"),
    }
}

struct Case {
    head: &'static str,
    setup: &'static str,
    pen: &'static str,
    width: u32,
    shape: &'static str,
    args: Vec<i32>,
    path: Vec<(i32, i32)>,
    /// The pen's and the brush's pixels: count, left, top, right, bottom.
    px: [[i32; 5]; 2],
}

fn cases() -> Vec<Case> {
    LINES
        .lines()
        .map(|l| {
            let (head, rest) = l.split_once(": ").unwrap();
            let f: Vec<&str> = head.split_whitespace().collect();
            assert_eq!(f[0], "inside1372");
            let args = f[5..].iter().flat_map(|p| p.split(',')).map(|v| v.parse().unwrap()).collect();
            let (path, px) = rest.split_once(" | px ").unwrap();
            let mut r = path.split_whitespace();
            let count: usize = r.next().unwrap().parse().unwrap();
            let path: Vec<(i32, i32)> = r
                .map(|p| {
                    let (x, y) = p.split_once(',').unwrap();
                    (x.parse().unwrap(), y.parse().unwrap())
                })
                .collect();
            assert_eq!(path.len(), count, "{head}");
            let v: Vec<i32> = px.split_whitespace().map(|v| v.parse().unwrap()).collect();
            let px = [[v[0], v[1], v[2], v[3], v[4]], [v[5], v[6], v[7], v[8], v[9]]];
            Case { head, setup: f[1], pen: f[2], width: f[3].parse().unwrap(), shape: f[4], args, path, px }
        })
        .collect()
}

/// A fresh DC 160 pixels square set up as the case's, its pen selected.
fn dc_of(c: &Case, brush: bool) -> Dc {
    let mut dc = Dc::sized(160);
    let hdc = dc.hdc;
    if brush {
        dc.brush(Some(0x80_8080));
    }
    for i in 0..3 {
        dc.m.write_u32(0x2000 + i * 4, 0);
    }
    let pen = match c.pen {
        "pen" => dc.call("CreatePen", &[0, 1, 0]),
        "inside" => dc.call("CreatePen", &[6, c.width, 0]),
        "extinside" => dc.call("ExtCreatePen", &[0x10000 | 6 | 0x200 | 0x2000, c.width, 0x2000, 0, 0]),
        other => panic!("pen {other}"),
    };
    assert_ne!(pen, 0, "{}", c.head);
    dc.call("SelectObject", &[hdc, pen]);
    let s = setup(c.setup);
    if let Some(x) = s.world {
        dc.call("SetGraphicsMode", &[hdc, 2]);
        for (i, v) in x.iter().enumerate() {
            dc.m.write_u32(0x2800 + 4 * i as u32, v.to_bits());
        }
        assert_eq!(dc.call("SetWorldTransform", &[hdc, 0x2800]), 1);
    }
    if let Some([wx, wy, vx, vy, ox, oy]) = s.map {
        dc.call("SetMapMode", &[hdc, 8]);
        dc.call("SetWindowExtEx", &[hdc, wx, wy, 0]);
        dc.call("SetViewportExtEx", &[hdc, vx, vy, 0]);
        dc.call("SetViewportOrgEx", &[hdc, ox, oy, 0]);
    }
    if s.clockwise {
        dc.call("SetArcDirection", &[hdc, 2]);
    }
    dc
}

fn call_shape(dc: &mut Dc, c: &Case) {
    let name = match c.shape {
        "rectangle" => "Rectangle",
        "ellipse" => "Ellipse",
        "roundrect" => "RoundRect",
        other => panic!("shape {other}"),
    };
    let mut call = vec![dc.hdc];
    call.extend(c.args.iter().map(|&v| v as u32));
    assert_eq!(dc.call(name, &call), 1, "{}", c.head);
}

fn path_of(c: &Case) -> Vec<(i32, i32)> {
    let mut dc = dc_of(c, false);
    dc.call("BeginPath", &[dc.hdc]);
    call_shape(&mut dc, c);
    dc.call("EndPath", &[dc.hdc]);
    dc.points16().into_iter().map(|(x, y, _)| (x, y)).collect()
}

/// Count and box of a set of pixels, as the probe prints them.
fn summary(p: &Pixels) -> [i32; 5] {
    if p.is_empty() {
        return [0; 5];
    }
    let (l, r) = (p.iter().map(|q| q.0).min().unwrap(), p.iter().map(|q| q.0).max().unwrap());
    let (t, b) = (p.iter().map(|q| q.1).min().unwrap(), p.iter().map(|q| q.1).max().unwrap());
    [p.len() as i32, l, t, r + 1, b + 1]
}

fn pixels_of(c: &Case) -> [[i32; 5]; 2] {
    let mut dc = dc_of(c, true);
    call_shape(&mut dc, c);
    let (pen, brush) = dc.pixels();
    [summary(&pen), summary(&brush)]
}

/// Checks `same` for every case: those whose solid pen 1 wide (same
/// setup, shape and box) is Windows' must be Windows' too, but in the
/// setups `known` names; the others fail for what any pen does there,
/// not for the inside frame. Gives the groups that differ, strictly, and
/// how many cases are excused.
fn check(same: impl Fn(&Case) -> bool, known: &[&str]) -> (Vec<String>, usize) {
    let all = cases();
    let mut reference: BTreeMap<(&str, &str, &[i32]), bool> = BTreeMap::new();
    let results: Vec<bool> = all.iter().map(&same).collect();
    for (c, &ok) in all.iter().zip(&results) {
        if c.pen == "pen" {
            reference.insert((c.setup, c.shape, &c.args[..]), ok);
        }
    }
    let mut tally: BTreeMap<String, [u32; 2]> = BTreeMap::new();
    let mut excused = 0;
    for (c, &ok) in all.iter().zip(&results) {
        if !reference[&(c.setup, c.shape, &c.args[..])] || known.contains(&c.setup) {
            excused += usize::from(!ok);
            continue;
        }
        let t = tally.entry(format!("{} {} {}", c.setup, c.pen, c.shape)).or_default();
        t[0] += 1;
        t[1] += u32::from(ok);
    }
    (tally.iter().filter(|(_, t)| t[0] != t[1]).map(|(k, t)| format!("{k}: {} of {}", t[1], t[0])).collect(), excused)
}

/// Every path is Windows' to the sixteenth, also scaled by 1.45 and 1.49
/// and in a mapping of 1.45, whose boxes fall between sixteenths: the
/// Ellipses' and RoundRects' quarters are built from the box's corners
/// (#1384).
#[test]
fn inside_frame_paths_without_a_turn_and_under_uneven_scales_are_windows() {
    let all = cases();
    assert_eq!(all.len(), 5031);
    let (differ, excused) = check(|c| {
        let ours = path_of(c);
        if ours != c.path {
            eprintln!("{}\n  windows {:?}\n  ours    {:?}", c.head, c.path, ours);
        }
        ours == c.path
    }, &[]);
    assert_eq!(differ, Vec::<String>::new());
    assert_eq!(excused, 0);
}

/// Without a turn too an Ellipse's and a RoundRect's quarters are built
/// each from its corner of the box in sixteenths, the half axes made whole
/// upwards, not round the box's middle (#1384).
#[test]
fn quarters_without_a_turn_are_built_from_the_box_corners() {
    let shape = |setup: &'static str, shape: &'static str, args: Vec<i32>| {
        path_of(&Case { head: "", setup, pen: "pen", width: 1, shape, args, path: Vec::new(), px: [[0; 5]; 2] })
    };
    // Scaled by 1.45: 116 to 696 by 209 to 464 (208.8 rounded); V is 128
    // (255 halved upwards), so the right end is 128 down from the top
    // right corner, the left 128 up from the bottom left, both controls
    // 71 above their own ends.
    assert_eq!(
        shape("x1.45", "ellipse", vec![5, 9, 30, 20]),
        [
            (696, 337), (696, 266), (567, 209), (406, 209), (245, 209), (116, 266), (116, 336),
            (116, 407), (245, 464), (406, 464), (567, 464), (696, 407), (696, 337)
        ]
    );
    // Scaled by 1.49 (143 to 620 by 167 to 524): U 239, the top end 381
    // for the first quarter and 382 for the second, whose control is
    // ceil(k · 239) = 132 from its own end, 250; the corners 7 wide are
    // U · 7/20 = 83.65, 84 sixteenths: 536 and 227 on the top side.
    assert_eq!(shape("x1.49", "ellipse", vec![6, 7, 26, 22])[1..5], [(620, 247), (513, 167), (381, 167), (250, 167)]);
    assert_eq!(shape("x1.49", "roundrect", vec![6, 7, 26, 22, 7, 9])[3..6], [(536, 167), (227, 167), (180, 167)]);
}

/// The boxes of the pen's and the brush's pixels are Windows' in every
/// case (#1385: a pen is its logical circle through the world
/// transform, a one-pixel pen's Rectangle its corners rounded up or,
/// under a turn or a shear, its path's four lines), but ExtCreatePen's
/// geometric mitred pen of 0 round a Rectangle under a shear or a
/// turned uneven scale, a pixel off at a sharp corner (#1458). Counts
/// too, but in [`EXCUSED_COUNTS`] cases, a pixel or a few off.
#[test]
fn inside_frame_pixels_without_a_turn_and_under_uneven_scales_are_windows_boxes() {
    let (mut boxes, mut counts) = (Vec::new(), 0);
    for c in cases() {
        let ours = pixels_of(&c);
        if ours.iter().zip(&c.px).any(|(a, b)| a[1..] != b[1..]) {
            eprintln!("{}\n  windows {:?}\n  ours    {:?}", c.head, c.px, ours);
            boxes.push(c.head);
        }
        counts += usize::from(ours != c.px);
    }
    let excused = |h: &str| h.contains(" extinside 0 rectangle ") && ["shear", "rot30"].iter().any(|s| h.split(' ').nth(1).unwrap().contains(s));
    assert_eq!(boxes.iter().filter(|h| !excused(h)).collect::<Vec<_>>(), Vec::<&&str>::new());
    assert_eq!(boxes.len(), EXCUSED_PIXELS);
    assert_eq!(counts, EXCUSED_COUNTS);
}

/// One case each of what #1385 settled, its pixels' counts and boxes
/// Windows' to the pixel (the probe's lines): a pen is its logical circle
/// through the world transform, so 1 across and 2 down under x1y2 (140
/// pixels, the Rectangle's top and bottom two rows high), an ellipse under
/// a turned uneven scale or a shear; a one-pixel pen's Rectangle has its
/// corners rounded up to whole pixels (scaled by 1.25: 6.25 is 7), and
/// is the parallelogram's four lines under a shear. Without a world
/// transform, and under GM_ADVANCED's identity, nothing moved.
#[test]
fn pens_are_their_circle_through_the_world_transform() {
    let all = cases();
    for head in [
        "inside1372 text pen 1 rectangle 6,7 26,22",
        "inside1372 advanced inside 3 ellipse 6,7 26,22",
        "inside1372 x1y2 pen 1 rectangle 6,7 26,22",
        "inside1372 x2y1rot30 pen 1 ellipse 6,7 26,22",
        "inside1372 shear pen 1 rectangle 6,7 26,22",
        "inside1372 shear inside 2 ellipse 6,7 26,22",
        "inside1372 x1.25 pen 1 rectangle 5,9 30,20",
        "inside1372 x1.45 inside 0 rectangle 12,5 23,37",
    ] {
        let c = all.iter().find(|c| c.head == head).unwrap();
        assert_eq!(pixels_of(c), c.px, "{head}");
    }
}

/// The rules above, one case each (#1372).
#[test]
fn which_inside_frame_pens_move_a_box_in() {
    let rect = |setup: &'static str, pen: &'static str, width: u32| {
        path_of(&Case { head: "", setup, pen, width, shape: "rectangle", args: vec![6, 7, 26, 22], path: Vec::new(), px: [[0; 5]; 2] })
    };
    // CreatePen's pen of 0 or 1 is any one-pixel pen in MM_TEXT: the box
    // not moved and less its right and bottom edges; one of 2 moves it.
    assert_eq!(rect("text", "inside", 1), rect("text", "pen", 1));
    assert_eq!(rect("text", "inside", 0), [(400, 112), (96, 112), (96, 336), (400, 336)]);
    assert_eq!(rect("text", "inside", 2), [(400, 128), (112, 128), (112, 336), (400, 336)]);
    // ExtCreatePen's geometric pen of 1 moves it half a pixel, one of 0
    // by nothing, both keeping the edges.
    assert_eq!(rect("text", "extinside", 1), [(408, 120), (104, 120), (104, 344), (408, 344)]);
    assert_eq!(rect("text", "extinside", 0), [(416, 112), (96, 112), (96, 352), (416, 352)]);
    // More than a pixel on the device, in sixteenths rounded and then to
    // pixels halves up: scaled by 1.45 (23.2) a pen of 1 moves nothing,
    // by 1.49 (23.84) it moves the box.
    assert_eq!(rect("x1.45", "inside", 1), rect("x1.45", "pen", 1));
    assert_ne!(rect("x1.49", "inside", 1), rect("x1.49", "pen", 1));
    // Under a world transform the longer logical axis counts: 2 down
    // moves a pen of 1, 1.414 down (sheared by all of y) does not.
    assert_eq!(rect("x0.5y2", "inside", 1)[0], (204, 240));
    assert_eq!(rect("shear1", "inside", 1), rect("shear1", "pen", 1));
    // Without one only x counts: a mapping of 0.5 across and 1.5 down
    // leaves a pen of 2, also in GM_ADVANCED's identity.
    assert_eq!(rect("map0.5,1.5", "inside", 2), rect("map0.5,1.5", "pen", 1));
    assert_eq!(rect("advmap0.5,2", "inside", 2), rect("advmap0.5,2", "pen", 1));
    // A move of a fraction above a quarter of a sixteenth goes up, a
    // corner at a time, so scaled by 1.45 the box is a parallelogram.
    assert_eq!(rect("x1.45", "extinside", 1), [(592, 174), (151, 174), (150, 498), (591, 498)]);
}
