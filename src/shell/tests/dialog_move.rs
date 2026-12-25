//! The shell's dialogs moved by their caption, and the launcher over one
//! (#2295: on bare metal Run's "Cannot find the file" box stayed where
//! it was under a caption drag, and with it open the launcher's "shut
//! down" never shut down).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

/// Win+R, a name that is nowhere, Enter: Run's message box.
fn cannot_find(f: &mut Fixture) -> Rect {
    run_dialog(f, "nothing-here", Mods::default());
    assert!(f.shell.dialog.as_ref().is_some_and(|d| matches!(d.kind, DialogKind::Message)), "the message box is up");
    f.shell.dialog_rect().unwrap()
}

/// The left button pressed at `from`, the pointer moved through `path`,
/// the button let go at its end.
fn drag(shell: &mut Shell, from: (i32, i32), path: &[(i32, i32)]) {
    shell.pointer_move(from.0, from.1);
    assert_eq!(shell.pointer_down(from.0, from.1, Button::Left, false, &[]), PointerOutcome::Handled);
    for &(x, y) in path {
        assert!(shell.pointer_move(x, y), "the shell's frame changed at {x},{y}");
    }
    let (x, y) = *path.last().unwrap();
    shell.pointer_up(x, y, Button::Left, false);
}

#[test]
fn a_message_box_dragged_by_its_caption_moves_by_the_pointers_delta() {
    let mut f = fixture("dialog-move");
    let start = cannot_find(&mut f);
    let caption = f.shell.dialog_caption_rect().unwrap();
    // On the caption's text, two thirds of the way down it (the VM's
    // press).
    let from = (caption.left + 60, caption.top + caption.height() * 2 / 3);
    drag(&mut f.shell, from, &[(from.0 + 10, from.1 + 4), (from.0 + 120, from.1 - 70)]);
    let moved = f.shell.dialog_rect().unwrap();
    assert_eq!((moved.left - start.left, moved.top - start.top), (120, -70), "by as far as the pointer went");
    assert_eq!((moved.width(), moved.height()), (start.width(), start.height()));
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"), "still up");
    // Let go, it stays where it was put.
    f.shell.pointer_move(from.0 + 300, from.1 + 300);
    assert_eq!(f.shell.dialog_rect(), Some(moved));
    // Its button went with it and still answers.
    let ok = f.shell.dialog_button_rect("OK").expect("an OK button");
    assert!(ok.left >= moved.left && ok.right <= moved.right && ok.top >= moved.top && ok.bottom <= moved.bottom, "{ok:?} in {moved:?}");
    click(&mut f.shell, center(ok));
    assert_eq!(f.shell.dialog_title(), None);
}

#[test]
fn a_press_on_a_dialogs_text_or_close_button_does_not_take_hold_of_it() {
    let mut f = fixture("dialog-move-body");
    let start = cannot_find(&mut f);
    // Its text: nothing moves.
    let body = (start.left + start.width() / 2, f.shell.dialog_caption_rect().unwrap().bottom + 12);
    f.shell.pointer_down(body.0, body.1, Button::Left, false, &[]);
    f.shell.pointer_move(body.0 + 50, body.1 + 50);
    f.shell.pointer_up(body.0 + 50, body.1 + 50, Button::Left, false);
    assert_eq!(f.shell.dialog_rect(), Some(start));
    // The right button on the caption: nothing either.
    let caption = f.shell.dialog_caption_rect().unwrap();
    let at = center(caption);
    f.shell.pointer_down(at.0, at.1, Button::Right, false, &[]);
    f.shell.pointer_move(at.0 + 50, at.1 + 50);
    f.shell.pointer_up(at.0 + 50, at.1 + 50, Button::Right, false);
    assert_eq!(f.shell.dialog_rect(), Some(start));
    // The close button, right of the caption's part that moves: closed.
    click(&mut f.shell, (caption.right + 4, at.1));
    assert_eq!(f.shell.dialog_title(), None);
}

#[test]
fn a_dragged_dialog_keeps_its_caption_on_the_screen() {
    let mut f = fixture("dialog-move-edge");
    let start = cannot_find(&mut f);
    let screen = f.shell.screen;
    let from = center(f.shell.dialog_caption_rect().unwrap());
    drag(&mut f.shell, from, &[(from.0 - 5000, from.1 - 5000)]);
    let moved = f.shell.dialog_rect().unwrap();
    assert_eq!((moved.right, moved.top), (40, 0), "40 pixels of it left in view, its caption at the top");
    // (Held where the caption is in view, left of its close button.)
    let hold = (5, from.1.min(CAPTION));
    assert!(f.shell.dialog_caption_rect().unwrap().contains(hold.0, hold.1));
    drag(&mut f.shell, hold, &[(hold.0 + 9000, hold.1 + 9000)]);
    let moved = f.shell.dialog_rect().unwrap();
    assert_eq!(moved.left, screen.0 - 40);
    assert!(moved.top < screen.1 - taskbar_height(), "its caption above the taskbar: {moved:?}");
    assert_eq!((moved.width(), moved.height()), (start.width(), start.height()));
}

#[test]
fn the_run_dialog_moves_with_its_text_box() {
    let mut f = fixture("dialog-move-run");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    let start = f.shell.dialog_rect().unwrap();
    let from = center(f.shell.dialog_caption_rect().unwrap());
    drag(&mut f.shell, from, &[(from.0 - 200, from.1 + 90)]);
    let moved = f.shell.dialog_rect().unwrap();
    assert_eq!((moved.left - start.left, moved.top - start.top), (-200, 90));
    // Typed into where it is now, and run from there.
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Backspace);
    type_text(&mut f.shell, "notepad");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
}

#[test]
fn shut_down_from_the_launcher_goes_through_with_a_message_box_open() {
    let mut f = fixture("dialog-shutdown");
    cannot_find(&mut f);
    // Alt+Space, "shut down", Enter, Enter (its own question): the keys
    // of the VM run.
    let alt = Mods { alt: true, ..Mods::default() };
    assert!(f.shell.is_launcher_key(Key::Char(' '), alt));
    assert!(f.shell.key(Key::Char(' '), alt));
    assert!(f.shell.launcher_open(), "the launcher opens over the box");
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"), "the box stays under it");
    type_text(&mut f.shell, "shut down");
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"), "the text is the launcher's");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.quit, "asked first");
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"), "Enter was the launcher's, not the box's OK");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.quit, "the session ends");
    // The power screen the desktop shows for it takes the box away.
    f.shell.show_power(Some(power::Screen::Ending { ending: power::Ending::ShutDown, programs: 0 }));
    assert_eq!(f.shell.dialog_title(), None);
}

#[test]
fn the_launcher_closed_over_a_dialog_gives_it_the_keys_back() {
    let mut f = fixture("dialog-launcher-esc");
    cannot_find(&mut f);
    let alt = Mods { alt: true, ..Mods::default() };
    f.shell.key(Key::Char(' '), alt);
    assert!(f.shell.launcher_open());
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.launcher_open());
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    assert!(f.shell.wants_keyboard());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), None, "Enter is the box's OK again");
    assert!(!f.shell.quit);
}
