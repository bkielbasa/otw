//! The Menu over a dialog of the shell's (#2297): with Run's "Cannot find
//! the file" box, Run or a question up, the logo key and Ctrl+Esc did
//! nothing. The Menu opens over the dialog, which waits where it was and
//! is the shell's dialog again when the Menu closes; a Menu command's
//! own dialog shows over it and the one underneath comes back after.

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

#[test]
fn the_logo_key_opens_the_menu_over_a_message_box_which_gets_the_keys_back() {
    let mut f = fixture("under-logo");
    let start = cannot_find(&mut f);
    assert!(f.shell.key(Key::Logo, Mods::default()));
    assert!(f.shell.grid_open() && f.shell.menu_over_dialog(), "the Menu opens over the box");
    assert_eq!(f.shell.dialog_title(), None, "the box is not the one the keys answer");
    assert_eq!(f.shell.dialogs_under_titles(), ["nothing-here"]);
    assert_eq!(f.shell.dialog_under_rect(), Some(start), "where it was");
    assert!(f.shell.wants_keyboard());
    // The keys are the Menu's: its search, not the box's OK.
    type_text(&mut f.shell, "note");
    assert_eq!(f.shell.search_text(), Some("note"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE", "Enter started what the Menu found");
    // The Menu closed over it: the box again, where it was, with the keys.
    assert!(!f.shell.grid_open() && !f.shell.menu_over_dialog());
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    assert_eq!(f.shell.dialog_rect(), Some(start));
    assert!(f.shell.dialogs_under_titles().is_empty());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), None, "Enter is the box's OK again");
    assert!(f.shell.dialogs_under_titles().is_empty());
}

#[test]
fn ctrl_esc_opens_and_closes_the_menu_over_run() {
    let mut f = fixture("under-ctrl-esc");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    type_text(&mut f.shell, "note");
    let ctrl = Mods { ctrl: true, ..Mods::default() };
    assert!(f.shell.key(Key::Escape, ctrl));
    assert!(f.shell.menu_over_dialog());
    assert_eq!(f.shell.dialogs_under_titles(), ["Run"]);
    // Esc closes the Menu, not Run.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    // The same key again, and again: opened and closed, Run kept.
    f.shell.key(Key::Escape, ctrl);
    assert!(f.shell.menu_over_dialog());
    f.shell.key(Key::Escape, ctrl);
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    // Run has what was typed into it, and takes the rest.
    type_text(&mut f.shell, "pad");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(f.shell.dialog_title(), None);
}

#[test]
fn the_menu_is_painted_over_the_dialog_and_the_dialog_where_the_menu_is_not() {
    let mut f = fixture("under-paint");
    // Where the Menu opens, and what it looks like alone.
    press(&mut f.shell, Key::Logo);
    let menu = f.shell.grid.as_ref().unwrap().layout.rect;
    let menu_alone = paint_top(&f.shell);
    press(&mut f.shell, Key::Logo);
    // The box over the Menu's left edge, half way down it.
    let start = cannot_find(&mut f);
    let (w, h) = (start.width(), start.height());
    assert!(h + 40 < menu.height());
    let place = Rect::sized(menu.left - w / 2, menu.top + (menu.height() - h) / 2, w, h);
    f.shell.dialog.as_mut().unwrap().rect = place;
    let box_alone = paint_top(&f.shell);
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.menu_over_dialog());
    let both = paint_top(&f.shell);
    let (mut inside, mut outside, mut told_apart) = (0, 0, 0);
    for y in (place.top..place.bottom).step_by(3) {
        for x in (place.left..place.right).step_by(3) {
            // (Clear of the Menu's edge, on both sides of it.)
            if x >= menu.left + 8 {
                assert_eq!(both.get(x, y), menu_alone.get(x, y), "the Menu at ({x},{y})");
                inside += 1;
                told_apart += u32::from(menu_alone.get(x, y) != box_alone.get(x, y));
            } else if x < menu.left - 8 {
                assert_eq!(both.get(x, y), box_alone.get(x, y), "the box at ({x},{y})");
                outside += 1;
            }
        }
    }
    assert!(inside > 100 && outside > 100 && told_apart > 20, "{inside} {outside} {told_apart}");
    // Closed: the box alone again.
    press(&mut f.shell, Key::Logo);
    let after = paint_top(&f.shell);
    assert_eq!(frame_difference(&f.shell, &after, &box_alone), "the same");
}

