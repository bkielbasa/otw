//! Compressed (zipped) folders.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

// ── Compressed (zipped) folders ─────────────────────────────────────────

/// The names in a ZIP file on the test drive.
fn zip_names(f: &Fixture, path: &str) -> Vec<String> {
    let mut file = std::fs::File::open(disk(f, path)).unwrap();
    crate::archive::zip::Archive::read(&mut file).unwrap().entries.into_iter().map(|e| e.name).collect()
}

/// A folder with a subfolder and a file in My Documents.
fn make_tree(f: &Fixture) {
    std::fs::create_dir_all(disk(f, "My Documents/Tree/sub")).unwrap();
    std::fs::write(disk(f, "My Documents/Tree/readme.txt"), b"read me ".repeat(100)).unwrap();
    std::fs::write(disk(f, "My Documents/Tree/sub/data.bin"), [7u8; 5000]).unwrap();
    std::fs::write(disk(f, "My Documents/note.txt"), b"a note").unwrap();
}

#[test]
fn compress_to_zip_file_from_the_context_menu_names_it_after_the_item() {
    let mut f = fixture("zip-compress");
    make_tree(&f);
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let tree = row_at(&f.shell, "Tree");
    click(&mut f.shell, tree);
    right_click(&mut f.shell, tree);
    click_item(&mut f.shell, "Compress to ZIP file");
    // Folders first in each folder, as Explorer lists them.
    assert_eq!(zip_names(&f, "My Documents/Tree.zip"), ["Tree/", "Tree/sub/", "Tree/sub/data.bin", "Tree/readme.txt"]);
    // The new ZIP file is selected; doing it again takes the next name.
    assert_eq!(f.shell.selected_path(Place::Explorer), Some(parse_path("\\My Documents\\Tree.zip")));
    f.shell.select_name(Place::Explorer, "Tree");
    f.shell.execute(Command::CompressZip, Place::Explorer);
    assert!(disk(&f, "My Documents/Tree (2).zip").is_file());
    // A file's ZIP file is named without the file's extension.
    f.shell.select_name(Place::Explorer, "note.txt");
    f.shell.execute(Command::CompressZip, Place::Explorer);
    assert_eq!(zip_names(&f, "My Documents/note.zip"), ["note.txt"]);
}

#[test]
fn several_items_selected_with_ctrl_go_into_archive_zip() {
    let mut f = fixture("zip-many");
    make_tree(&f);
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let (tree, note) = (row_at(&f.shell, "Tree"), row_at(&f.shell, "note.txt"));
    click(&mut f.shell, tree);
    ctrl_click(&mut f.shell, note);
    assert_eq!(f.shell.selected_paths(Place::Explorer).len(), 2);
    right_click(&mut f.shell, note);
    click_item(&mut f.shell, "Compress to ZIP file");
    let names = zip_names(&f, "My Documents/Archive.zip");
    assert!(names.contains(&"Tree/sub/data.bin".to_string()) && names.contains(&"note.txt".to_string()), "{names:?}");
    // Ctrl+A selects everything; a plain click one again.
    ctrl(&mut f.shell, 'a');
    let count = f.shell.explorer.as_ref().unwrap().entries.len();
    assert_eq!(f.shell.selected_indices(Place::Explorer).len(), count);
    let note = row_at(&f.shell, "note.txt");
    click(&mut f.shell, note);
    assert_eq!(f.shell.selected_indices(Place::Explorer).len(), 1);
}

#[test]
fn extract_all_asks_for_a_folder_named_after_the_zip_and_opens_it() {
    let mut f = fixture("zip-extract-all");
    make_tree(&f);
    f.shell.compress(vec![parse_path("\\My Documents\\Tree")]);
    std::fs::remove_dir_all(disk(&f, "My Documents/Tree")).unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let zip = row_at(&f.shell, "Tree.zip");
    click(&mut f.shell, zip);
    right_click(&mut f.shell, zip);
    click_item(&mut f.shell, "Extract All...");
    assert_eq!(f.shell.dialog_title(), Some("Extract Compressed (Zipped) Folders"));
    let DialogKind::Extract { edit, .. } = &f.shell.dialog.as_ref().unwrap().kind else { panic!("the extract dialog") };
    assert_eq!(edit.text, "C:\\My Documents\\Tree");
    press(&mut f.shell, Key::Enter);
    assert_eq!(std::fs::read(disk(&f, "My Documents/Tree/Tree/sub/data.bin")).unwrap(), [7u8; 5000]);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents\\Tree"));
}

