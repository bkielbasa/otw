//! A window of the shell's dragged (#2272): what the desktop is told of
//! each move, and that composing just that part again gives the pixels a
//! whole frame does.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::gfx::Region;

const SCREEN: (i32, i32) = (1024, 700);

/// The shell as the desktop paints it over `background`, `within` of it.
fn paint_over(shell: &Shell, frame: &mut Surface, background: &Surface, within: &Region) {
    for rect in &within.rects {
        for y in rect.top..rect.bottom {
            let row = (y * frame.width) as usize;
            let (left, right) = (row + rect.left as usize, row + rect.right as usize);
            frame.pixels[left..right].copy_from_slice(&background.pixels[left..right]);
        }
    }
    shell.paint_within(frame, Layer::Foreground, &[], within.clone());
    shell.paint_within(frame, Layer::Top, &[], within.clone());
}

/// Press at `from`, move by `steps`: each step told as this window's move
/// (`rect` says where it is), and the frame composed in part the same as
/// a whole one, the background painted once, before the drag. How many
/// pixels the parts were.
fn dragged(name: &str, shell: &mut Shell, from: (i32, i32), steps: &[(i32, i32)], rect: impl Fn(&Shell) -> Rect) -> usize {
    // (A caret stands still between two paints.)
    shell.caret_clock = Some(1_000_000);
    shell.pointer_move(from.0, from.1);
    assert_eq!(shell.pointer_down(from.0, from.1, Button::Left, false, &[]), PointerOutcome::Handled, "{name}");
    assert!(shell.window_held(), "{name}: held at {from:?}");
    let screen = Rect::new(0, 0, SCREEN.0, SCREEN.1);
    let mut background = Surface::new(SCREEN.0, SCREEN.1, 24);
    shell.paint(&mut background, Layer::Background, &[]);
    let mut frame = Surface::new(SCREEN.0, SCREEN.1, 24);
    paint_over(shell, &mut frame, &background, &Region::from_rect(screen));
    let mut composed = 0;
    let mut at = from;
    for &(dx, dy) in steps {
        at = (at.0 + dx, at.1 + dy);
        let was = rect(shell);
        let moved = shell.pointer_moved(at.0, at.1);
        assert_eq!(moved, Moved::Window(was, rect(shell)), "{name} at {at:?}");
        let part = Region::from_rect(was).union_rect(&rect(shell)).intersect_rect(&screen);
        composed += part.rects.iter().map(|r| (r.width() * r.height()) as usize).sum::<usize>();
        paint_over(shell, &mut frame, &background, &part);
        let mut whole_background = Surface::new(SCREEN.0, SCREEN.1, 24);
        shell.paint(&mut whole_background, Layer::Background, &[]);
        assert!(whole_background.pixels == background.pixels, "{name} at {at:?}: the background changed");
        let mut whole = Surface::new(SCREEN.0, SCREEN.1, 24);
        paint_over(shell, &mut whole, &background, &Region::from_rect(screen));
        assert!(whole.pixels == frame.pixels, "{name} at {at:?}: {}", frame_difference(shell, &whole, &frame));
    }
    shell.pointer_up(at.0, at.1, Button::Left, false);
    assert!(!shell.window_held(), "{name}: let go");
    composed
}

const STEPS: [(i32, i32); 4] = [(9, 4), (-30, 11), (3, -7), (0, 25)];

/// A point of the caption `rect`, left of its middle.
fn hold(rect: Rect) -> (i32, i32) {
    (rect.left + rect.width() / 3, (rect.top + rect.bottom) / 2)
}

#[test]
fn settings_dragged_and_sized_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-settings");
    f.shell.open_settings_home();
    let rect = |shell: &Shell| shell.settings().unwrap().rect;
    let caption = f.shell.settings().map(|w| w.on_screen(w.caption_rect())).unwrap();
    let composed = dragged("Settings", &mut f.shell, hold(caption), &STEPS, rect);
    // Four steps for less than the screen's pixels four times.
    assert!(composed < 4 * (SCREEN.0 * SCREEN.1) as usize, "{composed}");
    let r = rect(&f.shell);
    dragged("Settings' border", &mut f.shell, (r.right - 1, r.bottom - 1), &[(-14, -9), (6, 3)], rect);
}

#[test]
fn the_folder_window_dragged_and_sized_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-folder");
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    let rect = |shell: &Shell| shell.explorer.as_ref().unwrap().rect;
    let r = rect(&f.shell);
    dragged("the folder window", &mut f.shell, (r.left + r.width() / 3, r.top + 14), &STEPS, rect);
    let r = rect(&f.shell);
    dragged("its border", &mut f.shell, (r.right - 1, r.bottom - 1), &[(14, 9), (-60, -30)], rect);
}

#[test]
fn the_windows_on_top_dragged_change_only_where_they_were_and_are() {
    let mut f = fixture("move-top");
    f.shell.open_task_manager();
    let caption = f.shell.taskmgr.as_ref().map(|w| w.on_screen(w.caption_rect())).unwrap();
    dragged("Task Manager", &mut f.shell, hold(caption), &STEPS, |shell| shell.taskmgr.as_ref().unwrap().rect);
    f.shell.close_task_manager();

    let mut image = Surface::new(300, 200, 32);
    image.pixels.fill(0x336699);
    f.shell.open_markup_with("C:\\none.png", image);
    let caption = f.shell.markup().unwrap().caption_rect();
    dragged("the markup window", &mut f.shell, hold(caption), &STEPS, |shell| shell.markup().unwrap().rect);
}

#[test]
fn a_dialog_dragged_with_its_text_box_changes_only_where_it_was_and_is() {
    let mut f = fixture("move-dialog");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    let caption = f.shell.dialog_caption_rect().unwrap();
    dragged("Run", &mut f.shell, hold(caption), &STEPS, |shell| shell.dialog_rect().unwrap());
}

/// What is not a window going with the pointer is a whole frame, or none.
#[test]
fn a_move_that_changes_more_or_nothing_is_told_as_that() {
    let mut f = fixture("move-other");
    assert!(!f.shell.window_held());
    assert_eq!(f.shell.pointer_moved(500, 300), Moved::Nothing, "over the desktop");
    f.shell.open_settings_home();
    let caption = f.shell.settings().map(|w| w.on_screen(w.caption_rect())).unwrap();
    let (x, y) = hold(caption);
    assert_eq!(f.shell.pointer_moved(x, y), Moved::Nothing, "over the caption, nothing held");
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert!(matches!(f.shell.pointer_moved(x + 5, y), Moved::Window(..)));
    // The window not in use is part of the background the desktop keeps.
    f.shell.focus_program();
    assert_eq!(f.shell.pointer_moved(x + 9, y), Moved::Shell);
    f.shell.pointer_up(x + 9, y, Button::Left, false);
    assert_eq!(f.shell.pointer_moved(x + 12, y), Moved::Nothing, "let go");
}
