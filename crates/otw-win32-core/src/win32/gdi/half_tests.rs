//! A device measure that comes to a half logical unit (#1441, #1472):
//! `testdata/half1441-windows.txt` is what scripts/windows-oracle/ext1454.c
//! rounds 1441 and 1441b printed on Windows Server 2025 and 2022, 64- and
//! 32-bit alike (runs 51190068493 and 51190827524): MS Sans Serif -13,
//! the stock System font and Arial -13 on DCs where a logical unit is two
//! thirds of a pixel up the page and 1/48 to 40/3 of one along it
//! (MM_ISOTROPIC and MM_ANISOTROPIC, and a GM_ADVANCED world transform),
//! their TEXTMETRIC height and ascent, "X"'s extent and DPtoLP of (13, 13).
//! TEXTMETRIC's 19.5 is 19 or 20 as DPtoLP's (the single precision
//! inverse, each scale the other over the determinant) but for a DC that
//! scales both ways alike, where it is the reciprocal's (20); the extent
//! is the reciprocal's always (20).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;

const WINDOWS_1441: &str = include_str!("testdata/half1441-windows.txt");

const MM_ISOTROPIC: u32 = 7;

/// A DC's mapping: (map mode, window, viewport) or a world transform.
#[derive(Clone, Copy, Debug)]
enum Setup {
    Map(u32, (i32, i32), (i32, i32)),
    World(f32, f32),
}

/// Round 1441's cases by name, as ext1454.c's `halves`.
fn case(name: &str) -> Setup {
    let iso = |w: i32, h: i32, vx: i32, vy: i32| Setup::Map(MM_ISOTROPIC, (w, h), (vx, vy));
    let aniso = |w: i32, h: i32, vx: i32, vy: i32| Setup::Map(MM_ANISOTROPIC, (w, h), (vx, vy));
    match name {
        "iso3/2x2" => iso(3, 3, 2, 2),
        "aniso3/2x2" => aniso(3, 3, 2, 2),
        "aniso3/1x2" => aniso(3, 3, 1, 2),
        "aniso3/2x1" => aniso(3, 3, 2, 1),
        "aniso3/3x2" => aniso(3, 3, 3, 2),
        "aniso3/4x2" => aniso(3, 3, 4, 2),
        "iso3/4x2" => iso(3, 3, 4, 2),
        "iso3/2x-2" => iso(3, 3, 2, -2),
        "iso30/20x20" => iso(30, 30, 20, 20),
        "iso3x6/2x4" => iso(3, 6, 2, 4),
        "iso10/1x1" => iso(10, 10, 1, 1),
        "aniso10/1x1" => aniso(10, 10, 1, 1),
        "iso100/1x1" => iso(100, 100, 1, 1),
        "world2/3" => Setup::World(2.0 / 3.0, 2.0 / 3.0),
        "world1/3x2/3" => Setup::World(1.0 / 3.0, 2.0 / 3.0),
        _ => panic!("no case {name}"),
    }
}

/// A line's DC: its label, its setup, each font's (height, ascent, extent
/// cx, extent cy) and DPtoLP of (13, 13) where the line has it.
struct Line {
    label: String,
    setup: Setup,
    fonts: Vec<(String, [i32; 4])>,
    dp: Option<(i32, i32)>,
}

fn lines() -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for line in WINDOWS_1441.lines() {
        let (head, tail) = line.split_once(": ").unwrap();
        let words: Vec<&str> = tail.split(' ').collect();
        let n = |i: usize| -> i32 { words[i].parse().unwrap() };
        if let Some(name) = head.strip_prefix("half1441 ") {
            if words[0] != "font" {
                continue;
            }
            let font = (words[1].to_string(), [n(3), n(4), n(6), n(7)]);
            match out.last_mut() {
                Some(last) if last.label == name => last.fonts.push(font),
                _ => out.push(Line { label: name.into(), setup: case(name), fonts: vec![font], dp: None }),
            }
        } else {
            let mut head = head.split(' ').skip(1);
            let (kind, a, b) = (head.next().unwrap(), head.next().unwrap().parse::<i32>().unwrap(), head.next().unwrap().parse::<i32>().unwrap());
            let setup = match kind {
                "aniso" => Setup::Map(MM_ANISOTROPIC, (a, 3), (b, 2)),
                "world" => Setup::World(a as f32 / 48.0, 2.0 / 3.0),
                _ => Setup::Map(MM_ANISOTROPIC, (1, a), (1, b)),
            };
            let fonts = (0..3).map(|f| (words[f * 5].to_string(), [n(f * 5 + 1), n(f * 5 + 2), n(f * 5 + 3), n(f * 5 + 4)])).collect();
            out.push(Line { label: format!("{kind} {a} {b}"), setup, fonts, dp: Some((n(16), n(17))) });
        }
    }
    out
}