#[test]
fn extract_here_asks_before_replacing_files() {
    let mut f = fixture("zip-replace");
    make_tree(&f);
    f.shell.compress(vec![parse_path("\\My Documents\\Tree")]);
    std::fs::write(disk(&f, "My Documents/Tree/readme.txt"), b"mine").unwrap();
    std::fs::write(disk(&f, "My Documents/Tree/sub/data.bin"), b"mine too").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "Tree.zip");
    f.shell.execute(Command::ExtractHere(parse_path("\\My Documents\\Tree.zip")), Place::Explorer);
    assert_eq!(f.shell.dialog_title(), Some("Confirm File Replace"));
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("data.bin")));
    // Its four buttons fit in it.
    let dialog = f.shell.dialog.as_ref().unwrap();
    for (_, rect) in Shell::dialog_buttons(dialog) {
        assert!(rect.left >= dialog.rect.left && rect.right <= dialog.rect.right, "{rect:?} in {:?}", dialog.rect);
    }
    let skip = f.shell.dialog_button_rect("Skip").unwrap();
    click(&mut f.shell, center(skip));
    assert_eq!(f.shell.dialog_title(), Some("Confirm File Replace"));
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("readme.txt")));
    let replace = f.shell.dialog_button_rect("Replace").unwrap();
    click(&mut f.shell, center(replace));
    finish_jobs(&mut f.shell);
    assert!(f.shell.job.is_none());
    assert_eq!(std::fs::read(disk(&f, "My Documents/Tree/sub/data.bin")).unwrap(), b"mine too");
    assert_eq!(std::fs::read(disk(&f, "My Documents/Tree/readme.txt")).unwrap(), b"read me ".repeat(100));
    std::fs::write(disk(&f, "My Documents/Tree/readme.txt"), b"mine").unwrap();
    // Replace all, then nothing more is asked.
    f.shell.execute(Command::ExtractHere(parse_path("\\My Documents\\Tree.zip")), Place::Explorer);
    let all = f.shell.dialog_button_rect("Replace all").unwrap();
    click(&mut f.shell, center(all));
    assert!(f.shell.dialog.is_none());
    assert_eq!(std::fs::read(disk(&f, "My Documents/Tree/readme.txt")).unwrap(), b"read me ".repeat(100));
}

#[test]
fn a_zip_file_opens_as_a_read_only_folder_to_copy_from() {
    let mut f = fixture("zip-browse");
    make_tree(&f);
    f.shell.compress(vec![parse_path("\\My Documents\\Tree")]);
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let zip = row_at(&f.shell, "Tree.zip");
    double_click(&mut f.shell, zip);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents\\Tree.zip"));
    let tree = row_at(&f.shell, "Tree");
    double_click(&mut f.shell, tree);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents\\Tree.zip\\Tree"));
    let names: Vec<String> = f.shell.explorer.as_ref().unwrap().entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["sub", "readme.txt"]);
    // Nothing changes inside it.
    f.shell.select_name(Place::Explorer, "readme.txt");
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.dialog.is_none());
    f.shell.execute(Command::NewFolder, Place::Explorer);
    assert_eq!(f.shell.explorer.as_ref().unwrap().entries.len(), 2);
    let items = f.shell.context_items(Place::Explorer);
    assert!(items.iter().all(|i| !i.label.contains("Delete") && !i.label.contains("Rena")));
    // Copy out of it, paste on the desktop.
    let sub = row_at(&f.shell, "sub");
    ctrl_click(&mut f.shell, sub);
    ctrl(&mut f.shell, 'c');
    click(&mut f.shell, (700, 500));
    ctrl(&mut f.shell, 'v');
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/readme.txt")).unwrap(), b"read me ".repeat(100));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/sub/data.bin")).unwrap(), [7u8; 5000]);
    // Up leaves the ZIP file, its row selected.
    let window = f.shell.explorer.as_ref().unwrap().rect;
    click(&mut f.shell, (window.left + 100, window.bottom - 30));
    press(&mut f.shell, Key::Backspace);
    press(&mut f.shell, Key::Backspace);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents"));
    assert_eq!(f.shell.selected_path(Place::Explorer), Some(parse_path("\\My Documents\\Tree.zip")));
}

#[test]
fn files_drag_out_of_a_zip_file_onto_the_desktop() {
    let mut f = fixture("zip-drag");
    make_tree(&f);
    f.shell.compress(vec![parse_path("\\My Documents\\Tree")]);
    f.shell.explore_zip(parse_path("\\My Documents\\Tree.zip"), vec!["Tree".into()]);
    let (x, y) = row_at(&f.shell, "readme.txt");
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    f.shell.pointer_move(x + 30, y);
    f.shell.pointer_move(900, 600);
    f.shell.pointer_up(900, 600, Button::Left, false);
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/Desktop/readme.txt")).unwrap(), b"read me ".repeat(100));
}

