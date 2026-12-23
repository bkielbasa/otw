//! Files between the shell and programs; feedback, conflicts, elevation and
//! saved drops.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Files between the shell and programs (#517, #518) ───────────────────

/// The centre of row `name` in the folder window.
fn row_of(shell: &Shell, name: &str) -> (i32, i32) {
    let e = shell.explorer.as_ref().expect("the folder window");
    let index = e.entries.iter().position(|entry| entry.name == name).unwrap_or_else(|| panic!("{name} listed"));
    let rows = shell.rows_rect(e);
    (rows.left + 40, rows.top + (index - e.scroll) as i32 * ROW_HEIGHT + ROW_HEIGHT / 2)
}

/// Press at `from`, drag to `to` (over a program's window: `program`),
/// let go.
fn drag_to(shell: &mut Shell, from: (i32, i32), to: (i32, i32), program: bool) -> PointerOutcome {
    shell.pointer_move(from.0, from.1);
    shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    shell.pointer_move(from.0 + 10, from.1 + 10);
    shell.pointer_move(to.0, to.1);
    shell.pointer_up(to.0, to.1, Button::Left, program)
}

#[test]
fn files_copied_in_the_folder_window_are_on_the_clipboard_as_explorer_puts_them() {
    use crate::win32::clipboard::{dropped_files, ClipFormat, CF_HDROP};
    let mut f = fixture("files-clipboard");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'c');
    let entries = clipboard().with(|c| c.entries.clone());
    let format = |f: ClipFormat| entries.iter().find(|(g, _)| *g == f).map(|(_, b)| b.clone()).unwrap_or_else(|| panic!("{f:?} offered"));
    let (names, _) = dropped_files(&format(ClipFormat::Standard(CF_HDROP)));
    assert_eq!(names.iter().map(|n| String::from_utf16_lossy(n)).collect::<Vec<_>>(), ["C:\\My Documents\\note.txt"]);
    assert_eq!(format(ClipFormat::Named("Preferred DropEffect".into())), 5u32.to_le_bytes(), "copy | link");
    let name: Vec<u8> = "C:\\My Documents\\note.txt".encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
    assert_eq!(format(ClipFormat::Named("FileNameW".into())), name);
    assert_eq!(dragfiles::clipboard_files_of(&entries), Some((vec!["C:\\My Documents\\note.txt".to_string()], false)));
    // Cut: a move.
    ctrl(&mut f.shell, 'x');
    let entries = clipboard().with(|c| c.entries.clone());
    assert_eq!(dragfiles::clipboard_files_of(&entries), Some((vec!["C:\\My Documents\\note.txt".to_string()], true)));
}

#[test]
fn files_a_program_put_on_the_clipboard_paste_in_the_folder_window() {
    use crate::win32::clipboard::{ClipFormat, CF_HDROP};
    let mut f = fixture("files-paste");
    std::fs::create_dir_all(disk(&f, "Temp")).unwrap();
    std::fs::write(disk(&f, "Temp/a.txt"), b"a").unwrap();
    std::fs::write(disk(&f, "Temp/b.txt"), b"b").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    // A program's CF_HDROP alone: copied.
    clipboard().replace_from_shell(vec![(ClipFormat::Standard(CF_HDROP), crate::win32::clipboard::dropfiles(&["C:\\Temp\\a.txt"], (0, 0), false))]);
    assert!(f.shell.can_paste());
    ctrl(&mut f.shell, 'v');
    assert_eq!(std::fs::read(disk(&f, "My Documents/a.txt")).unwrap(), b"a");
    assert!(disk(&f, "Temp/a.txt").exists());
    // Cut in a program (Preferred DropEffect: move): moved, and the
    // clipboard no longer offers it.
    clipboard().replace_from_shell(dragfiles::clipboard_entries(&["C:\\Temp\\b.txt".to_string()], true));
    ctrl(&mut f.shell, 'v');
    assert!(disk(&f, "My Documents/b.txt").exists());
    assert!(!disk(&f, "Temp/b.txt").exists());
    assert!(!f.shell.can_paste());
    // Text on the clipboard: nothing to paste here.
    crate::shell::launcher::copy_text("hello");
    assert!(!f.shell.can_paste());
    // The shell's own copy no longer on the clipboard (a program copied
    // since): not pasted.
    f.shell.select_name(Place::Explorer, "a.txt");
    ctrl(&mut f.shell, 'c');
    crate::shell::launcher::copy_text("later");
    ctrl(&mut f.shell, 'v');
    assert!(!disk(&f, "My Documents/Copy of a.txt").exists());
}

#[test]
fn files_dragged_out_of_the_folder_window_onto_a_program_are_handed_to_it() {
    let mut f = fixture("drag-to-program");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let from = row_of(&f.shell, "note.txt");
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let to = (rect.right + 20, rect.top + 40);
    assert!(to.0 < 1024 && !f.shell.in_explorer(to.0, to.1));
    f.shell.pointer_move(from.0, from.1);
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(to.0, to.1);
    // (Until the program says what it would do: the no-drop pointer.)
    assert_eq!(f.shell.drag_cursor(to.0, to.1, true), Some(Shape::No));
    assert_eq!(f.shell.drag_cursor(10, 690, false), Some(Shape::No), "the taskbar");
    assert_eq!(f.shell.pointer_up(to.0, to.1, Button::Left, true), PointerOutcome::Handled);
    let drops = f.shell.take_file_drops();
    assert_eq!(drops.len(), 1);
    assert_eq!((drops[0].at, drops[0].keys, drops[0].paths.clone()), (to, 0, vec!["C:\\My Documents\\note.txt".to_string()]));
    // The drag had not reached the program (no desktop step): the files
    // arrive all at once.
    let mut wire = TestWire::default();
    assert!(drops.into_iter().next().unwrap().deliver(&mut wire, Some((7, 0x40))));
    assert_eq!(wire.messages(), [(7, 0x40, crate::win32::dragdrop::DROP_FILES)]);
    assert_eq!(crate::win32::dragdrop::files_of(&wire.sent[0].3.entries), ["C:\\My Documents\\note.txt"]);
    assert_eq!(f.shell.drag_cursor(to.0, to.1, true), None, "the drag ended");
    // A click is no drag.
    f.shell.last_click = None;
    click(&mut f.shell, from);
    assert!(f.shell.take_file_drops().is_empty());
}

