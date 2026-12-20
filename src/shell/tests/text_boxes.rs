//! The shell's own text boxes: the clipboard, selecting, their menu.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── The clipboard in the shell's own text boxes (#618) ───────────────────

fn keyed(edit: &mut Edit, key: Key, ctrl: bool, shift: bool) {
    edit.key(key, Mods { ctrl, shift, ..Mods::default() });
}

#[test]
fn a_text_box_cuts_copies_and_pastes_with_the_keys_windows_has() {
    launcher::copy_text("before");
    let mut edit = Edit::new("C:\\Shots\\one.png", false);
    // Nothing selected: Ctrl+C and Ctrl+X leave the clipboard and the text.
    keyed(&mut edit, Key::Char('c'), true, false);
    keyed(&mut edit, Key::Char('x'), true, false);
    assert_eq!((edit.text.as_str(), launcher::clipboard_text().as_deref()), ("C:\\Shots\\one.png", Some("before")));
    // Ctrl+A, Ctrl+C: all of it.
    keyed(&mut edit, Key::Char('a'), true, false);
    keyed(&mut edit, Key::Char('c'), true, false);
    assert_eq!(launcher::clipboard_text().as_deref(), Some("C:\\Shots\\one.png"));
    assert_eq!(edit.text, "C:\\Shots\\one.png", "copying keeps the text");
    // Ctrl+X: cut.
    keyed(&mut edit, Key::Char('x'), true, false);
    assert_eq!(edit.text, "");
    // Ctrl+V twice: at the caret.
    keyed(&mut edit, Key::Char('v'), true, false);
    keyed(&mut edit, Key::Char('v'), true, false);
    assert_eq!(edit.text, "C:\\Shots\\one.pngC:\\Shots\\one.png");
    // Over a selection; only the first line, tabs as spaces.
    launcher::copy_text("notepad\tC:\\a.txt\r\nsecond line");
    keyed(&mut edit, Key::Char('a'), true, false);
    keyed(&mut edit, Key::Char('V'), true, false);
    assert_eq!(edit.text, "notepad C:\\a.txt");
    // The older keys: Ctrl+Insert copies, Shift+Delete cuts, Shift+Insert
    // pastes; Delete alone still deletes a character.
    edit = Edit::new("abc", true);
    keyed(&mut edit, Key::Insert, true, false);
    assert_eq!(launcher::clipboard_text().as_deref(), Some("abc"));
    keyed(&mut edit, Key::Delete, false, true);
    assert_eq!((edit.text.as_str(), launcher::clipboard_text().as_deref()), ("", Some("abc")));
    keyed(&mut edit, Key::Insert, false, true);
    keyed(&mut edit, Key::Insert, false, true);
    assert_eq!(edit.text, "abcabc");
    keyed(&mut edit, Key::Home, false, false);
    keyed(&mut edit, Key::Delete, false, false);
    assert_eq!(edit.text, "bcabc");
}

#[test]
fn a_password_box_lets_nothing_be_copied_out_of_it() {
    launcher::copy_text("on the clipboard");
    let mut edit = Edit::secret();
    for ch in "hunter2".chars() {
        keyed(&mut edit, Key::Char(ch), false, false);
    }
    keyed(&mut edit, Key::Char('a'), true, false);
    keyed(&mut edit, Key::Char('c'), true, false);
    keyed(&mut edit, Key::Insert, true, false);
    keyed(&mut edit, Key::Char('x'), true, false);
    keyed(&mut edit, Key::Delete, false, true);
    assert_eq!(launcher::clipboard_text().as_deref(), Some("on the clipboard"));
    assert_eq!(edit.text, "hunter2", "nor cut out of it");
    assert!(!edit.can(EditCommand::Copy) && !edit.can(EditCommand::Cut) && edit.can(EditCommand::Delete));
    // Pasting into it works.
    keyed(&mut edit, Key::Char('v'), true, false);
    assert_eq!(edit.text, "on the clipboard");
    // The log-on screen's password boxes are such boxes.
    let login = login::Login::log_on(Vec::new());
    assert!(!login.fields[0].can(EditCommand::Copy));
}

