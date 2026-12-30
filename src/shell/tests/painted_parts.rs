//! The shell painted in a part of the screen (#2995): what a small clip
//! leaves out (the taskbar, windows elsewhere) changes no pixel inside it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Every part of a grid over the screen, and some random ones, painted
/// alone, is as in the screen painted whole; nothing outside it changes.
fn assert_parts(shell: &Shell, what: &str) {
    let paint = |clip: Region| {
        let mut surface = Surface::new(1024, 700, 24);
        surface.pixels.fill(0x12_3456);
        shell.paint_within(&mut surface, Layer::Foreground, &[], clip.clone());
        shell.paint_within(&mut surface, Layer::Top, &[], clip);
        surface
    };
    let whole = paint(Region::from_rect(Rect::new(0, 0, 1024, 700)));
    let mut parts: Vec<Rect> = (0..6).flat_map(|y| (0..6).map(move |x| Rect::sized(x * 171, y * 117, 171, 117))).collect();
    let mut seed = 0x2995u32;
    let mut random = |n: u32| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((seed >> 8) % n) as i32
    };
    parts.extend((0..30).map(|_| Rect::sized(random(940), random(620), 80, 80)));
    // (The rows just above the taskbar, where its tips and grids are.)
    parts.push(Rect::new(0, 600, 1024, 700 - taskbar_height()));
    for rect in parts {
        let part = paint(Region::from_rect(rect));
        for y in 0..700 {
            for x in 0..1024 {
                let want = if rect.contains(x, y) { whole.get(x, y) } else { Some(0x12_3456) };
                assert!(part.get(x, y) == want, "{what}: ({x}, {y}) of {rect:?}");
            }
        }
    }
}

#[test]
fn a_part_of_the_shell_is_as_all_of_it_whatever_is_open() {
    let mut f = fixture("painted-parts");
    // (A text box's caret does not blink between two paints.)
    f.shell.caret_clock = Some(0);
    assert_parts(&f.shell, "the taskbar");
    // Tips over the taskbar: a button's, the clock's.
    let start = center(f.shell.start_rect());
    f.shell.pointer_move(start.0, start.1);
    assert!(f.shell.dock_tip(&[]).is_some() && !f.shell.taskbar_untouched(&Region::empty()));
    assert_parts(&f.shell, "a button's tip");
    let clock = center(f.shell.clock_rect());
    f.shell.pointer_move(clock.0, clock.1);
    assert!(f.shell.hover.is_some());
    assert_parts(&f.shell, "the clock's tip");
    f.shell.pointer_move(500, 300);
    assert!(f.shell.taskbar_untouched(&Region::from_rect(Rect::sized(500, 300, 80, 80))));
    assert!(!f.shell.taskbar_untouched(&Region::from_rect(Rect::sized(500, 620, 80, 80))));
    f.shell.open_settings_home();
    assert_parts(&f.shell, "Settings in use");
    f.shell.show_message("A message", "Its text");
    assert_parts(&f.shell, "a dialog over it");
    let mut f = fixture("painted-parts-menu");
    f.shell.caret_clock = Some(0);
    f.shell.toggle_grid();
    assert!(f.shell.grid_open());
    assert_parts(&f.shell, "the Menu");
}