#[test]
fn files_dragged_onto_a_folder_or_the_desktop_move_and_with_ctrl_are_copied() {
    let mut f = fixture("drag-to-folder");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::write(disk(&f, "My Documents/other.txt"), b"o").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    // Onto a folder in the same window: moved into it.
    let (from, to) = (row_of(&f.shell, "note.txt"), row_of(&f.shell, "Sub"));
    assert_eq!(drag_to(&mut f.shell, from, to, false), PointerOutcome::Handled);
    assert!(disk(&f, "My Documents/Sub/note.txt").exists());
    assert!(!disk(&f, "My Documents/note.txt").exists());
    // With Ctrl, onto the desktop: copied there.
    let from = row_of(&f.shell, "other.txt");
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let desktop = (rect.right + 20, rect.bottom - 10);
    f.shell.last_click = None;
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(desktop.0, desktop.1);
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    assert_eq!(f.shell.drag_cursor(desktop.0, desktop.1, false), Some(Shape::DragCopy));
    f.shell.pointer_up(desktop.0, desktop.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
    assert!(disk(&f, "WINDOWS/Desktop/other.txt").exists());
    assert!(disk(&f, "My Documents/other.txt").exists());
    // Onto its own folder: nothing.
    f.shell.last_click = None;
    let from = row_of(&f.shell, "other.txt");
    drag_to(&mut f.shell, from, (from.0, from.1 + 2 * ROW_HEIGHT), false);
    assert!(disk(&f, "My Documents/other.txt").exists());
}

/// The names selected in the folder window.
fn selected_names(shell: &Shell) -> Vec<String> {
    shell.selected_paths(Place::Explorer).iter().map(|p| p.last().cloned().unwrap_or_default()).collect()
}

#[test]
fn ctrl_drag_of_a_selected_file_copies_the_whole_selection() {
    // #682: Ctrl+press on an item already selected keeps it selected (as
    // Explorer does), so a Ctrl+drag copies all that is selected.
    let mut f = fixture("ctrl-drag-selected");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::write(disk(&f, "My Documents/other.txt"), b"o").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let (note, other, sub) = (row_of(&f.shell, "note.txt"), row_of(&f.shell, "other.txt"), row_of(&f.shell, "Sub"));
    click(&mut f.shell, note);
    f.shell.last_click = None;
    ctrl_click(&mut f.shell, other);
    assert_eq!(selected_names(&f.shell), ["note.txt", "other.txt"]);
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.pointer_move(other.0, other.1);
    f.shell.pointer_down(other.0, other.1, Button::Left, false, &[]);
    assert_eq!(selected_names(&f.shell), ["note.txt", "other.txt"], "the press keeps the selection");
    f.shell.pointer_move(other.0 + 10, other.1 + 10);
    f.shell.pointer_move(sub.0, sub.1);
    assert_eq!(f.shell.drag_cursor(sub.0, sub.1, false), Some(Shape::DragCopy));
    f.shell.pointer_up(sub.0, sub.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
    for name in ["note.txt", "other.txt"] {
        assert!(disk(&f, &format!("My Documents/Sub/{name}")).exists(), "{name} copied");
        assert!(disk(&f, &format!("My Documents/{name}")).exists(), "{name} kept");
    }
}

#[test]
fn ctrl_drag_of_the_one_selected_item_copies_it() {
    // #682 as seen in the VM: the folder selected alone, Ctrl+dragged onto
    // another folder.
    let mut f = fixture("ctrl-drag-one");
    std::fs::create_dir_all(disk(&f, "My Documents/Test")).unwrap();
    std::fs::write(disk(&f, "My Documents/Test/a.txt"), b"a").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "Test");
    let (test, sub) = (row_of(&f.shell, "Test"), row_of(&f.shell, "Sub"));
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    drag_to(&mut f.shell, test, sub, false);
    f.shell.set_modifiers(Mods::default());
    finish_jobs(&mut f.shell);
    assert!(disk(&f, "My Documents/Sub/Test/a.txt").exists(), "copied");
    assert!(disk(&f, "My Documents/Test/a.txt").exists(), "kept");
}

#[test]
fn ctrl_click_on_a_selected_item_deselects_it_at_the_release() {
    let mut f = fixture("ctrl-click-toggle");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::write(disk(&f, "My Documents/other.txt"), b"o").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let (note, other) = (row_of(&f.shell, "note.txt"), row_of(&f.shell, "other.txt"));
    click(&mut f.shell, note);
    f.shell.last_click = None;
    ctrl_click(&mut f.shell, other);
    // Pressed with Ctrl: still selected; let go without a drag: taken out,
    // even if Ctrl came up first.
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.pointer_down(note.0, note.1, Button::Left, false, &[]);
    assert_eq!(selected_names(&f.shell), ["note.txt", "other.txt"]);
    f.shell.set_modifiers(Mods::default());
    f.shell.pointer_up(note.0, note.1, Button::Left, false);
    assert_eq!(selected_names(&f.shell), ["other.txt"]);
    // The last one too.
    f.shell.last_click = None;
    ctrl_click(&mut f.shell, other);
    assert!(selected_names(&f.shell).is_empty());
    // An item not selected is added at the press.
    f.shell.last_click = None;
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.pointer_down(note.0, note.1, Button::Left, false, &[]);
    assert_eq!(selected_names(&f.shell), ["note.txt"]);
    f.shell.pointer_up(note.0, note.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
    assert_eq!(selected_names(&f.shell), ["note.txt"]);
    // A plain press on one of several still selects it alone at the release.
    f.shell.last_click = None;
    ctrl_click(&mut f.shell, other);
    f.shell.last_click = None;
    click(&mut f.shell, note);
    assert_eq!(selected_names(&f.shell), ["note.txt"]);
}

#[test]
fn ctrl_click_on_the_selected_desktop_icon_deselects_it_at_the_release() {
    let mut f = fixture("ctrl-click-desktop");
    std::fs::write(disk(&f, "WINDOWS/Desktop/note.txt"), b"desk").unwrap();
    f.shell.refresh();
    let index = f.shell.icons.iter().position(|icon| icon.label == "note.txt").expect("desktop icon");
    let at = center(f.shell.icon_hit(index));
    click(&mut f.shell, at);
    assert_eq!(f.shell.desktop_selected, Some(index));
    f.shell.last_click = None;
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.pointer_down(at.0, at.1, Button::Left, false, &[]);
    assert_eq!(f.shell.desktop_selected, Some(index), "kept at the press");
    f.shell.pointer_up(at.0, at.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
    assert_eq!(f.shell.desktop_selected, None);
    // An icon that is no file (nothing to drag): Ctrl+click toggles it too.
    let computer = f.shell.icons.iter().position(|icon| icon.label == "My Computer").expect("My Computer");
    let at = center(f.shell.icon_hit(computer));
    f.shell.last_click = None;
    click(&mut f.shell, at);
    assert_eq!(f.shell.desktop_selected, Some(computer));
    f.shell.last_click = None;
    ctrl_click(&mut f.shell, at);
    assert_eq!(f.shell.desktop_selected, None);
}

#[test]
fn a_programs_files_dropped_on_the_shell_are_moved_or_copied_there() {
    use crate::win32::dragdrop::{file_entries, ShellDrop, DROPEFFECT_COPY, DROPEFFECT_MOVE};
    let mut f = fixture("drop-from-program");
    std::fs::create_dir_all(disk(&f, "Temp")).unwrap();
    std::fs::write(disk(&f, "Temp/a.txt"), b"a").unwrap();
    std::fs::write(disk(&f, "Temp/b.txt"), b"b").unwrap();
    let drop = |at, effect, name: &str| ShellDrop { id: 1, at, keys: 0, effect, entries: file_entries(&[name]) };
    // On the desktop, moved.
    assert!(f.shell.drop_from_program(&drop((900, 600), DROPEFFECT_MOVE, "C:\\Temp\\a.txt")));
    assert!(disk(&f, "WINDOWS/Desktop/a.txt").exists());
    assert!(!disk(&f, "Temp/a.txt").exists());
    // In the folder window, copied into the folder it shows.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    assert!(f.shell.drop_from_program(&drop((rect.left + 60, rect.bottom - 30), DROPEFFECT_COPY, "C:\\Temp\\b.txt")));
    assert!(disk(&f, "My Documents/b.txt").exists() && disk(&f, "Temp/b.txt").exists());
    // Nothing that exists: nothing done.
    assert!(!f.shell.drop_from_program(&drop((900, 600), DROPEFFECT_COPY, "C:\\Temp\\gone.txt")));
}

/// Drag `from` to `to` with `mods` held from the first move on (as a user
/// presses Alt once the drag started), let go.
fn drag_with(shell: &mut Shell, from: (i32, i32), to: (i32, i32), mods: Mods) -> Option<Shape> {
    shell.last_click = None;
    shell.pointer_move(from.0, from.1);
    shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    shell.pointer_move(from.0 + 10, from.1 + 10);
    shell.set_modifiers(mods);
    shell.pointer_move(to.0, to.1);
    let cursor = shell.drag_cursor(to.0, to.1, false);
    shell.pointer_up(to.0, to.1, Button::Left, false);
    shell.set_modifiers(Mods::default());
    cursor
}

/// The shortcut file at `path` on the fixture's disk: its target and
/// folder to start in.
fn shortcut_at(f: &Fixture, path: &str) -> (String, String) {
    let link = crate::win32::lnk::read(&std::fs::read(disk(f, path)).unwrap_or_else(|_| panic!("{path} made"))).expect("a shortcut");
    (link.target, link.working_dir)
}

#[test]
fn files_copied_and_dragged_carry_their_shell_idlist_array() {
    use crate::win32::clipboard::ClipFormat;
    use crate::win32::shellfolder::{cida_paths, SHELL_IDLIST};
    let mut f = fixture("files-idlist");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::write(disk(&f, "My Documents/other.txt"), b"o").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'a');
    ctrl(&mut f.shell, 'c');
    let entries = clipboard().with(|c| c.entries.clone());
    let cida = entries.iter().find(|(g, _)| *g == ClipFormat::Named(SHELL_IDLIST.into())).map(|(_, b)| b.clone()).expect("Shell IDList Array offered");
    // Two items of one folder: the folder's list, then each name's.
    assert_eq!(u32::from_le_bytes(cida[..4].try_into().unwrap()), 2);
    let mut paths = cida_paths(&cida);
    paths.sort();
    assert_eq!(paths, ["C:\\My Documents\\note.txt", "C:\\My Documents\\other.txt"]);
    // A program's drop of only that list (no CF_HDROP) is files too.
    let only = vec![(ClipFormat::Named(SHELL_IDLIST.into()), cida)];
    let mut names = crate::win32::dragdrop::files_of(&only);
    names.sort();
    assert_eq!(names, paths);
    // The drag carries it as the clipboard does.
    let mut wire = TestWire::default();
    let drop = dragfiles::FileDrop { at: (10, 10), keys: 0, paths: vec!["C:\\My Documents\\note.txt".into()], out: None };
    assert!(drop.deliver(&mut wire, Some((7, 0x40))));
    let sent = &wire.sent[0].3.entries;
    let cida = sent.iter().find(|(g, _)| *g == ClipFormat::Named(SHELL_IDLIST.into())).map(|(_, b)| b.clone()).expect("in the drag");
    assert_eq!(cida_paths(&cida), ["C:\\My Documents\\note.txt"]);
}

#[test]
fn an_alt_drag_makes_shortcuts_named_as_windows_10_names_them() {
    let mut f = fixture("drag-link");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let desktop = (rect.right + 20, rect.bottom - 10);
    let alt = Mods { alt: true, ..Mods::default() };
    // Alt onto the desktop: the link pointer, then "note.txt - Shortcut"
    // pointing at it, starting in its folder; the file stays.
    let from = row_of(&f.shell, "note.txt");
    assert_eq!(drag_with(&mut f.shell, from, desktop, alt), Some(Shape::DragLink));
    assert_eq!(shortcut_at(&f, "WINDOWS/Desktop/note.txt - Shortcut.lnk"), ("C:\\My Documents\\note.txt".into(), "C:\\My Documents".into()));
    assert!(disk(&f, "My Documents/note.txt").exists());
    // Alt pressed while the drag rests: the link pointer at once (the
    // drag took the key); not dragging, the key is not the drag's.
    let from = row_of(&f.shell, "note.txt");
    f.shell.last_click = None;
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(desktop.0, desktop.1);
    assert_eq!(f.shell.drag_cursor(desktop.0, desktop.1, false), Some(Shape::DragMove));
    assert!(f.shell.drag_modifiers(alt));
    assert_eq!(f.shell.drag_cursor(desktop.0, desktop.1, false), Some(Shape::DragLink));
    assert!(f.shell.drag_modifiers(Mods::default()));
    f.shell.pointer_up(desktop.0, desktop.1, Button::Left, false);
    assert!(!f.shell.drag_modifiers(alt));
    f.shell.set_modifiers(Mods::default());
    // Without Alt, let go: moved there.
    assert!(disk(&f, "WINDOWS/Desktop/note.txt").exists());
    assert!(!disk(&f, "My Documents/note.txt").exists());
    // (Back again.)
    std::fs::rename(disk(&f, "WINDOWS/Desktop/note.txt"), disk(&f, "My Documents/note.txt")).unwrap();
    f.shell.refresh();
    // Again: the next free number, as Windows numbers it.
    let from = row_of(&f.shell, "note.txt");
    drag_with(&mut f.shell, from, desktop, alt);
    assert!(disk(&f, "WINDOWS/Desktop/note.txt - Shortcut (2).lnk").exists());
    // Ctrl+Shift onto a folder: the shortcut in it.
    let (from, sub) = (row_of(&f.shell, "note.txt"), row_of(&f.shell, "Sub"));
    let both = Mods { ctrl: true, shift: true, ..Mods::default() };
    assert_eq!(drag_with(&mut f.shell, from, sub, both), Some(Shape::DragLink));
    assert_eq!(shortcut_at(&f, "My Documents/Sub/note.txt - Shortcut.lnk").0, "C:\\My Documents\\note.txt");
    assert!(disk(&f, "My Documents/note.txt").exists());
    // Alt in the folder the file is in: there, beside it.
    let from = row_of(&f.shell, "note.txt");
    drag_with(&mut f.shell, from, (from.0, from.1 + 3 * ROW_HEIGHT), alt);
    assert!(disk(&f, "My Documents/note.txt - Shortcut.lnk").exists());
    // A folder: no folder to start in.
    let from = row_of(&f.shell, "Sub");
    drag_with(&mut f.shell, from, desktop, alt);
    assert_eq!(shortcut_at(&f, "WINDOWS/Desktop/Sub - Shortcut.lnk"), ("C:\\My Documents\\Sub".into(), String::new()));
    // A shortcut: a copy of it, named as it is shown.
    f.shell.refresh();
    let from = row_of(&f.shell, "note.txt - Shortcut.lnk");
    drag_with(&mut f.shell, from, sub, alt);
    assert_eq!(shortcut_at(&f, "My Documents/Sub/note.txt - Shortcut - Shortcut.lnk").0, "C:\\My Documents\\note.txt");
    // The shortcut made opens what it points at.
    let link = parse_path("C:\\WINDOWS\\Desktop\\note.txt - Shortcut.lnk");
    assert_eq!(f.shell.resolve_link(&link).map(|(target, _)| target), Some(parse_path("C:\\My Documents\\note.txt")));
}

#[test]
fn a_programs_link_drop_on_the_shell_makes_shortcuts() {
    use crate::win32::dragdrop::{file_entries, shell_drop_effect, shell_takes, MK_ALT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE};
    let mut f = fixture("drop-link");
    std::fs::create_dir_all(disk(&f, "Temp")).unwrap();
    std::fs::write(disk(&f, "Temp/a.txt"), b"a").unwrap();
    let entries = file_entries(&["C:\\Temp\\a.txt"]);
    // Alt held over the shell, or a source that allows only linking: a link.
    let takes = shell_takes(&entries);
    assert_eq!(shell_drop_effect(&takes, MK_ALT, DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK), DROPEFFECT_LINK);
    assert_eq!(shell_drop_effect(&takes, 0, DROPEFFECT_LINK), DROPEFFECT_LINK);
    let drop = crate::win32::dragdrop::ShellDrop { id: 2, at: (900, 600), keys: MK_ALT, effect: DROPEFFECT_LINK, entries: file_entries(&["C:\\Temp\\a.txt"]) };
    assert!(f.shell.drop_from_program(&drop));
    assert_eq!(shortcut_at(&f, "WINDOWS/Desktop/a.txt - Shortcut.lnk"), ("C:\\Temp\\a.txt".into(), "C:\\Temp".into()));
    assert!(disk(&f, "Temp/a.txt").exists(), "the file stays");
}

#[test]
fn the_shell_tells_drags_where_its_windows_are() {
    use crate::win32::dragdrop::{locate, Over, Screen};
    let mut f = fixture("drop-places");
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let places = f.shell.drop_places();
    assert!(places.over.contains(&(rect, true)), "the folder window in use, in front: {places:?}");
    assert!(places.desktop);
    let screen = Screen { views: Vec::new(), shell: places };
    assert_eq!(locate(&screen, rect.left + 5, rect.top + 40), Over::Shell);
    assert_eq!(locate(&screen, 5, 690), Over::Nothing, "the taskbar");
    // In use by a program, it is behind the programs.
    f.shell.focus_program();
    let places = f.shell.drop_places();
    assert!(places.under.contains(&(rect, true)) && !places.over.contains(&(rect, true)));
}

// ── Feedback, conflicts, elevation, saved drops (#662, #664, #665) ────────

/// The wire between the shell's drag and programs, as a test sees it.
#[derive(Default)]
struct TestWire {
    sent: Vec<(u32, u32, u32, crate::win32::dragdrop::Payload, bool)>,
    answers: HashMap<u64, u32>,
}

impl crate::win32::dragdrop::Wire for TestWire {
    fn send(&mut self, pid: u32, hwnd: u32, message: u32, payload: &crate::win32::dragdrop::Payload, answered: bool) -> u64 {
        self.sent.push((pid, hwnd, message, payload.clone(), answered));
        self.sent.len() as u64
    }
    fn answer(&mut self, id: u64) -> Option<u32> {
        self.answers.remove(&id)
    }
    fn alive(&mut self, _pid: u32) -> bool {
        true
    }
    fn abandon(&mut self, _pid: u32, _id: u64) {}
}

impl TestWire {
    fn messages(&self) -> Vec<(u32, u32, u32)> {
        self.sent.iter().map(|s| (s.0, s.1, s.2)).collect()
    }
    fn answer_last(&mut self, effect: u32) {
        self.answers.insert(self.sent.len() as u64, effect);
    }
}

#[test]
fn a_program_under_the_shells_drag_says_what_it_would_do_and_the_pointer_shows_it() {
    use crate::win32::dragdrop::{DRAG_DROP, DRAG_ENTER, DRAG_LEAVE, DRAG_OVER, DROPEFFECT_COPY, DROPEFFECT_LINK, MK_LBUTTON, NO_TARGET};
    let mut f = fixture("drag-feedback");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let from = row_of(&f.shell, "note.txt");
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let over = (rect.right + 20, rect.top + 40);
    let mut wire = TestWire::default();
    let program = Some((7, 0x40));
    f.shell.pointer_move(from.0, from.1);
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    // Not dragging yet: the program hears nothing.
    assert!(!f.shell.program_drag_step(&mut wire, program, 0));
    assert!(wire.sent.is_empty());
    f.shell.pointer_move(over.0, over.1);
    assert!(f.shell.dragging_files());
    // Over the program: DragEnter with the files (CF_HDROP and their
    // names), the button down; it answers copy, and the pointer says so.
    f.shell.program_drag_step(&mut wire, program, 1_000);
    assert_eq!(wire.messages(), [(7, 0x40, DRAG_ENTER)]);
    let enter = wire.sent[0].3.clone();
    assert_eq!((enter.at, enter.keys, enter.allowed), (over, MK_LBUTTON, DROPEFFECT_COPY | 2 | DROPEFFECT_LINK));
    assert_eq!(crate::win32::dragdrop::files_of(&enter.entries), ["C:\\My Documents\\note.txt"]);
    wire.answer_last(DROPEFFECT_COPY);
    assert!(f.shell.program_drag_step(&mut wire, program, 2_000));
    assert_eq!(f.shell.drag_cursor(over.0, over.1, true), Some(Shape::DragCopy));
    // A move: DragOver; it refuses there (no target under the pointer):
    // the no-drop pointer.
    f.shell.pointer_move(over.0 + 5, over.1);
    f.shell.program_drag_step(&mut wire, program, 3_000);
    assert_eq!(wire.messages()[1], (7, 0x40, DRAG_OVER));
    wire.answer_last(NO_TARGET);
    f.shell.program_drag_step(&mut wire, program, 4_000);
    assert_eq!(f.shell.drag_cursor(over.0 + 5, over.1, true), Some(Shape::No));
    // The pointer rests: DragOver again on the drag's timer.
    f.shell.program_drag_step(&mut wire, program, 4_000 + crate::win32::dragdrop::DRAG_TICK_US);
    assert_eq!(wire.messages()[2], (7, 0x40, DRAG_OVER));
    wire.answer_last(DROPEFFECT_COPY);
    f.shell.program_drag_step(&mut wire, program, 60_000);
    // Off the program (onto the desktop): DragLeave; the shell's own
    // pointer again.
    f.shell.pointer_move(over.0 + 100, rect.bottom - 10);
    f.shell.program_drag_step(&mut wire, None, 70_000);
    assert_eq!(wire.messages()[3], (7, 0x40, DRAG_LEAVE));
    assert_eq!(f.shell.drag_cursor(over.0 + 100, rect.bottom - 10, false), Some(Shape::DragMove));
    // Back, and let go there once it said copy: its target drops.
    f.shell.pointer_move(over.0, over.1);
    f.shell.program_drag_step(&mut wire, program, 80_000);
    assert_eq!(wire.messages()[4], (7, 0x40, DRAG_ENTER));
    wire.answer_last(DROPEFFECT_COPY);
    f.shell.program_drag_step(&mut wire, program, 81_000);
    f.shell.pointer_up(over.0, over.1, Button::Left, true);
    for drop in f.shell.take_file_drops() {
        drop.deliver(&mut wire, program);
    }
    assert_eq!(wire.messages().last(), Some(&(7, 0x40, DRAG_DROP)));
    assert!(disk(&f, "My Documents/note.txt").exists(), "the program has it; the shell moved nothing");
    // A shell window over the program is no program.
    let mut wire = TestWire::default();
    f.shell.last_click = None;
    let from = row_of(&f.shell, "note.txt");
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(from.0, from.1 + 40);
    f.shell.program_drag_step(&mut wire, program, 90_000);
    assert!(wire.sent.is_empty(), "the folder window is in front");
    f.shell.pointer_up(from.0, from.1 + 40, Button::Left, false);
}

#[test]
fn a_drag_that_left_a_program_for_the_desktop_tells_it_dragleave() {
    use crate::win32::dragdrop::{DRAG_ENTER, DRAG_LEAVE};
    let mut f = fixture("drag-leave");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let from = row_of(&f.shell, "note.txt");
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let mut wire = TestWire::default();
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(rect.right + 20, rect.top + 40);
    f.shell.program_drag_step(&mut wire, Some((7, 0x40)), 0);
    // Let go on the desktop before the desktop's next step: moved there,
    // and the program hears DragLeave.
    let desktop = (rect.right + 20, rect.bottom - 10);
    f.shell.pointer_move(desktop.0, desktop.1);
    f.shell.pointer_up(desktop.0, desktop.1, Button::Left, false);
    for drop in f.shell.take_file_drops() {
        assert!(!drop.deliver(&mut wire, None));
    }
    assert_eq!(wire.messages(), [(7, 0x40, DRAG_ENTER), (7, 0x40, DRAG_LEAVE)]);
    assert!(disk(&f, "WINDOWS/Desktop/note.txt").exists());
}

/// #704: Esc while the shell drags files ends the drag as Explorer's
/// does: nothing dropped, the program it was over hears DragLeave, the
/// pointer is the usual one, and the release (wherever) does nothing.
#[test]
fn esc_cancels_the_shells_drag_of_files() {
    use crate::win32::dragdrop::{DRAG_ENTER, DRAG_LEAVE, DROPEFFECT_COPY};
    let mut f = fixture("drag-esc");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    // Not dragging: Esc is not the drag's.
    assert!(!f.shell.cancel_file_drag());
    // Over a program, which said copy: Esc, and it hears DragLeave.
    let from = row_of(&f.shell, "note.txt");
    let over = (rect.right + 20, rect.top + 40);
    let mut wire = TestWire::default();
    let program = Some((7, 0x40));
    f.shell.last_click = None;
    f.shell.pointer_move(from.0, from.1);
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(over.0, over.1);
    f.shell.program_drag_step(&mut wire, program, 1_000);
    wire.answer_last(DROPEFFECT_COPY);
    f.shell.program_drag_step(&mut wire, program, 2_000);
    assert_eq!(f.shell.drag_cursor(over.0, over.1, true), Some(Shape::DragCopy));
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.dragging_files());
    assert_eq!(f.shell.drag_cursor(over.0, over.1, true), None, "the usual pointer");
    for drop in f.shell.take_file_drops() {
        assert!(!drop.deliver(&mut wire, program), "nothing dropped");
    }
    assert_eq!(wire.messages(), [(7, 0x40, DRAG_ENTER), (7, 0x40, DRAG_LEAVE)]);
    // The pointer moves on with the button down: no drag again, the
    // program hears nothing more; let go over it: nothing either.
    f.shell.pointer_move(over.0 + 30, over.1 + 30);
    assert!(!f.shell.dragging_files());
    assert!(!f.shell.program_drag_step(&mut wire, program, 3_000));
    assert!(!f.shell.cancel_file_drag(), "once");
    f.shell.pointer_up(over.0 + 30, over.1 + 30, Button::Left, true);
    assert!(f.shell.take_file_drops().is_empty());
    assert_eq!(wire.sent.len(), 2);
    assert!(disk(&f, "My Documents/note.txt").exists());
    // Over the desktop: Esc (the desktop sends it whoever has the
    // keyboard), let go there: not moved.
    let desktop = (rect.right + 20, rect.bottom - 10);
    f.shell.last_click = None;
    let from = row_of(&f.shell, "note.txt");
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(desktop.0, desktop.1);
    assert_eq!(f.shell.drag_cursor(desktop.0, desktop.1, false), Some(Shape::DragMove));
    assert!(f.shell.cancel_file_drag());
    f.shell.pointer_up(desktop.0, desktop.1, Button::Left, false);
    assert!(disk(&f, "My Documents/note.txt").exists());
    assert!(!disk(&f, "WINDOWS/Desktop/note.txt").exists());
    // The next drag works as ever.
    f.shell.last_click = None;
    let from = row_of(&f.shell, "note.txt");
    drag_with(&mut f.shell, from, desktop, Mods::default());
    assert!(disk(&f, "WINDOWS/Desktop/note.txt").exists());
}

/// #705: Paste shortcut, in the folder window's Edit menu and the
/// background menus of the folder window and the desktop, makes
/// shortcuts to the files copied, named as a link drop names them;
/// greyed with no files on the clipboard or after Cut, as in Explorer.
#[test]
fn paste_shortcut_makes_shortcuts_to_copied_files() {
    use crate::win32::clipboard::{ClipFormat, CF_HDROP};
    let mut f = fixture("paste-shortcut");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    std::fs::create_dir_all(disk(&f, "Temp")).unwrap();
    std::fs::write(disk(&f, "Temp/a.txt"), b"a").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let item = |items: Vec<popup::Item>| items.into_iter().find(|i| i.label == "Paste &shortcut").map(|i| i.enabled);
    // Nothing on the clipboard: there, greyed.
    crate::shell::launcher::copy_text("hello");
    assert_eq!(item(f.shell.bar_items(1)), Some(false), "Edit menu");
    assert_eq!(item(f.shell.context_items(Place::Desktop)), Some(false));
    // Copy, then Paste shortcut from the desktop's menu.
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'c');
    assert_eq!(item(f.shell.bar_items(1)), Some(true));
    assert_eq!(item(f.shell.context_items(Place::Desktop)), Some(true));
    click(&mut f.shell, (900, 600));
    right_click(&mut f.shell, (900, 600));
    click_item(&mut f.shell, "Paste shortcut");
    assert_eq!(shortcut_at(&f, "WINDOWS/Desktop/note.txt - Shortcut.lnk"), ("C:\\My Documents\\note.txt".into(), "C:\\My Documents".into()));
    // Again: numbered; the clipboard keeps the files.
    f.shell.execute(Command::PasteShortcut, Place::Desktop);
    assert!(disk(&f, "WINDOWS/Desktop/note.txt - Shortcut (2).lnk").exists());
    // In the folder window (its Edit menu), beside the file.
    f.shell.execute(Command::PasteShortcut, Place::Explorer);
    assert_eq!(shortcut_at(&f, "My Documents/note.txt - Shortcut.lnk").0, "C:\\My Documents\\note.txt");
    assert!(disk(&f, "My Documents/note.txt").exists());
    // After Cut: greyed, and nothing made.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'x');
    assert_eq!(item(f.shell.bar_items(1)), Some(false));
    f.shell.execute(Command::PasteShortcut, Place::Desktop);
    assert!(!disk(&f, "WINDOWS/Desktop/note.txt - Shortcut (3).lnk").exists());
    // A program's files (CF_HDROP, no Preferred DropEffect): shortcuts.
    clipboard().replace_from_shell(vec![(ClipFormat::Standard(CF_HDROP), crate::win32::clipboard::dropfiles(&["C:\\Temp\\a.txt"], (0, 0), false))]);
    assert!(f.shell.can_paste_shortcut());
    f.shell.execute(Command::PasteShortcut, Place::Desktop);
    assert_eq!(shortcut_at(&f, "WINDOWS/Desktop/a.txt - Shortcut.lnk").0, "C:\\Temp\\a.txt");
    // Files no longer there: nothing to make shortcuts to.
    std::fs::remove_file(disk(&f, "Temp/a.txt")).unwrap();
    assert!(!f.shell.can_paste_shortcut());
    // What the clipboard's effect allows.
    let entries = |effect: u32| {
        let mut e = crate::win32::dragdrop::file_entries(&["C:\\x.txt"]);
        e.push((ClipFormat::Named(dragfiles::PREFERRED_DROP_EFFECT.into()), effect.to_le_bytes().to_vec()));
        e
    };
    assert_eq!(dragfiles::link_files_of(&entries(5)), Some(vec!["C:\\x.txt".to_string()]), "copy | link");
    assert_eq!(dragfiles::link_files_of(&entries(4)), Some(vec!["C:\\x.txt".to_string()]), "link");
    assert_eq!(dragfiles::link_files_of(&entries(2)), None, "move");
    assert_eq!(dragfiles::link_files_of(&[]), None);
}