#[test]
fn text_on_the_clipboard_as_ansi_only_pastes_too() {
    use crate::win32::clipboard::ClipFormat;
    clipboard().replace_from_shell(vec![(ClipFormat::Standard(1), b"caf\xE9\0".to_vec())]);
    assert_eq!(launcher::clipboard_text().as_deref(), Some("caf\u{e9}"));
}

#[test]
fn a_path_copied_pastes_into_run_and_the_launcher() {
    // In the VM a screenshot's "Copy path" put the path there, and neither
    // Run nor the launcher took it.
    let mut f = fixture("run-paste");
    launcher::copy_text("notepad C:\\README.TXT");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    ctrl(&mut f.shell, 'a');
    ctrl(&mut f.shell, 'v');
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\WINDOWS\\NOTEPAD.EXE", "C:\\README.TXT"));
    // Shift+Insert in the launcher's box.
    f.shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() });
    assert!(f.shell.launcher().is_some(), "Alt+Space opened the launcher");
    f.shell.key(Key::Insert, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.shell.launcher().unwrap().query(), "notepad C:\\README.TXT");
    // Ctrl+A, Ctrl+X there: cut out of the box, onto the clipboard.
    launcher::copy_text("x");
    ctrl(&mut f.shell, 'a');
    ctrl(&mut f.shell, 'x');
    assert_eq!(f.shell.launcher().unwrap().query(), "");
    assert_eq!(launcher::clipboard_text().as_deref(), Some("notepad C:\\README.TXT"));
}

fn run_text(shell: &Shell) -> String {
    match &shell.dialog.as_ref().expect("a dialog").kind {
        DialogKind::Run(run) => run.edit.text.clone(),
        _ => panic!("not Run"),
    }
}

#[test]
fn a_right_click_in_runs_box_offers_cut_copy_and_paste() {
    let mut f = fixture("run-menu");
    launcher::copy_text("C:\\Shots\\one.png");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Backspace);
    let rect = Shell::dialog_edit_rect(f.shell.dialog.as_ref().unwrap());
    right_click(&mut f.shell, center(rect));
    assert!(f.shell.menu_open(), "the box's menu");
    // Nothing selected and the box empty: only Paste can be done.
    let enabled = |shell: &Shell| shell.field_items().into_iter().filter(|i| i.enabled && !i.label.is_empty()).map(|i| i.label).collect::<Vec<_>>();
    assert_eq!(enabled(&f.shell), vec!["&Paste".to_string()]);
    click_item(&mut f.shell, "Paste");
    assert!(!f.shell.menu_open());
    assert_eq!(run_text(&f.shell), "C:\\Shots\\one.png");
    assert_eq!(f.shell.dialog_title(), Some("Run"), "the dialog stays");
    // The menu key opens it too; Select All, then Cut.
    press(&mut f.shell, Key::Apps);
    assert!(f.shell.menu_open());
    click_item(&mut f.shell, "Select All");
    right_click(&mut f.shell, center(rect));
    assert_eq!(enabled(&f.shell), vec!["&Undo".to_string(), "Cu&t".into(), "&Copy".into(), "&Paste".into(), "&Delete".into()]);
    launcher::copy_text("other");
    click_item(&mut f.shell, "Cut");
    assert_eq!(run_text(&f.shell), "");
    assert_eq!(launcher::clipboard_text().as_deref(), Some("C:\\Shots\\one.png"));
    // A click outside closes the menu, not the dialog.
    right_click(&mut f.shell, center(rect));
    click(&mut f.shell, (2, 2));
    assert!(!f.shell.menu_open());
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    // Escape closes the menu first, then the dialog.
    press(&mut f.shell, Key::Apps);
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.menu_open());
    assert_eq!(f.shell.dialog_title(), Some("Run"));
}

#[test]
fn renaming_keeps_its_name_box_through_its_menu() {
    let mut f = fixture("rename-menu");
    std::fs::write(disk(&f, "My Documents/a.txt"), b"").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    press(&mut f.shell, Key::F2);
    launcher::copy_text("Letter.txt");
    press(&mut f.shell, Key::Apps);
    assert!(f.shell.menu_open());
    click_item(&mut f.shell, "Paste");
    press(&mut f.shell, Key::Enter);
    assert!(disk(&f, "My Documents/Letter.txt").exists());
}