#[test]
fn a_press_in_the_menu_is_the_menus_and_one_outside_it_is_the_dialogs() {
    let mut f = fixture("under-press");
    let start = cannot_find(&mut f);
    // The box in the screen's corner, clear of the Menu.
    f.shell.dialog.as_mut().unwrap().rect = Rect::sized(0, 0, start.width(), start.height());
    let ok = f.shell.dialog_button_rect("OK").unwrap();
    press(&mut f.shell, Key::Logo);
    let menu = f.shell.grid.as_ref().unwrap().layout.rect;
    assert!(!menu.contains(center(ok).0, center(ok).1));
    // A program in its list: started, the Menu closed, the box up again.
    click_item(&mut f.shell, "All programs");
    assert!(f.shell.menu_over_dialog(), "a press in the Menu leaves it open over the box");
    click_item(&mut f.shell, "Notepad");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    // The Menu's own part pressed where nothing is: it stays, the box under it.
    press(&mut f.shell, Key::Logo);
    f.shell.pointer_down(menu.left + 2, menu.top + 2, Button::Left, false, &[]);
    f.shell.pointer_up(menu.left + 2, menu.top + 2, Button::Left, false);
    assert!(f.shell.menu_over_dialog());
    // The box's OK, outside the Menu: the Menu closes and the box is answered.
    click(&mut f.shell, center(ok));
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), None);
    assert!(f.shell.dialogs_under_titles().is_empty());
    // The desktop under the Menu over a box: the press closes the Menu
    // and goes no further than the box (modal again).
    cannot_find(&mut f);
    press(&mut f.shell, Key::Logo);
    let selected = f.shell.desktop_selected;
    click(&mut f.shell, (900, 300));
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    assert_eq!(f.shell.desktop_selected, selected);
}

#[test]
fn a_menu_commands_dialog_shows_over_the_one_underneath_which_comes_back() {
    let mut f = fixture("under-shutdown");
    let start = cannot_find(&mut f);
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    assert!(f.shell.menu_over_dialog(), "its menu is the Menu's");
    click_item(&mut f.shell, "Shut Down...");
    assert!(!f.shell.grid_open());
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"), "the question has the keys");
    assert_eq!(f.shell.dialogs_under_titles(), ["nothing-here"], "the box waits under it");
    // No: the box again.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.quit);
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    assert_eq!(f.shell.dialog_rect(), Some(start));
    assert!(f.shell.dialogs_under_titles().is_empty());
    // Again, and yes: the session ends, and its screen takes both away.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Power");
    click_item(&mut f.shell, "Shut Down...");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.quit, "shut down asked from the Menu with a box open");
    f.shell.show_power(Some(power::Screen::Ending { ending: power::Ending::ShutDown, programs: 0 }));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(f.shell.dialogs_under_titles().is_empty());
}

#[test]
fn a_file_conflicts_question_under_the_menu_is_still_answered() {
    let mut f = fixture("under-conflict");
    std::fs::write(disk(&f, "My Documents/dropme.txt"), b"new").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    std::fs::write(disk(&f, "My Documents/Sub/dropme.txt"), b"old").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.last_click = None;
    let (from, to) = (row_at(&f.shell, "dropme.txt"), row_at(&f.shell, "Sub"));
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(from.0 + 10, from.1 + 10);
    f.shell.pointer_move(to.0, to.1);
    f.shell.pointer_up(to.0, to.1, Button::Left, false);
    assert_eq!(f.shell.dialog_title(), Some("Replace or Skip Files"));
    // The Menu's "Run..." over it: Run shows, the question waits.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Run...");
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    assert_eq!(f.shell.dialogs_under_titles(), ["Replace or Skip Files"]);
    // The Menu over Run in turn: both wait, Run on top.
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.menu_over_dialog());
    assert_eq!(f.shell.dialogs_under_titles(), ["Replace or Skip Files", "Run"]);
    press(&mut f.shell, Key::Logo);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    assert_eq!(f.shell.dialogs_under_titles(), ["Replace or Skip Files"]);
    // A name that is nowhere: Run's box, then the question again.
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Backspace);
    type_text(&mut f.shell, "nothing-here");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("nothing-here"));
    assert_eq!(f.shell.dialogs_under_titles(), ["Replace or Skip Files"]);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Replace or Skip Files"));
    assert!(f.shell.conflict_shown().is_some());
    assert!(disk(&f, "My Documents/dropme.txt").exists(), "nothing moved meanwhile");
    // Replace: answered as if nothing had been over it.
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(f.shell.dialogs_under_titles().is_empty());
    assert_eq!(std::fs::read(disk(&f, "My Documents/Sub/dropme.txt")).unwrap(), b"new");
    assert!(!disk(&f, "My Documents/dropme.txt").exists());
}

#[test]
fn the_menu_over_a_dialog_over_a_program_leaves_the_program_waiting_for_the_dialog() {
    let mut f = fixture("under-program");
    f.shell.focus_program();
    f.shell.show_message("Run", "Cannot find the file 'nothing'.");
    assert!(f.shell.has_focus() && f.shell.dialog_over_program());
    // The Menu over it: still the dialog's turn, nothing handed back.
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.menu_over_dialog());
    assert!(f.shell.has_focus() && f.shell.dialog_over_program() && f.shell.wants_keyboard());
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.has_focus() && f.shell.dialog_over_program());
    // Answered: the program's again.
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.has_focus() && !f.shell.dialog_over_program() && !f.shell.wants_keyboard());
}

#[test]
fn logging_off_takes_the_dialogs_under_the_menu_away() {
    let mut f = fixture("under-power");
    cannot_find(&mut f);
    press(&mut f.shell, Key::Logo);
    assert_eq!(f.shell.dialogs_under_titles(), ["nothing-here"]);
    f.shell.show_power(Some(power::Screen::Ending { ending: power::Ending::ShutDown, programs: 0 }));
    assert!(f.shell.dialogs_under_titles().is_empty());
    f.shell.show_power(None);
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.dialog_title(), None, "nothing comes back");
}