/// Drag item `name` of the folder window onto its row `onto`, with Ctrl
/// held to copy.
fn drag_row(f: &mut Fixture, name: &str, onto: &str, copy: bool) {
    f.shell.last_click = None;
    let (from, to) = (row_of(&f.shell, name), row_of(&f.shell, onto));
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(from.0 + 10, from.1 + 10);
    f.shell.pointer_move(to.0, to.1);
    f.shell.set_modifiers(Mods { ctrl: copy, ..Mods::default() });
    f.shell.pointer_up(to.0, to.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
}

#[test]
fn a_file_in_the_way_asks_replace_or_skip_and_nothing_is_done_until_answered() {
    let mut f = fixture("conflict-one");
    std::fs::write(disk(&f, "My Documents/dropme.txt"), b"new").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    std::fs::write(disk(&f, "My Documents/Sub/dropme.txt"), b"old").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    // (Seen in a VM before #664: "Cannot move dropme.txt: a file with that
    // name already exists".)
    drag_row(&mut f, "dropme.txt", "Sub", false);
    assert_eq!(f.shell.dialog_title(), Some("Replace or Skip Files"));
    let lines = f.shell.dialog.as_ref().unwrap().lines.clone();
    assert_eq!(lines[0], "Moving 1 item from My Documents to Sub");
    assert_eq!(lines[1], "The destination already has a file named \"dropme.txt\"");
    let ask = f.shell.conflict_shown().unwrap();
    assert_eq!(ask.links(), ["&Replace the file in the destination", "&Skip this file", "&Compare info for both files"]);
    assert!(disk(&f, "My Documents/dropme.txt").exists(), "nothing moved yet");
    // Skip: both stay as they were.
    press(&mut f.shell, Key::Char('s'));
    assert_eq!(f.shell.dialog_title(), None);
    assert_eq!(std::fs::read(disk(&f, "My Documents/Sub/dropme.txt")).unwrap(), b"old");
    assert_eq!(std::fs::read(disk(&f, "My Documents/dropme.txt")).unwrap(), b"new");
    // Esc: cancelled, the same.
    drag_row(&mut f, "dropme.txt", "Sub", false);
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.dialog_title(), None);
    assert!(disk(&f, "My Documents/dropme.txt").exists());
    // Copied (Ctrl), then "Compare info": both kept, the copy numbered.
    drag_row(&mut f, "dropme.txt", "Sub", true);
    assert_eq!(f.shell.dialog.as_ref().unwrap().lines[0], "Copying 1 item from My Documents to Sub");
    let (links, _) = f.shell.conflict_rects().unwrap();
    click(&mut f.shell, center(links[2]));
    assert_eq!(f.shell.dialog_title(), Some("1 File Conflict"));
    assert!(f.shell.dialog.as_ref().unwrap().lines[0].starts_with("Which files do you want to keep?"));
    let ask = f.shell.conflict_shown().unwrap();
    assert_eq!(ask.facts.len(), 1);
    assert!(ask.facts[0].0.ends_with("1KB") && ask.facts[0].1.ends_with("1KB"), "{:?}", ask.facts);
    // Continue waits for a choice.
    assert!(!ask.can_continue());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("1 File Conflict"), "still asked");
    let (_, rows) = f.shell.conflict_rects().unwrap();
    let (_, new, old) = rows[0];
    click(&mut f.shell, center(new));
    click(&mut f.shell, center(old));
    assert!(f.shell.conflict_shown().unwrap().can_continue());
    let ok = f.shell.dialog_button_rect("Continue").unwrap();
    click(&mut f.shell, center(ok));
    assert_eq!(f.shell.dialog_title(), None);
    assert_eq!(std::fs::read(disk(&f, "My Documents/Sub/dropme.txt")).unwrap(), b"old");
    assert_eq!(std::fs::read(disk(&f, "My Documents/Sub/dropme (2).txt")).unwrap(), b"new");
    assert!(disk(&f, "My Documents/dropme.txt").exists(), "copied");
    // Moved, Replace: the one there replaced, the original gone.
    drag_row(&mut f, "dropme.txt", "Sub", false);
    let (links, _) = f.shell.conflict_rects().unwrap();
    click(&mut f.shell, center(links[0]));
    assert_eq!(std::fs::read(disk(&f, "My Documents/Sub/dropme.txt")).unwrap(), b"new");
    assert!(!disk(&f, "My Documents/dropme.txt").exists());
}