// ── Selecting in the shell's own text boxes (#629); their menu everywhere (#628)

fn win(shell: &mut Shell, ch: char) {
    shell.key(Key::Char(ch), Mods { logo: true, ..Mods::default() });
}

fn run_edit(shell: &Shell) -> &Edit {
    match &shell.dialog.as_ref().expect("a dialog").kind {
        DialogKind::Run(run) => &run.edit,
        _ => panic!("not Run"),
    }
}

/// Where the boundary before byte `n` of `text` is in a box drawn with
/// `look`.
fn x_at(look: &Look, text: &str, n: usize) -> i32 {
    look.x + glyphs::width_sized(&text[..n], false, look.size)
}

fn drag(shell: &mut Shell, from: (i32, i32), to: (i32, i32)) {
    shell.pointer_move(from.0, from.1);
    shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    shell.pointer_move(to.0, to.1);
    shell.pointer_up(to.0, to.1, Button::Left, false);
}

#[test]
fn runs_box_selects_by_dragging_double_clicking_shift_clicking_and_the_keys() {
    let mut f = fixture("run-select");
    win(&mut f.shell, 'r');
    ctrl(&mut f.shell, 'a');
    let text = "notepad C:\\README.TXT";
    type_text(&mut f.shell, text);
    let rect = Shell::dialog_edit_rect(f.shell.dialog.as_ref().unwrap());
    let look = Look::boxed(rect);
    let y = rect.top + rect.height() / 2;
    // A drag from before "C" to after "README".
    drag(&mut f.shell, (x_at(&look, text, 8) + 1, y), (x_at(&look, text, 17) - 1, y));
    assert_eq!(run_edit(&f.shell).selected(), "C:\\README");
    assert_eq!(f.shell.dialog_title(), Some("Run"), "the dialog stays");
    assert_eq!(f.shell.text_box_spoken().as_deref(), Some("Edit, notepad C:\\README.TXT, \"C:\\README\" selected"));
    // The button let go: moving no longer selects.
    f.shell.pointer_move(x_at(&look, text, 2), y);
    assert_eq!(run_edit(&f.shell).selected(), "C:\\README");
    // Ctrl+C copies just that; typing replaces it.
    launcher::copy_text("before");
    ctrl(&mut f.shell, 'c');
    assert_eq!(launcher::clipboard_text().as_deref(), Some("C:\\README"));
    // Shift+click: from the anchor (before "C") to there.
    f.shell.set_modifiers(Mods { shift: true, ..Mods::default() });
    click(&mut f.shell, (x_at(&look, text, 21), y));
    f.shell.set_modifiers(Mods::default());
    assert_eq!(run_edit(&f.shell).selected(), "C:\\README.TXT");
    // A double click on "notepad": the word and the space after it.
    let word = (x_at(&look, text, 3), y);
    click(&mut f.shell, (word.0 + 30, y));
    double_click(&mut f.shell, word);
    assert_eq!(run_edit(&f.shell).selected(), "notepad ");
    type_text(&mut f.shell, "write ");
    assert_eq!(run_edit(&f.shell).text, "write C:\\README.TXT");
    // Keys: Shift+Home from the end selects it all; Ctrl+Shift+Left a word.
    press(&mut f.shell, Key::End);
    f.shell.key(Key::Left, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert_eq!(run_edit(&f.shell).selected(), "TXT");
    f.shell.key(Key::Home, Mods { shift: true, ..Mods::default() });
    assert!(run_edit(&f.shell).all_selected());
    // Two presses far apart are no double click.
    click(&mut f.shell, (x_at(&look, text, 1), y));
    click(&mut f.shell, (x_at(&look, text, 12), y));
    assert!(!run_edit(&f.shell).has_selection());
}

#[test]
fn the_launchers_box_has_its_menu_and_selection_and_stays_open() {
    let mut f = fixture("launcher-menu");
    f.shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() });
    type_text(&mut f.shell, "note pad");
    let launcher = f.shell.launcher().unwrap();
    let (rect, look) = (launcher.search_rect(), launcher.search_look());
    let y = look.y + 4;
    // Shift+Left twice: "ad".
    f.shell.key(Key::Left, Mods { shift: true, ..Mods::default() });
    f.shell.key(Key::Left, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.shell.launcher().unwrap().edit.selected(), "ad");
    // A right-click in it: the menu, over the launcher, which stays.
    right_click(&mut f.shell, (x_at(&look, "note pad", 2), y));
    assert!(f.shell.menu_open() && f.shell.launcher().is_some());
    assert_eq!(f.shell.launcher().unwrap().edit.selected(), "ad", "a right-click keeps the selection");
    let menu = f.shell.menu.as_ref().unwrap().menu.rect();
    assert!(menu.top >= rect.top, "at the pointer: {menu:?}");
    launcher::copy_text("before");
    click_item(&mut f.shell, "Cut");
    assert!(!f.shell.menu_open() && f.shell.launcher().is_some());
    assert_eq!(f.shell.launcher().unwrap().query(), "note p");
    assert_eq!(launcher::clipboard_text().as_deref(), Some("ad"));
    // The menu key: under the caret, the first item that can be done lit;
    // Paste from it searches again.
    press(&mut f.shell, Key::Apps);
    assert!(f.shell.menu_open());
    assert_eq!(f.shell.spoken().as_deref(), Some("Undo, Ctrl+Z, menu item"));
    press(&mut f.shell, Key::Char('p'));
    assert_eq!(f.shell.launcher().unwrap().query(), "note pad");
    // A drag in the box selects; a click outside the menu but in the
    // launcher only closes the menu.
    drag(&mut f.shell, (x_at(&look, "note pad", 0) + 1, y), (x_at(&look, "note pad", 4), y));
    assert_eq!(f.shell.launcher().unwrap().edit.selected(), "note");
    right_click(&mut f.shell, (x_at(&look, "note pad", 1), y));
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.menu_open() && f.shell.launcher().is_some(), "Esc closes the menu, not the launcher");
}