fn set_up(ctx: &ApiContext, memory: &mut Reads, setup: Setup) -> u32 {
    let hdc = gdi(ctx, memory, "CreateCompatibleDC", &[0]);
    match setup {
        Setup::Map(map, w, v) => {
            gdi(ctx, memory, "SetMapMode", &[hdc, map]);
            gdi(ctx, memory, "SetWindowExtEx", &[hdc, w.0 as u32, w.1 as u32, 0]);
            gdi(ctx, memory, "SetViewportExtEx", &[hdc, v.0 as u32, v.1 as u32, 0]);
        }
        Setup::World(x, y) => {
            gdi(ctx, memory, "SetGraphicsMode", &[hdc, 2]);
            let xform: Vec<u8> = [x, 0.0, 0.0, y, 0.0, 0.0].iter().flat_map(|v| v.to_le_bytes()).collect();
            memory.write_bytes(0x600, &xform);
            gdi(ctx, memory, "SetWorldTransform", &[hdc, 0x600]);
        }
    }
    hdc
}

/// OTW's height, ascent and "X"'s extent of a font on the DC.
fn ours(ctx: &ApiContext, memory: &mut Reads, hdc: u32, font: &str) -> [i32; 4] {
    match font {
        "mssans13" => select_font(ctx, memory, hdc, "MS Sans Serif", 400, -13, 0),
        "systemstock" => {
            let stock = gdi(ctx, memory, "GetStockObject", &[13]);
            gdi(ctx, memory, "SelectObject", &[hdc, stock]);
        }
        _ => select_font(ctx, memory, hdc, "Arial", 400, -13, 0),
    }
    gdi(ctx, memory, "GetTextMetricsW", &[hdc, 0x900]);
    let tm = ints(memory, 0x900, 2);
    memory.write_bytes(0x1000, &[b'X', 0]);
    gdi(ctx, memory, "GetTextExtentPoint32W", &[hdc, 0x1000, 1, 0xA00]);
    let ext = ints(memory, 0xA00, 2);
    [tm[0], tm[1], ext[0], ext[1]]
}

/// The raster fonts' TEXTMETRIC height and ascent and "X"'s extent are
/// Windows' on the rounds' DCs: 19.5 units of MS Sans Serif's cell of 13
/// is 19 or 20 by the inverse as the DC's scale along the page rounds it
/// (20 where both scales are two thirds), the extent's height 20 always;
/// MM_ISOTROPIC's window 3 by 3 to viewport 4 by 2 is 2 by 2. Where a
/// logical unit is 10/7 to 12 pixels up the page MS Sans Serif -13 is a
/// strike of 13 to 17 pixels at an em OTW's mapper fits another strike to
/// (`strikes`, not the rounding, #1489): those 17 lines are named, with the
/// System font's one below.
#[test]
fn a_raster_fonts_halves_are_windows() {
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in lines() {
        for (font, windows) in line.fonts.iter().filter(|(f, _)| f != "arial13") {
            // (A context of its own: a raster face OTW stretched for
            // another DC must not stand in for this one's.)
            let (ctx, mut memory) = setup();
            let hdc = set_up(&ctx, &mut memory, line.setup);
            let got = ours(&ctx, &mut memory, hdc, font);
            checked += 1;
            if got != *windows {
                wrong.push(format!("{} {font}", line.label));
            }
        }
    }
    assert_eq!(checked, 2 * (15 + 160 + 96 + 252));
    // The System font's "X" of 9 pixels that Windows takes down at 18/7
    // along the page (3; its width, GetCharWidth32, 4), where OTW's
    // TEXTMETRIC arithmetic gives 3.5 (#1488). (At two thirds along the
    // page and a third up it, 13, and at 36/10, 2, since #1488: the System
    // font's widths go back as TEXTMETRIC's.)
    let mut named: Vec<String> = ["aniso 7 18 systemstock"].map(String::from).to_vec();
    named.extend(["1 6", "1 7", "3 7", "5 7", "1 8", "3 8", "5 8", "1 9", "5 9", "1 10", "3 10", "7 10", "1 11", "3 11", "7 11", "1 12", "5 12"].iter().map(|l| format!("up {l} mssans13")));
    wrong.sort_by_key(|l| named.iter().position(|n| n == l));
    assert_eq!(wrong, named);
}

/// DPtoLP of (13, 13) where a logical unit is two thirds of a pixel up
/// the page is 19 or 20 by the single precision inverse, as the scale
/// along the page rounds it: window 48 to viewport 31 is 20, 32 (two
/// thirds) 19.
#[test]
fn dp_to_lp_of_a_half_is_windows() {
    let lines = lines();
    let mut checked = 0;
    for line in &lines {
        let (Some(dp), Setup::Map(map, w, v)) = (line.dp, line.setup) else { continue };
        let attrs = DcAttrs { map_mode: map, window_ext: w, viewport_ext: v, ..DcAttrs::default() };
        assert_eq!(attrs.dp_to_lp_api(13, 13), dp, "{}", line.label);
        checked += 1;
    }
    assert_eq!(checked, 160 + 252);
}