#[test]
fn several_files_in_the_way_are_asked_about_once_and_folders_merge() {
    let mut f = fixture("conflict-many");
    for (path, text) in [("Pics/a.png", "new a"), ("Pics/b.png", "new b"), ("Pics/c.png", "new c"), ("Pics/Deep/d.png", "new d")] {
        std::fs::create_dir_all(disk(&f, &format!("My Documents/{}", path.rsplit_once('/').unwrap().0))).unwrap();
        std::fs::write(disk(&f, &format!("My Documents/{path}")), text).unwrap();
    }
    std::fs::create_dir_all(disk(&f, "My Documents/Old/Pics/Deep")).unwrap();
    std::fs::write(disk(&f, "My Documents/Old/Pics/a.png"), "old a").unwrap();
    std::fs::write(disk(&f, "My Documents/Old/Pics/Deep/d.png"), "old d").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    // The folder onto one that has a folder of its name: merged (Windows
    // does not ask), its two files in the way asked about together.
    drag_row(&mut f, "Pics", "Old", false);
    assert_eq!(f.shell.dialog.as_ref().unwrap().lines[1], "The destination has 2 files with the same names");
    let ask = f.shell.conflict_shown().unwrap();
    assert_eq!(ask.links()[2], "&Let me decide for each file");
    // Let me decide (the folder's folders first: d, then a): keep the
    // new a, the old d.
    press(&mut f.shell, Key::Char('l'));
    assert_eq!(f.shell.dialog_title(), Some("2 File Conflicts"));
    let (_, rows) = f.shell.conflict_rects().unwrap();
    assert_eq!(rows.len(), 2);
    click(&mut f.shell, center(rows[1].1));
    click(&mut f.shell, center(rows[0].2));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), None);
    let root = disk(&f, "My Documents");
    let read = |p: &str| std::fs::read_to_string(root.join(p)).ok();
    assert_eq!(read("Old/Pics/a.png").as_deref(), Some("new a"));
    assert_eq!(read("Old/Pics/b.png").as_deref(), Some("new b"));
    assert_eq!(read("Old/Pics/c.png").as_deref(), Some("new c"));
    assert_eq!(read("Old/Pics/Deep/d.png").as_deref(), Some("old d"));
    // What was skipped stays where it was, in its folder; the emptied one
    // is gone.
    assert_eq!(read("Pics/Deep/d.png").as_deref(), Some("new d"));
    assert!(!disk(&f, "My Documents/Pics/a.png").exists());
    // The column headings tick every file.
    std::fs::write(disk(&f, "My Documents/Pics/a.png"), "newer a").unwrap();
    f.shell.refresh();
    drag_row(&mut f, "Pics", "Old", true);
    press(&mut f.shell, Key::Char('l'));
    let (left, top, right) = Shell::chooser_area(f.shell.dialog.as_ref().unwrap());
    let (all_new, _) = f.shell.conflict_shown().unwrap().heading_rects(left, top, right);
    click(&mut f.shell, center(all_new));
    assert!(f.shell.conflict_shown().unwrap().can_continue());
    press(&mut f.shell, Key::Enter);
    assert_eq!(read("Old/Pics/a.png").as_deref(), Some("newer a"));
    assert_eq!(read("Old/Pics/Deep/d.png").as_deref(), Some("new d"));
    assert_eq!(read("Pics/a.png").as_deref(), Some("newer a"), "copied");
}