#[test]
fn the_text_box_menu_follows_the_users_scale_over_its_panel() {
    let mut f = fixture("launcher-menu-scale");
    let key = format!("{}\\Control Panel\\Desktop", f.shell.user_key());
    crate::win32::registry::set(&key, "LogPixels", 4, &144u32.to_le_bytes());
    f.shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() });
    type_text(&mut f.shell, "x");
    press(&mut f.shell, Key::Apps);
    let big = f.shell.menu_item_rect("Cut").unwrap();
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Escape);
    win(&mut f.shell, 'r');
    press(&mut f.shell, Key::Apps);
    let normal = f.shell.menu_item_rect("Cut").unwrap();
    assert_eq!((normal.height(), big.height()), (20, 30), "150 %: rows half as tall again");
}

#[test]
fn clipboard_historys_search_box_has_the_menu_and_keeps_its_panel() {
    let mut f = fixture("clip-menu");
    f.shell.set_clip_history(true);
    win(&mut f.shell, 'v');
    type_text(&mut f.shell, "abc");
    let panel = f.shell.clip_panel().unwrap();
    let look = panel.search_look();
    right_click(&mut f.shell, (x_at(&look, "abc", 1), look.y + 4));
    assert!(f.shell.menu_open() && f.shell.clip_open());
    click_item(&mut f.shell, "Select All");
    assert!(f.shell.clip_panel().unwrap().edit.all_selected());
    right_click(&mut f.shell, (x_at(&look, "abc", 1), look.y + 4));
    click_item(&mut f.shell, "Delete");
    assert!(f.shell.clip_open());
    assert_eq!(f.shell.clip_panel().unwrap().query(), "");
}