#[test]
fn a_file_opened_inside_a_zip_file_is_extracted_to_temp_first() {
    let mut f = fixture("zip-open");
    make_tree(&f);
    f.shell.compress(vec![parse_path("\\My Documents\\note.txt")]);
    f.shell.explore_zip(parse_path("\\My Documents\\note.zip"), Vec::new());
    let note = row_at(&f.shell, "note.txt");
    double_click(&mut f.shell, note);
    let launch = f.shell.take_launch().expect("Notepad opens it");
    assert_eq!(launch.arguments, "C:\\WINDOWS\\TEMP\\Compressed\\note\\note.txt");
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/TEMP/Compressed/note/note.txt")).unwrap(), b"a note");
    // Again: replaced without asking.
    f.shell.focus_desktop();
    double_click(&mut f.shell, note);
    assert!(f.shell.dialog.is_none());
}

#[test]
fn large_jobs_show_progress_and_cancel_leaves_nothing() {
    let mut f = fixture("zip-progress");
    let mut x = 1u32;
    let noise: Vec<u8> = (0..2_000_000)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect();
    std::fs::write(disk(&f, "My Documents/big.bin"), &noise).unwrap();
    f.shell.job_first_slice = Duration::ZERO;
    f.shell.job_slice = Duration::ZERO;
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.select_name(Place::Explorer, "big.bin");
    f.shell.execute(Command::CompressZip, Place::Explorer);
    assert!(f.shell.job_shown());
    assert_eq!(f.shell.job_text(), Some(("Compressing...".to_string(), "big.bin".to_string())));
    f.shell.tick();
    // The window is modal; Cancel removes the unfinished ZIP file.
    let cancel = f.shell.job_cancel_rect().unwrap();
    click(&mut f.shell, center(cancel));
    assert!(!f.shell.job_shown());
    assert!(!disk(&f, "My Documents/big.zip").exists());
    // Done to the end, then extracted with Escape part way: no partial file.
    f.shell.select_name(Place::Explorer, "big.bin");
    f.shell.execute(Command::CompressZip, Place::Explorer);
    finish_jobs(&mut f.shell);
    assert!(disk(&f, "My Documents/big.zip").is_file());
    std::fs::create_dir(disk(&f, "Out")).unwrap();
    f.shell.extract(ExtractRequest { zip: parse_path("\\My Documents\\big.zip"), pick: None, dest: parse_path("\\Out"), after: After::Refresh });
    f.shell.tick();
    assert!(f.shell.job_shown());
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.job_shown());
    assert_eq!(std::fs::read_dir(disk(&f, "Out")).unwrap().count(), 0);
}

#[test]
fn unsafe_names_in_a_zip_file_are_not_extracted() {
    let mut f = fixture("zip-slip");
    let file = std::fs::File::create(disk(&f, "My Documents/evil.zip")).unwrap();
    let mut writer = crate::archive::zip::ZipWriter::new(file, 6);
    for name in ["../../WINDOWS/evil.txt", "good.txt"] {
        writer.start_file(name, 0, 3).unwrap();
        writer.write_data(b"bad").unwrap();
        while !writer.finish_file().unwrap() {
            writer.write_data(b"bad").unwrap();
        }
    }
    writer.finish().unwrap();
    f.shell.execute(Command::ExtractHere(parse_path("\\My Documents\\evil.zip")), Place::Desktop);
    assert!(disk(&f, "My Documents/good.txt").is_file());
    assert!(!disk(&f, "WINDOWS/evil.txt").exists());
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("not safe")));
}

#[test]
fn a_damaged_zip_file_says_so() {
    let mut f = fixture("zip-bad");
    std::fs::write(disk(&f, "My Documents/bad.zip"), b"this is not a zip file at all").unwrap();
    f.shell.open_path(parse_path("\\My Documents\\bad.zip"), 0);
    assert_eq!(f.shell.dialog_title(), Some("Compressed (zipped) Folders"));
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("invalid")));
}

#[test]
fn extracting_into_a_system_folder_takes_an_administrator() {
    let mut f = fixture("zip-uac");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let documents = f.shell.places.documents.clone();
    let volume = f.shell.volume.clone().unwrap();
    std::fs::write(volume.host_path(&join(&documents, "note.txt")).unwrap(), b"note").unwrap();
    f.shell.compress(vec![join(&documents, "note.txt")]);
    let zip = join(&documents, "note.zip");
    assert!(volume.exists(&zip), "compressed in the user's own folder without asking");
    f.shell.extract(ExtractRequest { zip, pick: None, dest: parse_path("C:\\WINDOWS"), after: After::Refresh });
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("administrator permission")));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert_eq!(std::fs::read(disk(&f, "WINDOWS/note.txt")).unwrap(), b"note");
    end_accounts();
}