#[test]
fn paste_into_another_folder_asks_too_and_into_its_own_makes_a_copy() {
    let mut f = fixture("conflict-paste");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"mine").unwrap();
    std::fs::write(disk(&f, "WINDOWS/Desktop/note.txt"), b"desk").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'c');
    ctrl(&mut f.shell, 'v');
    assert_eq!(std::fs::read(disk(&f, "My Documents/Copy of note.txt")).unwrap(), b"mine");
    // Onto the desktop, where one of that name is.
    click(&mut f.shell, (900, 600));
    ctrl(&mut f.shell, 'v');
    assert_eq!(f.shell.dialog_title(), Some("Replace or Skip Files"));
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/note.txt")).unwrap(), b"mine");
    // Cut and pasted over one there, replaced: the clipboard let go.
    std::fs::write(disk(&f, "My Documents/note.txt"), b"cut").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'x');
    click(&mut f.shell, (900, 600));
    ctrl(&mut f.shell, 'v');
    assert!(f.shell.can_paste(), "not yet: it is asked");
    press(&mut f.shell, Key::Enter);
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/note.txt")).unwrap(), b"cut");
    assert!(!f.shell.can_paste());
}

#[test]
fn a_drag_into_a_folder_only_an_administrator_may_change_offers_to_continue_as_one() {
    let mut f = fixture("drag-elevate");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let documents = f.shell.places.documents.clone();
    let volume = f.shell.volume.clone().unwrap();
    std::fs::write(volume.host_path(&join(&documents, "app.cfg")).unwrap(), b"cfg").unwrap();
    // (Seen in a VM before #664: a drag into C:\WINDOWS said "Access is
    // denied" with no way on.)
    f.shell.explore(parse_path("C:\\"));
    f.shell.focus_explorer();
    let source = vec![join(&documents, "app.cfg")];
    let windows = row_of(&f.shell, "WINDOWS");
    f.shell.file_drag = Some(dragfiles::FileDrag { from: windows, at: windows, moving: true, paths: source, defer: None, out: None, cancelled: false });
    f.shell.pointer_up(windows.0, windows.1, Button::Left, false);
    assert_eq!(f.shell.dialog_title(), Some("Destination Folder Access Denied"));
    let lines = f.shell.dialog.as_ref().unwrap().lines.join(" ");
    assert!(lines.contains("administrator permission to move to this folder"), "{lines}");
    assert!(f.shell.dialog_button_rect("Continue").is_some() && f.shell.dialog_button_rect("Cancel").is_some());
    // Cancel: nothing.
    press(&mut f.shell, Key::Escape);
    assert!(volume.exists(&join(&documents, "app.cfg")));
    // Continue: User Account Control, then moved with an administrator's
    // rights.
    let source = vec![join(&documents, "app.cfg")];
    f.shell.file_drag = Some(dragfiles::FileDrag { from: windows, at: windows, moving: true, paths: source, defer: None, out: None, cancelled: false });
    f.shell.pointer_up(windows.0, windows.1, Button::Left, false);
    let go = center(f.shell.dialog_button_rect("Continue").unwrap());
    click(&mut f.shell, go);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/app.cfg")).unwrap(), b"cfg");
    assert!(!volume.exists(&join(&documents, "app.cfg")));
    // A file in the way there: asked, and replaced with the same rights.
    std::fs::write(volume.host_path(&join(&documents, "app.cfg")).unwrap(), b"cfg 2").unwrap();
    let source = vec![join(&documents, "app.cfg")];
    f.shell.file_drag = Some(dragfiles::FileDrag { from: windows, at: windows, moving: true, paths: source, defer: None, out: None, cancelled: false });
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.pointer_up(windows.0, windows.1, Button::Left, false);
    f.shell.set_modifiers(Mods::default());
    press(&mut f.shell, Key::Char('c'));
    press(&mut f.shell, Key::Char('y'));
    assert_eq!(f.shell.dialog_title(), Some("Replace or Skip Files"));
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(f.shell.dialog_title(), None, "{:?}", f.shell.dialog.as_ref().map(|d| d.lines.clone()));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/app.cfg")).unwrap(), b"cfg 2");
    end_accounts();
}