#[test]
fn a_settings_field_takes_the_caret_where_clicked_and_has_the_menu() {
    let mut f = fixture("settings-field");
    f.shell.open_settings(settings::Section::Apps);
    let search = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap().search_rect();
    click(&mut f.shell, center(search));
    type_text(&mut f.shell, "paint brush");
    let look = Look::boxed(search);
    let y = center(search).1;
    // Clicked elsewhere first, then into the field: the caret where it was
    // pressed, not at the end.
    let page = |shell: &Shell| shell.settings.as_ref().unwrap().apps.as_ref().unwrap().search.clone();
    double_click(&mut f.shell, (x_at(&look, "paint brush", 8), y));
    assert_eq!(page(&f.shell).selected(), "brush");
    right_click(&mut f.shell, (x_at(&look, "paint brush", 8), y));
    assert!(f.shell.menu_open());
    launcher::copy_text("before");
    click_item(&mut f.shell, "Copy");
    assert_eq!(launcher::clipboard_text().as_deref(), Some("brush"));
    right_click(&mut f.shell, (x_at(&look, "paint brush", 8), y));
    click_item(&mut f.shell, "Delete");
    assert_eq!(page(&f.shell).text, "paint ");
    // A field not yet focused: a click focuses it and places the caret.
    press(&mut f.shell, Key::Escape);
    f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap().search_focus = false;
    click(&mut f.shell, (x_at(&look, "paint ", 2), y));
    let edit = page(&f.shell);
    assert!(f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap().search_focus);
    assert_eq!((edit.caret(), edit.has_selection()), (2, false));
}

#[test]
fn the_log_on_forms_boxes_have_the_menu_and_passwords_never_copy() {
    let mut f = fixture("login-menu");
    f.shell.login = Some(login::Login::setup());
    type_text(&mut f.shell, "Alice");
    let layout = f.shell.login.as_ref().unwrap().layout(f.shell.screen);
    // The name box: all of it can be copied.
    right_click(&mut f.shell, center(layout.fields[0]));
    assert!(f.shell.menu_open());
    click_item(&mut f.shell, "Select All");
    right_click(&mut f.shell, center(layout.fields[0]));
    let enabled = |shell: &Shell| shell.field_items().into_iter().filter(|i| i.enabled).map(|i| i.label.replace('&', "")).collect::<Vec<_>>();
    assert!(enabled(&f.shell).contains(&"Copy".to_string()));
    press(&mut f.shell, Key::Escape);
    // The password box: clicked, typed, all selected; Cut and Copy greyed.
    click(&mut f.shell, center(layout.fields[1]));
    assert_eq!(f.shell.login.as_ref().unwrap().focus, 1);
    type_text(&mut f.shell, "hunter2");
    ctrl(&mut f.shell, 'a');
    right_click(&mut f.shell, center(layout.fields[1]));
    let items = enabled(&f.shell);
    assert!(items.contains(&"Delete".to_string()) && !items.contains(&"Cut".to_string()) && !items.contains(&"Copy".to_string()), "{items:?}");
    hover_item(&mut f.shell, "Copy");
    assert_eq!(f.shell.spoken().as_deref(), Some("Copy, unavailable, Ctrl+C, menu item"));
    click_item(&mut f.shell, "Delete");
    assert_eq!(f.shell.login.as_ref().unwrap().fields[1].text, "");
}

