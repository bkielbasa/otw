#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::{GuestWindow, SharedState};

/// A process with one top-level window `hwnd` at logical (`x`, `y`) whose
/// surface is `surface`.
fn program(hwnd: u32, x: i32, y: i32, surface: Surface) -> SharedState {
    let mut shared = SharedState::default();
    shared.gui.windows.push(GuestWindow { hwnd, x, y, width: surface.width, height: surface.height, visible: true, ..Default::default() });
    shared.gdi.surfaces.insert(hwnd, surface);
    shared
}

fn filled(width: i32, height: i32, colour: u32) -> Surface {
    let mut surface = Surface::new(width, height, 24);
    surface.pixels.fill(colour);
    surface
}

fn compose(windows: &mut StretchedWindows, shared: &SharedState, hwnd: u32, frame: &mut Surface, dpi: u32) {
    let window = shared.gui.window(hwnd).unwrap();
    let surface = &shared.gdi.surfaces[&hwnd];
    let rects = crate::win32::user::shown_rects(window, surface.width, surface.height);
    let ((x, y), place) = place(window.x, window.y, &rects, dpi);
    let shot = super::super::shoot_window_at(shared, hwnd, 0).unwrap();
    windows.compose(1, hwnd, shot, surface, frame, x, y, dpi, &place);
}

#[test]
fn a_window_shows_at_its_physical_place_its_size_scaled() {
    // Logical (4, 2) sized 8 x 4 at 150 %: physical (6, 3) sized 12 x 6.
    let (origin, rects) = place(4, 2, &[Rect::sized(4, 2, 8, 4)], 144);
    assert_eq!(origin, (6, 3));
    assert_eq!(rects, vec![Rect::sized(6, 3, 12, 6)]);
    // Its size does not depend on where it is: at (5, 3) as at (4, 2).
    let (origin, rects) = place(5, 3, &[Rect::sized(5, 3, 8, 4)], 144);
    assert_eq!((origin, rects[0].width(), rects[0].height()), ((8, 5), 12, 6));
    // A window region's bands are scaled from the window's corner.
    let (_, rects) = place(10, 10, &[Rect::new(12, 10, 14, 11), Rect::new(10, 11, 18, 14)], 192);
    assert_eq!(rects, vec![Rect::new(24, 20, 28, 22), Rect::new(20, 22, 36, 28)]);
}

#[test]
fn a_flat_window_stretched_is_its_colour_and_only_inside_its_place() {
    let shared = program(0x10, 2, 1, filled(6, 4, 0x12_3456));
    let mut frame = filled(20, 12, 0xDE_AD00);
    let mut windows = StretchedWindows::default();
    compose(&mut windows, &shared, 0x10, &mut frame, 192);
    for y in 0..12 {
        for x in 0..20 {
            let inside = (4..16).contains(&x) && (2..10).contains(&y);
            assert_eq!(frame.pixels[(y * 20 + x) as usize], if inside { 0x12_3456 } else { 0xDE_AD00 }, "({x}, {y})");
        }
    }
}

/// Bilinear, pixel centres matched: two columns black and white at 200 %
/// become black, a quarter, three quarters and white.
#[test]
fn the_stretch_is_bilinear_with_the_edges_held() {
    let mut from = Surface::new(2, 1, 24);
    from.pixels.copy_from_slice(&[0x00_0000, 0xFF_FFFF]);
    let mut to = Surface::new(4, 1, 24);
    let all = to.bounds();
    stretch_into(&from, &mut to, all);
    assert_eq!(to.pixels, [0x00_0000, 0x3F_3F3F, 0xBF_BFBF, 0xFF_FFFF]);
    // 125 %: 4 to 5, no colour outside the two it mixes.
    let mut from = Surface::new(4, 1, 24);
    from.pixels.copy_from_slice(&[0x00_00FF, 0x00_00FF, 0xFF_0000, 0xFF_0000]);
    let mut to = Surface::new(5, 1, 24);
    let all = to.bounds();
    stretch_into(&from, &mut to, all);
    assert_eq!((to.pixels[0], to.pixels[4]), (0x00_00FF, 0xFF_0000));
    assert!(to.pixels.iter().all(|p| p & 0x00_FF00 == 0), "{:x?}", to.pixels);
}