/// A raster font's GetCharWidth32W and GetTextExtentExPointW go back
/// over the reciprocal too, so where 1 over the single precision scale
/// is under the exact one a half goes down (#1481). MS Sans Serif with no
/// height, "Hello, World", as usp1289.c round 1437 measured them on
/// Windows Server 2025 and 2022 (run 51190652584, the `cw` and `ex`
/// values): window 7 to viewport 4, 'H' of 10 pixels (17.5) is 17 and the
/// line of 74 (129.5) 129; at 7/2 'l' of 3 pixels (10.5) is 10; 13/8,
/// 13/4, 15/8 and 15/4 are under their single precision reciprocals too.
#[test]
fn a_raster_fonts_widths_and_extent_go_back_over_the_reciprocal() {
    let (ctx, mut memory) = setup();
    let cases: [((i32, i32), [i32; 12], i32); 6] = [
        ((7, 4), [17, 14, 5, 5, 14, 5, 5, 23, 14, 7, 5, 14], 129),
        ((7, 2), [35, 28, 10, 10, 28, 10, 10, 45, 28, 14, 10, 28], 259),
        ((13, 8), [16, 13, 5, 5, 13, 5, 5, 21, 13, 6, 5, 13], 120),
        ((13, 4), [32, 26, 10, 10, 26, 10, 10, 42, 26, 13, 10, 26], 240),
        ((15, 8), [19, 15, 6, 6, 15, 6, 6, 24, 15, 7, 6, 15], 139),
        ((15, 4), [37, 30, 11, 11, 30, 11, 11, 49, 30, 15, 11, 30], 277),
    ];
    let text = "Hello, World";
    for ((w, v), widths, extent) in cases {
        let hdc = set_up(&ctx, &mut memory, Setup::Map(MM_ANISOTROPIC, (w, w), (v, v)));
        select_font(&ctx, &mut memory, hdc, "MS Sans Serif", 400, 0, 0);
        let got: Vec<i32> = text
            .bytes()
            .map(|c| {
                gdi(&ctx, &mut memory, "GetCharWidth32W", &[hdc, u32::from(c), u32::from(c), 0xA00]);
                ints(&mut memory, 0xA00, 1)[0]
            })
            .collect();
        memory.write_bytes(0x2000, text.as_bytes());
        gdi(&ctx, &mut memory, "GetTextExtentPoint32A", &[hdc, 0x2000, text.len() as u32, 0xB00]);
        assert_eq!((got, ints(&mut memory, 0xB00, 1)[0]), (widths.to_vec(), extent), "{w}/{v}");
    }
}

/// The helper, by the lines' numbers.
#[test]
fn a_half_back_is_the_inverse_for_textmetric_and_the_reciprocal_for_an_extent() {
    let (third, two_thirds) = (1.0f32 / 3.0, 2.0f32 / 3.0);
    let back = |across: f32, up: f32| mapping::Back::new(across, up);
    // MS Sans Serif's cell of 13 and ascent of 11 up the page at two
    // thirds: down where a unit is a third or four thirds along it, up
    // where it is two thirds or one.
    assert_eq!([back(third, two_thirds).metric_y(13.0), back(third, two_thirds).metric_y(11.0)], [19, 16]);
    assert_eq!([back(4.0 / 3.0, two_thirds).metric_y(13.0), back(1.0, two_thirds).metric_y(13.0)], [19, 20]);
    assert_eq!([back(two_thirds, two_thirds).metric_y(13.0), back(two_thirds, -two_thirds).metric_y(11.0)], [20, 17]);
    // The System font's "X" of 9 along the page at two thirds, by
    // TEXTMETRIC's arithmetic: 13 with a third up the page.
    assert_eq!([back(two_thirds, third).metric_x(9.0), back(two_thirds, 1.0).metric_x(9.0)], [13, 14]);
    // An extent: the reciprocal, 20 and 14 whatever the other scale.
    assert_eq!([back(third, two_thirds).y(13.0), back(4.0 / 3.0, two_thirds).y(13.0), back(two_thirds, third).x(9.0)], [20, 20, 14]);
    // A TrueType font's design measures by the inverse where the scales
    // are alike too (#1487): DejaVu Serif's box of 5.75 pixels where a
    // unit is a tenth of one is 57 (9.999999), of 23 at two thirds 34
    // (1.4999999), of 46 at 4/7 81 (1.75, where the reciprocal is
    // 1.7499999); its cell of 13 there 20, 19 by the inverse.
    let tenth = 0.1f32;
    assert_eq!([back(tenth, tenth).design_x(5.75), back(tenth, tenth).metric_x(5.75)], [57, 58]);
    assert_eq!([back(two_thirds, two_thirds).design_x(23.0), back(two_thirds, two_thirds).metric_y(13.0)], [34, 20]);
    let four_sevenths = 4.0f32 / 7.0;
    assert_eq!([back(four_sevenths, four_sevenths).design_x(46.0), back(four_sevenths, four_sevenths).metric_x(46.0)], [81, 80]);
    // Away from zero.
    assert_eq!([back(third, two_thirds).metric_y(-13.0), back(two_thirds, two_thirds).y(-13.0)], [-19, -20]);
}