/// #647: the caret of the shell's text box that has the keyboard (Run's
/// here) blinks at the user's GetCaretBlinkTime: on for a period from the
/// last key or press, off for one; a key shows it at once again; a blink
/// redraws only its rectangle; `CursorBlinkRate` -1 keeps it on.
#[test]
fn the_text_box_caret_blinks_and_a_key_shows_it_again() {
    // Its frames have the tray's speaker, drawn from the mixer: the
    // test's own (`fixture`), which no sound test elsewhere changes.
    let mut f = fixture("caret-blink");
    let start = 10_000_000;
    f.shell.caret_clock = Some(start);
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "notepad");
    let blink = u64::from(crate::win32::caret::BLINK_MS) * 1000;
    let painted = |shell: &Shell| {
        let mut frame = Surface::new(1024, 700, 24);
        shell.paint(&mut frame, Layer::Top, &[]);
        let caret = shell.caret_frame(&frame).expect("Run's box has the keyboard");
        (frame, caret)
    };
    // Just typed: on, the text's colour, a line beside the text.
    let (on_frame, mut caret) = painted(&f.shell);
    assert!(caret.on());
    let rect = caret.paint.rect();
    assert_eq!(rect.width(), 1, "a line a pixel wide at 100 %");
    assert!(rect.height() >= 13);
    let px = |frame: &Surface, x: i32, y: i32| frame.pixels[(y * frame.width + x) as usize] & 0xFF_FFFF;
    for y in rect.top..rect.bottom {
        assert_eq!(px(&on_frame, rect.left, y), theme::text() & 0xFF_FFFF, "row {y}");
    }
    let due = caret.due().expect("it blinks");
    assert_eq!(due, f.shell.caret_since + blink);
    // A period later: the next paint leaves it out; the box's own colour there.
    f.shell.caret_clock = Some(start + blink);
    let (off_frame, off) = painted(&f.shell);
    assert!(!off.on());
    for y in rect.top..rect.bottom {
        assert_ne!(px(&off_frame, rect.left, y), theme::text() & 0xFF_FFFF, "row {y}");
    }
    let differ: Vec<usize> = (0..on_frame.pixels.len()).filter(|&i| on_frame.pixels[i] != off_frame.pixels[i]).collect();
    assert_eq!(differ.len(), rect.height() as usize, "the phases differ only in the caret");
    // A blink of the frame painted on turns it into the one painted off,
    // changing only the caret's rectangle; and back a period on.
    let mut frame = on_frame.clone();
    assert_eq!(caret.blink(&mut frame, due - 1), None, "not yet");
    assert_eq!(caret.blink(&mut frame, due), Some(rect));
    assert!(frame.pixels.iter().zip(&off_frame.pixels).all(|(a, b)| a & 0xFF_FFFF == b & 0xFF_FFFF));
    assert_eq!(caret.due(), Some(due + blink));
    assert_eq!(caret.blink(&mut frame, due + blink), Some(rect));
    assert!(frame.pixels.iter().zip(&on_frame.pixels).all(|(a, b)| a & 0xFF_FFFF == b & 0xFF_FFFF));
    // A key (an arrow: nothing typed) shows it at once.
    press(&mut f.shell, Key::Left);
    let (_, again) = painted(&f.shell);
    assert!(again.on(), "a key restarts the on phase");
    // So does a press in the box.
    f.shell.caret_clock = Some(start + 2 * blink);
    assert!(!painted(&f.shell).1.on());
    click(&mut f.shell, (rect.left - 10, rect.top + 5));
    assert!(painted(&f.shell).1.on(), "a press restarts it");
    // The user's blink time: none (-1), steady.
    let desktop = format!("{}\\Control Panel\\Desktop", f.shell.user_key());
    crate::win32::registry::set_string(&desktop, "CursorBlinkRate", b"-1");
    press(&mut f.shell, Key::End);
    f.shell.caret_clock = Some(start + 10 * blink);
    let (_, steady) = painted(&f.shell);
    assert!(steady.on() && steady.due().is_none(), "INFINITE: it does not blink");
    crate::win32::registry::set_string(&desktop, "CursorBlinkRate", b"300");
    press(&mut f.shell, Key::End);
    assert_eq!(painted(&f.shell).1.due(), Some(f.shell.caret_since + 300_000));
    crate::win32::registry::delete_value(&desktop, "CursorBlinkRate");
}

/// #647: a caret that something was drawn over since its box painted
/// (the box's menu, open under the pointer) is not blinked: a blink would
/// draw through what covers it.
#[test]
fn a_covered_caret_does_not_blink() {
    let mut f = fixture("caret-covered");
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    type_text(&mut f.shell, "x");
    let mut frame = Surface::new(1024, 700, 24);
    f.shell.paint(&mut frame, Layer::Top, &[]);
    let rect = f.shell.caret_frame(&frame).unwrap().paint.rect();
    // Something over the caret after its box painted.
    f.shell.paint(&mut frame, Layer::Top, &[]);
    for y in rect.top..rect.bottom {
        frame.pixels[(y * 1024 + rect.left) as usize] = 0x12_3456;
    }
    assert!(f.shell.caret_frame(&frame).is_none());
    // No box with the keyboard: none.
    press(&mut f.shell, Key::Escape);
    let mut frame = Surface::new(1024, 700, 24);
    f.shell.paint(&mut frame, Layer::Top, &[]);
    assert!(f.shell.caret_frame(&frame).is_none());
}