/// A program's drop of `entries` on the desktop (copy).
fn program_drop(id: u64, entries: Vec<(crate::win32::clipboard::ClipFormat, Vec<u8>)>) -> crate::win32::dragdrop::ShellDrop {
    crate::win32::dragdrop::ShellDrop { id, at: (900, 600), keys: 0, effect: crate::win32::dragdrop::DROPEFFECT_COPY, entries }
}

#[test]
fn pictures_and_text_dragged_from_a_program_are_saved_as_files() {
    use crate::win32::clipboard::{ClipFormat, CF_DIB, CF_TEXT, CF_UNICODETEXT};
    use crate::win32::dragdrop::{file_group_descriptor, take_shell_done, Virtual, FILE_CONTENTS, FILE_DESCRIPTOR_W};
    let mut f = fixture("drop-saved");
    // Firefox's picture (and a folder of a mail's attachments) as files
    // that are not on a disk: written there, the folders made.
    let files = vec![
        Virtual { name: "logo.png".into(), dir: false, size: Some(4), written: Some(0x01DB_6000_0000_0000) },
        Virtual { name: "Mail".into(), dir: true, size: None, written: None },
        Virtual { name: "Mail\\a?b.txt".into(), dir: false, size: None, written: None },
    ];
    let entries = vec![
        (ClipFormat::Named(FILE_DESCRIPTOR_W.into()), file_group_descriptor(&files)),
        (ClipFormat::Named(FILE_CONTENTS.into()), b"\x89PNG".to_vec()),
        (ClipFormat::Named(FILE_CONTENTS.into()), Vec::new()),
        (ClipFormat::Named(FILE_CONTENTS.into()), b"attached".to_vec()),
    ];
    assert!(f.shell.drop_from_program(&program_drop(11, entries.clone())));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/logo.png")).unwrap(), b"\x89PNG");
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/Mail/a_b.txt")).unwrap(), b"attached", "a name cleaned of what a file name cannot have");
    assert!(take_shell_done(11), "the source may let go");
    // Again: in the way. Asked, and the source waits until it is answered.
    assert!(f.shell.drop_from_program(&program_drop(12, entries)));
    assert_eq!(f.shell.dialog.as_ref().unwrap().lines[1], "The destination has 2 files with the same names");
    assert!(!take_shell_done(12));
    let ask = f.shell.conflict_shown().unwrap();
    assert!(ask.facts[0].0.ends_with("   1KB"), "its date and size: {:?}", ask.facts);
    press(&mut f.shell, Key::Escape);
    assert!(take_shell_done(12), "cancelled: let go");
    // Text (Firefox's selection): a text file named after its first words,
    // its lines CR LF.
    let unicode = |t: &str| t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let text = vec![(ClipFormat::Named("HTML Format".into()), b"Version:0.9".to_vec()), (ClipFormat::Standard(CF_UNICODETEXT), unicode("The Beast continued its studies with renewed Focus\nline 2"))];
    assert!(f.shell.drop_from_program(&program_drop(13, text.clone())));
    let scrap = "WINDOWS/Desktop/Text Scrap 'The Beast continued its studies...'.txt";
    assert_eq!(std::fs::read(disk(&f, scrap)).unwrap(), b"The Beast continued its studies with renewed Focus\r\nline 2");
    // Dropped again: a scrap of its own, not a question.
    assert!(f.shell.drop_from_program(&program_drop(14, text)));
    assert!(disk(&f, "WINDOWS/Desktop/Text Scrap 'The Beast continued its studies...' (2).txt").exists());
    assert_eq!(f.shell.dialog_title(), None);
    // Text the code page has not: UTF-16 with its byte order mark.
    assert!(f.shell.drop_from_program(&program_drop(15, vec![(ClipFormat::Standard(CF_UNICODETEXT), unicode("日本"))])));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/Text Scrap '日本'.txt")).unwrap(), [0xFF, 0xFE, 0xE5, 0x65, 0x2C, 0x67]);
    // A picture alone (a DIB): a PNG file.
    let mut dib = vec![0u8; 40];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes());
    dib[4..8].copy_from_slice(&2i32.to_le_bytes());
    dib[8..12].copy_from_slice(&1i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1u16.to_le_bytes());
    dib[14..16].copy_from_slice(&32u16.to_le_bytes());
    dib.extend_from_slice(&[0, 0, 255, 0, 255, 0, 0, 0]);
    assert!(f.shell.drop_from_program(&program_drop(16, vec![(ClipFormat::Standard(CF_DIB), dib)])));
    let png = std::fs::read(disk(&f, "WINDOWS/Desktop/Picture.png")).unwrap();
    let picture = crate::win32::png::decode(&png).expect("a PNG");
    assert_eq!((picture.width, picture.height), (2, 1));
    // A move the source asks for of what is not on a disk: nothing (it
    // would delete what it gave).
    let only_move = crate::win32::dragdrop::ShellDrop { effect: crate::win32::dragdrop::DROPEFFECT_MOVE, ..program_drop(17, vec![(ClipFormat::Standard(CF_TEXT), b"x\0".to_vec())]) };
    assert!(!f.shell.drop_from_program(&only_move));
    assert!(take_shell_done(17));
}

