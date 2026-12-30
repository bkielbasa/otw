#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// What windows-oracle probe dwm2004.c printed on Windows (#2004): its
/// rectangles, DWMWA_CAPTION_BUTTON_BOUNDS and DwmDefWindowProc's
/// WM_NCHITTEST along the top right of each kind of window.
const WINDOWS: &str = include_str!("testdata/dwm2004-windows.txt");

/// One kind of window of the probe, as it printed it.
struct Case {
    name: String,
    window: GuestWindow,
    bounds: Rect,
    /// (rows, columns, DwmDefWindowProc's answer, its result).
    hits: Vec<((i32, i32), (i32, i32), i32, i32)>,
}

fn range(text: &str) -> (i32, i32) {
    let (a, b) = text.split_once('-').unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

fn cases() -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    let mut in_dwm = false;
    for line in WINDOWS.lines() {
        if !line.starts_with(' ') && line.contains(": style ") {
            let (name, rest) = line.split_once(": style ").unwrap();
            let words: Vec<&str> = rest.split_whitespace().collect();
            let style = u32::from_str_radix(words[0], 16).unwrap();
            let ex_style = u32::from_str_radix(words[2], 16).unwrap();
            let custom = words[5] == "1";
            let top: i32 = words[8].parse().unwrap();
            let glass = match top {
                0 => None,
                t if t < 0 => Some(Glass::Sheet),
                t => Some(Glass::Margins { left: 0, right: 0, top: t, bottom: 0 }),
            };
            let window = GuestWindow { style, ex_style, glass, nc_override: custom.then_some((0, 0, 0, 0)), visible: true, ..Default::default() };
            cases.push(Case { name: name.into(), window, bounds: Rect::default(), hits: Vec::new() });
            in_dwm = false;
            continue;
        }
        let Some(case) = cases.last_mut() else { continue };
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("window ") {
            // "300,200-803,852 (503x652) client 487x644 zoomed 0"
            let size = rest.split('(').nth(1).unwrap().split(')').next().unwrap();
            let (w, h) = size.split_once('x').unwrap();
            let (w, h): (i32, i32) = (w.parse().unwrap(), h.parse().unwrap());
            let client = rest.split("client ").nth(1).unwrap().split_whitespace().next().unwrap();
            let (cw, ch) = client.split_once('x').unwrap();
            let (cw, ch): (i32, i32) = (cw.parse().unwrap(), ch.parse().unwrap());
            case.window.width = w;
            case.window.height = h;
            case.window.maximized = rest.ends_with("zoomed 1");
            if case.window.nc_override.is_some() {
                // The client area starts at the window's top.
                let side = (w - cw) / 2;
                case.window.nc_override = Some((side, 0, side, h - ch));
            }
        } else if let Some(rest) = line.strip_prefix("DWMWA_CAPTION_BUTTON_BOUNDS hr 00000000 rect ") {
            let (a, b) = rest.split_once('-').unwrap();
            let (l, t) = a.split_once(',').unwrap();
            let (r, bo) = b.split_once(',').unwrap();
            case.bounds = Rect::new(l.parse().unwrap(), t.parse().unwrap(), r.parse().unwrap(), bo.parse().unwrap());
        } else if line.starts_with("DwmDefWindowProc hit test") {
            in_dwm = true;
        } else if line.starts_with("WM_NCHITTEST hit test") {
            in_dwm = false;
        } else if in_dwm && line.starts_with("y ") {
            let (rows, runs) = line[2..].split_once(':').unwrap();
            let rows = range(rows);
            for run in runs.split_whitespace() {
                let (columns, answer) = run.split_once(':').unwrap();
                let (ret, result) = answer.split_once('/').unwrap();
                case.hits.push((rows, range(columns), ret.parse().unwrap(), result.parse().unwrap()));
            }
        }
    }
    cases
}

#[test]
fn the_caption_button_bounds_are_where_windows_has_them() {
    let cases = cases();
    assert!(cases.len() >= 9, "{} kinds of window", cases.len());
    for case in &cases {
        assert_eq!(buttons(&case.window).bounds, case.bounds, "{}", case.name);
    }
}