#[test]
fn only_what_changed_is_stretched_again() {
    let mut shared = program(0x10, 0, 0, filled(100, 80, 0xFF_FFFF));
    let mut frame = Surface::new(200, 160, 24);
    let mut windows = StretchedWindows::default();
    compose(&mut windows, &shared, 0x10, &mut frame, 192);
    assert_eq!(windows.take_filtered(), 200 * 160, "all of it, the first time");
    compose(&mut windows, &shared, 0x10, &mut frame, 192);
    assert_eq!(windows.take_filtered(), 0, "nothing changed");
    // One pixel: a few around it.
    shared.gdi.surfaces.get_mut(&0x10).unwrap().pixels[40 * 100 + 50] = 0;
    compose(&mut windows, &shared, 0x10, &mut frame, 192);
    let filtered = windows.take_filtered();
    assert!(filtered > 0 && filtered <= 8 * 8, "{filtered}");
    // (Filtered: its four physical pixels are each mostly, not all, black.)
    let dot = frame.pixels[80 * 200 + 100];
    assert!(dot & 0xFF < 0x80, "it shows: {dot:x}");
    assert_eq!(frame.pixels[0], 0xFF_FFFF);
    // Moved: the same picture, not stretched again.
    shared.gui.windows[0].x = 10;
    let mut moved = Surface::new(200, 160, 24);
    compose(&mut windows, &shared, 0x10, &mut moved, 192);
    assert_eq!(windows.take_filtered(), 0);
    assert_eq!(moved.pixels[80 * 200 + 120], dot, "20 physical pixels to the right");
    // A window gone is forgotten at the sweep after the one it was seen in.
    windows.sweep();
    windows.sweep();
    compose(&mut windows, &shared, 0x10, &mut moved, 192);
    assert_eq!(windows.take_filtered(), 200 * 160);
}

/// Composed in part (#2517): inside the part what a whole frame has,
/// nothing outside it, and nothing stretched again while the program has
/// not drawn.
#[test]
fn in_part_it_has_a_whole_frames_pixels_and_its_picture_is_kept() {
    let mut surface = filled(60, 40, 0);
    for (i, p) in surface.pixels.iter_mut().enumerate() {
        *p = (i as u32).wrapping_mul(0x9E37_79B1) & 0xFF_FFFF;
    }
    let mut shared = program(0x10, -4, 6, surface);
    let within = Region { rects: vec![Rect::new(0, 0, 30, 20), Rect::new(12, 25, 200, 31)] };
    let mut windows = StretchedWindows::default();
    // The first time, moved, and drawn in: all of it told of, or the part
    // (#2995).
    let dot = Changed::Part(Region::from_rect(Rect::sized(10, 10, 1, 1)));
    for (step, changed) in [(0, Changed::All), (1, Changed::Nothing), (2, Changed::Nothing), (3, Changed::All), (4, dot.clone()), (5, dot)] {
        shared.gui.windows[0].x += 3;
        let copied = changed.any();
        if copied {
            shared.gdi.surfaces.get_mut(&0x10).unwrap().pixels[10 * 60 + 10] ^= 0xFF_FFFF;
        }
        let mut whole = filled(100, 80, 0xDE_AD00);
        compose(&mut StretchedWindows::default(), &shared, 0x10, &mut whole, 120);
        let (window, surface) = (&shared.gui.windows[0], &shared.gdi.surfaces[&0x10]);
        let (at, place) = place(window.x, window.y, &crate::win32::user::shown_rects(window, surface.width, surface.height), 120);
        let shot = super::super::shoot_window_at(&shared, 0x10, 0).unwrap();
        let mut frame = filled(100, 80, 0xDE_AD00);
        let count = windows.compose_within(1, 0x10, &shot, surface, &changed, &mut frame, at, Some(120), &place, &within);
        windows.sweep();
        assert_eq!(windows.take_filtered() > 0, copied, "step {step}");
        let mut shown = 0;
        for y in 0..80 {
            for x in 0..100 {
                let inside = within.rects.iter().any(|r| r.contains(x, y));
                shown += usize::from(inside && place.iter().any(|r| r.contains(x, y)));
                let expected = if inside { whole.pixels[(y * 100 + x) as usize] } else { 0xDE_AD00 };
                assert_eq!(frame.pixels[(y * 100 + x) as usize], expected, "step {step}, ({x}, {y})");
            }
        }
        assert_eq!(count, shown, "step {step}");
    }
}