/// #654: a shell dialog over the program in use (Run, a message box) is
/// the window in use while it is up, as on Windows, where it is the
/// foreground window: the shell has the focus (the desktop deactivates
/// the program) and says the dialog is over a program (closing it gives
/// that program the focus back). Clipboard history keeps the program in
/// use (Windows' Win+V does too); over the desktop a dialog gives nothing
/// back.
#[test]
fn a_dialog_over_a_program_is_the_window_in_use() {
    let mut f = fixture("dialog-focus");
    f.shell.focus_program();
    assert!(!f.shell.has_focus() && !f.shell.dialog_over_program());
    // Win+R, then Esc.
    win(&mut f.shell, 'r');
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    assert!(f.shell.has_focus() && f.shell.dialog_over_program() && f.shell.wants_keyboard());
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.dialog_title(), None);
    assert!(!f.shell.has_focus() && !f.shell.dialog_over_program() && !f.shell.wants_keyboard());
    // A message box, then OK (Enter).
    f.shell.show_message("Run", "Cannot find the file 'nothing'.");
    assert!(f.shell.has_focus() && f.shell.dialog_over_program());
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.has_focus() && !f.shell.dialog_over_program());
    // Its OK button clicked.
    f.shell.show_message("Run", "Cannot find the file 'nothing'.");
    let ok = f.shell.dialog_button_rect("OK").expect("an OK button");
    click(&mut f.shell, center(ok));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(!f.shell.has_focus());
    // Clipboard history: the program stays in use.
    f.shell.set_clip_history(true);
    win(&mut f.shell, 'v');
    assert!(f.shell.clip_open() && f.shell.wants_keyboard());
    assert!(!f.shell.has_focus() && !f.shell.dialog_over_program());
    press(&mut f.shell, Key::Escape);
    // Over the desktop: the shell had the focus already.
    f.shell.focus = Focus::Desktop;
    win(&mut f.shell, 'r');
    assert!(f.shell.has_focus() && !f.shell.dialog_over_program());
}

/// #655: the shell's text box caret blinks at what a program set with
/// SetCaretBlinkTime (system-wide, until log-off) over the user's
/// CursorBlinkRate.
#[test]
fn the_text_box_caret_follows_set_caret_blink_time() {
    let mut f = fixture("caret-session");
    f.shell.caret_clock = Some(10_000_000);
    let desktop = format!("{}\\Control Panel\\Desktop", f.shell.user_key());
    crate::win32::registry::set_string(&desktop, "CursorBlinkRate", b"300");
    win(&mut f.shell, 'r');
    type_text(&mut f.shell, "x");
    let due = |shell: &Shell| {
        let mut frame = Surface::new(1024, 700, 24);
        shell.paint(&mut frame, Layer::Top, &[]);
        shell.caret_frame(&frame).expect("Run's box has the keyboard").due()
    };
    assert_eq!(due(&f.shell), Some(f.shell.caret_since + 300_000), "the user's rate");
    crate::win32::caret::set_session_blink(700);
    assert_eq!(due(&f.shell), Some(f.shell.caret_since + 700_000), "a program's, at once");
    press(&mut f.shell, Key::End);
    assert_eq!(due(&f.shell), Some(f.shell.caret_since + 700_000), "and after a key");
    crate::win32::caret::set_session_blink(crate::win32::caret::NO_BLINK);
    assert_eq!(due(&f.shell), None, "INFINITE");
    // Log-off: the user's rate again.
    crate::win32::caret::session_changed();
    press(&mut f.shell, Key::End);
    assert_eq!(due(&f.shell), Some(f.shell.caret_since + 300_000));
    crate::win32::registry::delete_value(&desktop, "CursorBlinkRate");
}