#[test]
fn a_scrap_is_named_after_its_first_words_and_saved_as_notepad_reads_it() {
    assert_eq!(dragfiles::scrap_name("\n  hello world  \nmore"), "Text Scrap 'hello world'");
    assert_eq!(dragfiles::scrap_name("a/b:c*d?e\"f<g>h|i\\j"), "Text Scrap 'a b c d e f g h i j'");
    assert_eq!(dragfiles::scrap_name("   "), "Text Scrap");
    assert_eq!(dragfiles::text_file("a\nb\r\nc"), b"a\r\nb\r\nc");
    assert_eq!(dragfiles::text_file("caf\u{e9}"), b"caf\xe9");
}

#[test]
fn a_windows_polish_title_shows_in_its_taskbar_button() {
    // #686: the taskbar drew a title through the ANSI code page.
    let mut f = fixture("polish-task");
    let label = "\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt";
    let mut surface = Surface::new(1024, 700, 24);
    // (A program's window, not the one in use: the shell has the keyboard.)
    let tasks = [Task { label: label.into(), active: true, flashing: false, program: "NOTEPAD.EXE".into(), window: (0, 0), minimized: false, ..Default::default() }];
    // (#1797: the buttons have no captions; the title is in the tip over
    // its button.)
    let rect = f.shell.dock_button_rects(&tasks).into_iter().find(|(k, _)| k == "NOTEPAD.EXE").unwrap().1;
    f.shell.pointer_move(rect.left + 2, rect.top + 2);
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(&mut surface, layer, &tasks);
    }
    let (tip, (x, y)) = f.shell.dock_tip(&tasks).unwrap();
    assert_eq!(tip, format!("NOTEPAD - {label}"));
    assert!(shows_as_unicode(&surface, x, y, &tip, theme::text()));
}

#[test]
fn a_files_polish_name_shows_in_the_folder_window() {
    // #686: "Żółw ąę.txt" was "?ó?w ??.txt" in the folder window.
    let mut f = fixture("polish-file");
    let name = "\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt";
    std::fs::write(f.root.join("C").join(name), b"hi").unwrap();
    f.shell.explore(Vec::new());
    let mut surface = Surface::new(1024, 700, 24);
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(&mut surface, layer, &[]);
    }
    let e = f.shell.explorer.as_ref().unwrap();
    let index = e.entries.iter().position(|entry| entry.name == name).expect("the file is listed by its name");
    assert!(index >= e.scroll, "listed on the first page");
    let rows = f.shell.rows_rect(e);
    let top = rows.top + (index - e.scroll) as i32 * ROW_HEIGHT;
    assert!(shows_as_unicode(&surface, rows.left + 23, top + 2, name, theme::text()));
}

#[test]
fn a_polish_file_name_shows_in_the_file_conflict_dialog() {
    // #686 with #664: the compare view drew file names through the ANSI
    // code page.
    let mut f = fixture("polish-conflict");
    let name = "\u{17B}\u{F3}\u{142}w.txt";
    std::fs::write(disk(&f, &format!("My Documents/{name}")), b"new").unwrap();
    std::fs::create_dir_all(disk(&f, "My Documents/Sub")).unwrap();
    std::fs::write(disk(&f, &format!("My Documents/Sub/{name}")), b"old").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    drag_row(&mut f, name, "Sub", true);
    assert_eq!(f.shell.dialog.as_ref().unwrap().lines[1], format!("The destination already has a file named \"{name}\""));
    let (links, _) = f.shell.conflict_rects().unwrap();
    click(&mut f.shell, center(links[2]));
    assert_eq!(f.shell.dialog_title(), Some("1 File Conflict"));
    let mut surface = Surface::new(1024, 700, 24);
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(&mut surface, layer, &[]);
    }
    let (_, rows) = f.shell.conflict_rects().unwrap();
    let (_, new, old) = rows[0];
    for rect in [new, old] {
        assert!(shows_as_unicode_in(&surface, rect.left + 28, rect.top + 5, name, theme::text(), true), "{rect:?}");
    }
}

#[test]
fn typing_a_letter_in_the_folder_window_finds_names_without_case_or_accents() {
    // #690: the type-ahead compared with ASCII case only, so "z" never
    // reached "Żółw" and "e" never "ÉCOLE".
    let mut f = fixture("polish-typeahead");
    std::fs::create_dir_all(disk(&f, "My Documents/Search")).unwrap();
    for name in ["\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt", "Stra\u{DF}e.txt", "\u{C9}COLE.doc", "notes.txt"] {
        std::fs::write(disk(&f, &format!("My Documents/Search/{name}")), b"hi").unwrap();
    }
    f.shell.explore(parse_path("\\My Documents\\Search"));
    let notes = row_at(&f.shell, "notes.txt");
    click(&mut f.shell, notes);
    let selected = |f: &Fixture| f.shell.selected_path(Place::Explorer).and_then(|p| p.last().cloned());
    press(&mut f.shell, Key::Char('z'));
    assert_eq!(selected(&f).as_deref(), Some("\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt"));
    press(&mut f.shell, Key::Char('e'));
    assert_eq!(selected(&f).as_deref(), Some("\u{C9}COLE.doc"));
    press(&mut f.shell, Key::Char('S'));
    assert_eq!(selected(&f).as_deref(), Some("Stra\u{DF}e.txt"));
    // A letter no name starts with leaves the selection.
    press(&mut f.shell, Key::Char('q'));
    assert_eq!(selected(&f).as_deref(), Some("Stra\u{DF}e.txt"));
    // A typed Polish letter (a Polish keyboard) finds its name too.
    press(&mut f.shell, Key::Char('\u{17C}'));
    assert_eq!(selected(&f).as_deref(), Some("\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt"));
}