/// The folder window open on C:\, and the Settings window over it: the
/// folder window up and to the left of it, its caption clear of it, the
/// right of Settings' caption clear of the folder window.
fn folder_and_settings(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    f.shell.open_settings(settings::Section::About);
    let window = f.shell.settings().expect("Settings is open").rect;
    let explorer = f.shell.explorer.as_mut().unwrap();
    explorer.rect = Rect::new(window.left - 150, window.top - 40, window.right - 150, window.bottom - 40);
    f
}

#[test]
fn clicking_the_folder_windows_title_bar_puts_it_in_front_of_settings_with_the_keys() {
    let mut f = folder_and_settings("focus-folder");
    let both = center(f.shell.settings().unwrap().rect);
    assert_eq!(f.shell.shell_window_at(both.0, both.1, false), Some(ShellWindow::Settings), "Settings was opened last");
    let caption = Shell::caption_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, (caption.left + 60, caption.top + 5));
    assert!(f.shell.foreground_explorer());
    assert_eq!(f.shell.shell_window_at(both.0, both.1, false), Some(ShellWindow::Explorer), "the folder window is in front");
    // Keys go to it, not to Settings: type-ahead and Enter open a folder.
    press(&mut f.shell, Key::Char('w'));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    // Painted so: the folder window over the programs, Settings under them.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let settings = f.shell.settings().unwrap().rect;
    let (x, y) = (settings.right - 10, settings.bottom - 10);
    assert_eq!(surface.get(x, y), Some(0), "nothing of Settings in front, outside the folder window");
}

#[test]
fn clicking_the_settings_title_bar_brings_it_back_in_front() {
    let mut f = folder_and_settings("focus-settings");
    let caption = Shell::caption_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, (caption.left + 60, caption.top + 5));
    assert!(f.shell.foreground_explorer());
    let window = f.shell.settings().unwrap().rect;
    // Its caption, right of the folder window (left of its close button).
    click(&mut f.shell, (window.right - 100, window.top + 8));
    assert!(!f.shell.foreground_explorer());
    let both = center(window);
    assert_eq!(f.shell.shell_window_at(both.0, both.1, false), Some(ShellWindow::Settings));
    assert!(f.shell.wants_keyboard());
    // Keys go to Settings now: the folder window's type-ahead is left alone.
    let before = f.shell.explorer_path();
    press(&mut f.shell, Key::Char('w'));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.explorer_path(), before);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    assert_eq!(surface.get(window.left + 10, window.top + 5), Some(theme::caption(true)), "Settings in front, active");
}

#[test]
fn settings_goes_behind_a_program_in_use() {
    let mut f = fixture("focus-program");
    f.shell.open_settings(settings::Section::About);
    let window = f.shell.settings().unwrap().rect;
    let inside = center(window);
    // A program's window is clicked: the program has the keyboard, and
    // its window is in front of Settings where they overlap.
    assert_eq!(f.shell.pointer_down(5, 5, Button::Left, true, &[]), PointerOutcome::Unhandled);
    f.shell.pointer_up(5, 5, Button::Left, true);
    assert!(!f.shell.wants_keyboard());
    assert_eq!(f.shell.shell_window_at(inside.0, inside.1, true), None);
    assert_eq!(f.shell.pointer_down(inside.0, inside.1, Button::Left, true, &[]), PointerOutcome::Unhandled, "the click is the program's");
    f.shell.pointer_up(inside.0, inside.1, Button::Left, true);
    assert_eq!(f.shell.cursor(inside.0, inside.1, true), None, "the program's own pointer");
    // Where no program window is, Settings is still there to click.
    assert_eq!(f.shell.shell_window_at(inside.0, inside.1, false), Some(ShellWindow::Settings));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    assert_eq!(surface.get(window.left + 10, window.top + 5), Some(0), "not over the programs");
    // Clicking its title bar brings it back, with the keys.
    assert_eq!(f.shell.pointer_down(window.right - 100, window.top + 8, Button::Left, false, &[]), PointerOutcome::Handled);
    f.shell.pointer_up(window.right - 100, window.top + 8, Button::Left, false);
    assert!(f.shell.wants_keyboard());
}

#[test]
fn closing_settings_gives_the_keys_back_to_the_folder_window() {
    let mut f = folder_and_settings("focus-close");
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.settings().is_none());
    assert!(f.shell.foreground_explorer());
}