#[test]
fn the_dwm_hit_tests_its_buttons_on_glass_only_as_windows_does() {
    let mut checked = 0;
    for case in cases() {
        for &((y0, y1), (x0, x1), ret, result) in &case.hits {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let want = (ret != 0).then_some(result);
                    assert_eq!(hit(&case.window, x, y), want, "{} at {x},{y}", case.name);
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 10_000, "{checked} points");
}

#[test]
fn only_buttons_on_glass_are_drawn() {
    let three = GuestWindow { style: 0x16cf_0000, width: 503, height: 652, nc_override: Some((8, 0, 8, 8)), glass: Some(Glass::Margins { left: 0, right: 0, top: 38, bottom: 0 }), ..Default::default() };
    let shown = shown(&three).unwrap();
    let glyphs: Vec<u8> = shown.iter().map(|&(_, g)| g).collect();
    assert_eq!(glyphs, [crate::win32::theme::GLYPH_MINIMIZE, crate::win32::theme::GLYPH_MAXIMIZE, crate::win32::theme::GLYPH_CLOSE]);
    assert_eq!(shown[2].0, Rect::new(449, 1, 496, 31));
    // No glass, or glass that is not over them (a standard caption with
    // glass below it): none.
    assert_eq!(super::shown(&GuestWindow { glass: None, ..three.clone() }), None);
    let standard = GuestWindow { nc_override: None, ..three.clone() };
    assert_eq!(super::shown(&standard), None);
    // Maximized: the restore glyph.
    let max = GuestWindow { width: 1040, height: 736, maximized: true, ..three.clone() };
    assert_eq!(super::shown(&max).unwrap()[1].1, crate::win32::theme::GLYPH_RESTORE);
    // Audacity 4 maximized: its client area is the work area, with a pixel
    // of glass round it. That is no button to see (#3020).
    let rim = GuestWindow { style: 0x96cf_0000, width: 1040, height: 736, maximized: true, nc_override: Some((8, 8, 8, 8)), glass: Some(Glass::Margins { left: 1, right: 1, top: 1, bottom: 1 }), ..Default::default() };
    assert_eq!(super::shown(&rim), None);
    // A click tracks the DWM's button where it shows, DefWindowProc's
    // own on a standard caption.
    assert_eq!(pressed_buttons(&three).0, Some(Rect::new(449, 1, 496, 31)));
    assert_eq!(pressed_buttons(&standard), crate::win32::user::caption_buttons(&standard));
}

#[test]
fn the_buttons_are_drawn_over_the_glass_and_clipped_to_it() {
    // Glass 16 rows high over buttons 30 high: their lower part is the
    // program's (white).
    let w = GuestWindow { style: 0x16cf_0000, width: 503, height: 60, nc_override: Some((8, 0, 8, 8)), glass: Some(Glass::Margins { left: 0, right: 0, top: 16, bottom: 0 }), ..Default::default() };
    let shot = shoot(&w, true).unwrap();
    let mut frame = Surface::new(503, 60, 24);
    frame.pixels.fill(0xFFFFFF);
    shot.draw_on(&mut frame, 0, 0);
    let at = |x: i32, y: i32| frame.pixels[(y * 503 + x) as usize];
    let caption = crate::win32::theme::caption(true);
    // On the glass, beside the glyph: the caption's colour.
    assert_eq!(at(452, 3), caption);
    // Under the glass: untouched.
    assert_eq!(at(452, 20), 0xFFFFFF);
    // Left of the buttons: untouched.
    assert_eq!(at(300, 3), 0xFFFFFF);
    // The close glyph's middle (the button 1 to 31 high, its middle row
    // 16 is not on the glass): its upper half is drawn.
    let glyph = crate::win32::theme::caption_text(true);
    assert!((1..16).any(|y| (449..496).any(|x| at(x, y) == glyph)), "the close glyph shows");
}