#[test]
fn the_indicator_shows_the_layout_a_program_kept_when_it_refused_a_switch() {
    // #692: the user picks Polish; the desktop types in it for the
    // program at once (publishes Polish) and asks; the program's window
    // refuses (it had US English). It publishes US back, the desktop
    // reports what the keys type now, and the indicator says ENG.
    use crate::win32::kbdlayout::{HKL_US, POLISH};
    use layouts::Prefs;
    let mut f = fixture("layouts-refused");
    f.shell.set_layout_prefs(Prefs { layouts: vec![HKL_US, POLISH.hkl()], ..Prefs::default() });
    assert!(logo(&mut f.shell, ' ', false));
    f.shell.logo_released();
    assert_eq!(f.shell.take_layout_switch().map(|s| s.hkl), Some(POLISH.hkl()));
    assert_eq!(layouts::indicator_text(&f.shell.layouts.prefs.layouts, f.shell.keyboard_layout()), "POL");
    let program = crate::win32::ApiContext::default();
    program.shared.borrow_mut().gui.keyboard_layout = HKL_US;
    program.shared.borrow().gui.shown.set_layout(POLISH.hkl());
    crate::win32::kbdapi::request_answered(&program);
    let typing = program.shared.borrow().gui.shown.layout();
    assert!(f.shell.set_layout_shown(typing));
    assert_eq!(layouts::indicator_text(&f.shell.layouts.prefs.layouts, f.shell.keyboard_layout()), "ENG");
}

#[test]
fn the_keyboard_layout_indicator_switches_by_click_keys_and_chords_and_opens_its_settings() {
    use crate::win32::kbdlayout::{GERMAN, HKL_US, POLISH};
    use layouts::{ChordKey, Prefs, Scope, Switch};
    let mut f = fixture("layouts");
    // One layout: no indicator, and Win+Space does nothing.
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Layout).is_none());
    assert!(!logo(&mut f.shell, ' ', false));
    assert_eq!(f.shell.take_layout_switch(), None);
    // Two: "ENG" left of the clock, its tip naming it.
    f.shell.set_layout_prefs(Prefs { layouts: vec![HKL_US, POLISH.hkl()], ..Prefs::default() });
    assert_eq!(Prefs::load(&f.shell.user_key()).layouts, vec![HKL_US, POLISH.hkl()], "kept");
    let icon = f.shell.tray_icon_rect_of(tray::TrayIcon::Layout).expect("the indicator");
    assert_eq!(icon.right, f.shell.tray_icon_rect_of(tray::TrayIcon::Clock).unwrap().left);
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Layout), "English (United States), US keyboard\nWin+Space to switch");
    // A click opens its panel; a click on Polish switches, and it closes.
    click(&mut f.shell, center(icon));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Keyboard);
    let polish = center(quick_item(&f.shell, quick::Id::Layout(POLISH.hkl())));
    click(&mut f.shell, polish);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.take_layout_switch(), Some(Switch { hkl: POLISH.hkl(), back: false, scope: Scope::Everywhere }));
    assert_eq!(f.shell.keyboard_layout(), POLISH.hkl());
    // Win+Space: the next, with its list while the logo key is held.
    assert!(logo(&mut f.shell, ' ', false));
    assert_eq!(f.shell.keyboard_layout(), HKL_US);
    assert_eq!(f.shell.spoken().as_deref(), Some("English (United States), US keyboard, 1 of 2"));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let list = layouts::switcher_rect(2, (1024, 700), TASKBAR_HEIGHT, f.shell.panel_scale());
    let row = layouts::switcher_row(list, 0, f.shell.panel_scale());
    assert_eq!(surface.get(row.right - 4, row.top + row.height() / 2), Some(theme::selection()), "the one on, marked");
    assert!(f.shell.logo_released());
    assert!(!f.shell.logo_released());
    assert_eq!(f.shell.take_layout_switch().map(|s| s.hkl), Some(HKL_US));
    // Left Alt+Shift: on their release.
    f.shell.layout_chord(ChordKey::Alt, true);
    f.shell.layout_chord(ChordKey::Shift, true);
    assert!(f.shell.layout_chord(ChordKey::Shift, false));
    f.shell.layout_chord(ChordKey::Alt, false);
    assert_eq!(f.shell.keyboard_layout(), POLISH.hkl());
    // A program with its own layout: the indicator shows it.
    assert!(f.shell.set_layout_shown(GERMAN.hkl()));
    assert_eq!(layouts::indicator_text(&f.shell.layouts.prefs.layouts, f.shell.keyboard_layout()), "DEU");
    // Win+B, End, Left: the indicator (before the clock and the bell);
    // Enter opens its panel on the layout that is on.
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::End);
    press(&mut f.shell, Key::Left);
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Layout));
    assert_eq!(f.shell.spoken().as_deref(), Some("German (Germany), German keyboard, Win+Space to switch, notification area icon"));
    // Per window: the switch is for what has the keyboard.
    press(&mut f.shell, Key::Escape);
    f.shell.set_layout_prefs(Prefs { layouts: vec![HKL_US, POLISH.hkl()], per_window: true, ..Prefs::default() });
    f.shell.take_layout_switch();
    logo(&mut f.shell, ' ', false);
    assert_eq!(f.shell.take_layout_switch().map(|s| s.scope), Some(Scope::Keyboard));
    f.shell.logo_released();
    // Its right button: Settings → Keyboard.
    let icon = center(f.shell.tray_icon_rect_of(tray::TrayIcon::Layout).unwrap());
    right_click(&mut f.shell, icon);
    assert_eq!(f.shell.settings.as_ref().map(|w| w.section), Some(settings::Section::Keyboard));
    assert!(f.shell.settings.as_ref().unwrap().keyboard.is_some(), "its page");
}

#[test]
fn the_keyboard_page_in_settings_adds_a_layout_and_the_indicator_follows() {
    use crate::win32::kbdlayout::{GERMAN, HKL_US};
    let mut f = fixture("layout-page");
    f.shell.open_settings(settings::Section::Keyboard);
    let part = |f: &Fixture, part: keyboard_page::Part| f.shell.settings.as_ref().unwrap().keyboard.as_ref().unwrap().items().into_iter().find(|i| i.id == part).map(|i| i.rect);
    // < UK >, then US-International, then German (#693).
    for _ in 0..2 {
        let next = part(&f, keyboard_page::Part::Next).unwrap();
        click(&mut f.shell, center(next));
    }
    let add = part(&f, keyboard_page::Part::Add(GERMAN.hkl())).unwrap();
    click(&mut f.shell, center(add));
    assert_eq!(f.shell.layouts.prefs.layouts, vec![HKL_US, GERMAN.hkl()]);
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Layout).is_some(), "two now: the indicator");
    assert_eq!(layouts::Prefs::load(&f.shell.user_key()).layouts, vec![HKL_US, GERMAN.hkl()]);
    // ms-settings:keyboard opens it.
    assert_eq!(settings::section_of_page("keyboard"), (Some(settings::Section::Keyboard), false));
}

#[test]
fn the_log_on_screen_has_the_last_users_layouts_and_switches_them() {
    // #505: logged off, the log-on screen keeps the layouts the last user
    // had, on the one they last had, beside Shut down (not over it); a
    // click on it or Win+Space switches, so a password typed in Polish
    // can be.
    use crate::win32::kbdlayout::{GERMAN, HKL_US, POLISH};
    let mut f = fixture("login-layouts");
    with_accounts(&mut f);
    assert!(f.shell.login_layout_rect().is_none(), "one layout: none");
    create_first(&mut f, "ann", "pw1");
    f.shell.set_layout_prefs(layouts::Prefs { layouts: vec![HKL_US, POLISH.hkl(), GERMAN.hkl()], ..layouts::Prefs::default() });
    f.shell.cycle_layout(false);
    assert_eq!(f.shell.take_layout_switch().map(|s| s.hkl), Some(POLISH.hkl()));
    f.shell.log_off();
    f.shell.take_session_end();
    assert!(f.shell.login_shown());
    let rect = f.shell.login_layout_rect().expect("the indicator");
    let shut_down = f.shell.login.as_ref().unwrap().layout(f.shell.screen).shut_down;
    assert!(rect.right <= shut_down.left && rect.top == shut_down.top, "{rect:?} beside {shut_down:?}");
    assert_eq!(f.shell.keyboard_layout(), POLISH.hkl(), "the one the user had");
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.keyboard_layout(), GERMAN.hkl());
    assert!(logo(&mut f.shell, ' ', false));
    assert_eq!(f.shell.keyboard_layout(), HKL_US);
    assert!(f.shell.login_shown(), "still there");
    end_accounts();
}