/// A window drawn in while nothing of it is composed (another covers it) is
/// stretched again only when it shows, then with all it missed (#2995).
#[test]
fn drawn_in_while_covered_it_is_stretched_when_it_shows() {
    let mut shared = program(0x10, 0, 0, filled(60, 40, 0x10_2030));
    let mut windows = StretchedWindows::default();
    let mut frame = Surface::new(75, 50, 24);
    let all = Region::from_rect(frame.bounds());
    let mut go = |shared: &SharedState, changed: Changed, within: &Region| {
        let (window, surface) = (&shared.gui.windows[0], &shared.gdi.surfaces[&0x10]);
        let (at, place) = place(0, 0, &crate::win32::user::shown_rects(window, surface.width, surface.height), 120);
        let shot = super::super::shoot_window_at(shared, 0x10, 0).unwrap();
        let count = windows.compose_within(1, 0x10, &shot, surface, &changed, &mut frame, at, Some(120), &place, within);
        windows.sweep();
        (count, windows.take_filtered(), frame.pixels.clone())
    };
    assert_eq!(go(&shared, Changed::All, &all).1, 75 * 50);
    for x in [5, 40] {
        shared.gdi.surfaces.get_mut(&0x10).unwrap().pixels[20 * 60 + x] = 0xFF_FFFF;
        let part = Changed::Part(Region::from_rect(Rect::sized(x as i32, 20, 1, 1)));
        let (count, filtered, _) = go(&shared, part, &Region::empty());
        assert_eq!((count, filtered), (0, 0));
    }
    let (count, filtered, pixels) = go(&shared, Changed::Nothing, &all);
    assert_eq!(count, 75 * 50);
    assert!(filtered > 0);
    let mut whole = Surface::new(75, 50, 24);
    compose(&mut StretchedWindows::default(), &shared, 0x10, &mut whole, 120);
    assert!(pixels == whole.pixels);
}

/// A menu or a combo box's list of the program, placed at its logical
/// pointer, opens under the physical pointer.
#[test]
fn a_popup_at_the_programs_pointer_opens_under_the_screens_pointer() {
    // The click at physical (500, 400), at 125 %: the program's pointer is
    // at logical (400, 320); its menu goes there.
    let at = crate::win32::virtualized::point_to_logical((500, 400), 120);
    assert_eq!(at, (400, 320));
    let shared = program(0x20, at.0, at.1, filled(10, 10, 0x00_00FF));
    let mut frame = Surface::new(800, 600, 24);
    let mut windows = StretchedWindows::default();
    compose(&mut windows, &shared, 0x20, &mut frame, 120);
    assert_eq!(frame.pixels[400 * 800 + 500], 0x00_00FF, "its corner at the pointer");
    assert_eq!(frame.pixels[400 * 800 + 499], 0, "nothing left of it");
    assert_eq!(frame.pixels[(400 + 12) * 800 + 500 + 12], 0x00_00FF, "12.5 pixels: 13 wide");
    assert_eq!(frame.pixels[(400 + 13) * 800 + 500], 0);
}
