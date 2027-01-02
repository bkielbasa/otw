//! The Menu button, the taskbar, desktop icons and folder windows, and the
//! file operations behind them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[test]
fn start_menu_programs_launch_shortcuts_by_mouse() {
    let mut f = fixture("start-mouse");
    let start = f.shell.start_rect();
    click(&mut f.shell, center(start));
    assert!(f.shell.menu_open());
    // (#1797: every program, the Accessories folder's too, under "All
    // programs".)
    click_item(&mut f.shell, "All programs");
    // The Accessories folder's both shortcuts, without extensions.
    assert!(f.shell.grid_labels().iter().any(|l| l == "Paint"));
    click_item(&mut f.shell, "Notepad");
    assert!(!f.shell.menu_open());
    // Asked for, not yet started: the desktop counts it as started, so
    // the menu's closing gives the foreground back to nobody (#698).
    assert!(f.shell.launch_pending());
    let launch = f.shell.take_launch().expect("Notepad launches");
    assert!(!f.shell.launch_pending());
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(launch.arguments, "");
    // Clicking Start again toggles the menu.
    click(&mut f.shell, center(start));
    click(&mut f.shell, center(start));
    assert!(!f.shell.menu_open());
}

#[test]
fn start_menu_works_from_the_keyboard() {
    let mut f = fixture("start-keys");
    f.shell.key(
        Key::Escape,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    assert!(f.shell.menu_open());
    // Keys walk the Menu (#1797): Tab to "All programs", Enter; Down to
    // the first program that is a file, Enter starts it.
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    for _ in 0..40 {
        if f.shell.grid_hot_label().as_deref() == Some("Notepad") {
            break;
        }
        press(&mut f.shell, Key::Down);
    }
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().is_some());
    press(&mut f.shell, Key::Logo);
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.menu_open());
}

#[test]
fn typing_in_the_menu_searches_and_enter_starts_the_best_match() {
    let mut f = fixture("search");
    press(&mut f.shell, Key::Logo);
    assert_eq!(f.shell.search_text(), Some(""));
    // Typing searches at once; the best match is highlighted.
    type_text(&mut f.shell, "pain");
    assert_eq!(f.shell.search_text(), Some("pain"));
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Paint"));
    assert!(!f.shell.grid_labels().iter().any(|l| l == "Task Manager"), "matches, not the tiles");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.menu_open());
    assert_eq!(
        f.shell.take_launch().unwrap().path,
        "\\WINDOWS\\MSPAINT.EXE"
    );

    // Backspace edits the search; with nothing left the usual items return.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "no");
    assert_eq!(f.shell.grid_hot_label().as_deref(), Some("Notepad"));
    press(&mut f.shell, Key::Backspace);
    press(&mut f.shell, Key::Backspace);
    assert_eq!(f.shell.search_text(), Some(""));
    assert!(f.shell.menu_item_rect("All programs").is_some());
    press(&mut f.shell, Key::Backspace);
    assert!(f.shell.menu_open());

    // Arrows move between matches; Escape closes the menu.
    type_text(&mut f.shell, "zzzz-nothing");
    assert!(f.shell.menu_item_rect("No programs found").is_some());
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.take_launch().is_none());
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.menu_open());

    // The shell's own commands are found too.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "explorer");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
}

#[test]
fn search_finds_programs_anywhere_on_the_drive_once() {
    let mut f = fixture("search-drive");
    std::fs::create_dir_all(disk(&f, "Tools/Deep")).unwrap();
    std::fs::write(disk(&f, "Tools/Deep/Zapper.exe"), b"MZ").unwrap();
    std::fs::write(disk(&f, "Tools/zapper-notes.txt"), b"x").unwrap();
    f.shell.refresh();
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "zap");
    let labels = f.shell.grid_labels();
    // Only programs, not other files.
    assert_eq!(labels, vec!["Zapper".to_string()]);
    press(&mut f.shell, Key::Enter);
    assert_eq!(
        f.shell.take_launch().unwrap().path,
        "\\Tools\\Deep\\Zapper.exe"
    );
    // Notepad has a shortcut and a file in WINDOWS: it is listed once.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "notepad");
    let labels = f.shell.grid_labels();
    assert_eq!(labels.iter().filter(|l| l.eq_ignore_ascii_case("notepad")).count(), 1, "{labels:?}");
    // Down moves to the next match, Up back.
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "a");
    let first = f.shell.grid_hot_label();
    press(&mut f.shell, Key::Down);
    let second = f.shell.grid_hot_label();
    assert_ne!(first, second);
    press(&mut f.shell, Key::Up);
    assert_eq!(f.shell.grid_hot_label(), first);
}

#[test]
fn only_the_front_window_in_use_is_marked_on_the_taskbar() {
    let mut f = fixture("task-marks");
    f.shell.focus_program();
    let task = |label: &str| Task {
        label: label.into(),
        active: true,
        flashing: false,
        program: String::new(),
        window: (0, 0), minimized: false,
        ..Default::default()
    };
    let tasks = [task("Back"), task("Front")];
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    // (#1797: windows of no known program, a square button each after
    // the pinned ones; the mark under the icon.)
    let rects: Vec<Rect> = f.shell.dock_button_rects(&tasks).into_iter().skip(2).map(|(_, r)| r).collect();
    // (#1816: a pill 3 high, 2 above the button's bottom: its middle row.)
    let mark = |r: Rect| surface.get(r.left + r.width() / 2, r.bottom - 4);
    assert_ne!(mark(rects[0]), Some(theme::accent()));
    assert_eq!(mark(rects[1]), Some(theme::accent()));
}

#[test]
fn the_menu_button_and_clock_share_the_taskbar() {
    let f = fixture("taskbar");
    let start = f.shell.start_rect();
    let tray = f.shell.tray_rect();
    let clock = f.shell.clock_rect();
    let tasks: Vec<Rect> = f.shell.dock_buttons().into_iter().map(|(_, r)| r).collect();
    assert!(start.bottom <= 700 && start.top >= 700 - TASKBAR_HEIGHT);
    assert!(tasks[0].left > start.right);
    assert!(tasks[1].right <= tray.left);
    assert!(clock.right <= 1024 && clock.left >= tray.left);
    let format = f.shell.clock_format();
    assert_eq!((format.time(9, 5), format.taskbar_date(5, 27, 10, 2026)), ("09:05".to_string(), "Fri 27 Nov".to_string()));
    assert_eq!(format.long_date(5, 27, 10, 2026), "Friday, 27 November 2026");
}

#[test]
fn the_taskbar_clock_follows_the_zone_and_the_users_format() {
    use crate::win32::clock::{self, format::ClockFormat, zone};
    let f = fixture("taskbar-clock");
    // The clock shows local time: Tokyo is 9 hours ahead of UTC.
    zone::save(&zone::find("Tokyo Standard Time").unwrap());
    let utc = clock::SystemTime::of_us(clock::now_us());
    let hour = clock::local_now().hour as i32;
    assert_eq!(hour, (utc.hour as i32 + 9) % 24);
    // A 12-hour clock is wider, and the tray makes room for it (in the
    // 48-high taskbar the time is over the date, #1816: room for the
    // wider of the two).
    let narrow = f.shell.clock_rect().width();
    ClockFormat { twelve_hour: true, ..ClockFormat::default() }.save("HKEY_USERS\\.DEFAULT");
    assert!(f.shell.clock_format().twelve_hour);
    let time = crate::shell::glyphs::width_sized("88:88 PM", true, 13);
    assert!(f.shell.clock_rect().width() >= narrow && f.shell.clock_rect().width() >= time + 16);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    zone::save(&zone::utc());
}

/// #932: the shell took the second click of a double click by the
/// machine's clock, and a test thread kept off the CPU for half a second
/// between its two clicks (48 test threads on a loaded host) had clicked
/// twice: the folder window did not open, a tray icon heard a second
/// press. A test's time is its own: it stands still until the test says
/// that time passes.
#[test]
fn a_double_click_is_two_clicks_within_the_tests_own_half_second() {
    let mut f = fixture("double-click-time");
    let at = center(f.shell.icon_hit(0));
    // However long the host takes between the two.
    let started = super::super::now();
    click(&mut f.shell, at);
    std::thread::sleep(Duration::from_millis(3));
    assert_eq!(super::super::now(), started, "the test's time stands still");
    click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    f.shell.explorer = None;
    assert_eq!(f.shell.explorer_path(), None);
    // A millisecond short of the double-click time is still one.
    click(&mut f.shell, at);
    super::super::test_time::pass(DOUBLE_CLICK - Duration::from_millis(1));
    assert_eq!(super::super::now(), started + DOUBLE_CLICK - Duration::from_millis(1));
    click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    f.shell.explorer = None;
    // The whole of it later: two clicks, and the folder stays shut.
    click(&mut f.shell, at);
    super::super::test_time::pass(DOUBLE_CLICK);
    click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path(), None);
}

#[test]
fn my_computer_opens_explorer_and_folders_navigate() {
    let mut f = fixture("explore");
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    // Type-ahead selects "My Documents"; Enter opens it, Backspace goes up.
    press(&mut f.shell, Key::Char('m'));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents"));
    press(&mut f.shell, Key::Backspace);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    // Double-clicking a row opens it.
    let e = f.shell.explorer.as_ref().unwrap();
    let windows_row = e
        .entries
        .iter()
        .position(|entry| entry.name == "WINDOWS")
        .unwrap();
    let rows = f.shell.rows_rect(e);
    let at = (
        rows.left + 40,
        rows.top + windows_row as i32 * ROW_HEIGHT + 8,
    );
    double_click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    // Alt+F4 closes the folder window.
    f.shell.key(
        Key::F4,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert!(f.shell.explorer_path().is_none());
}

#[test]
fn file_menu_creates_and_renames_a_folder() {
    let mut f = fixture("new-folder");
    f.shell.explore(parse_path(setup::DOCUMENTS));
    let file = f.shell.bar_rects()[0];
    click(&mut f.shell, center(file));
    hover_item(&mut f.shell, "New");
    click_item(&mut f.shell, "Folder");
    assert!(disk(&f, "My Documents/New Folder").is_dir());
    // The new folder is in rename mode with its name selected.
    type_text(&mut f.shell, "Projects");
    press(&mut f.shell, Key::Enter);
    assert!(disk(&f, "My Documents/Projects").is_dir());
    assert!(!disk(&f, "My Documents/New Folder").exists());
    // Alt+F, W, F through the keyboard creates the next one.
    f.shell.key(
        Key::Char('f'),
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    press(&mut f.shell, Key::Char('w'));
    press(&mut f.shell, Key::Char('f'));
    press(&mut f.shell, Key::Escape);
    assert!(disk(&f, "My Documents/New Folder").is_dir());
}

#[test]
fn desktop_context_menu_creates_a_text_document_that_opens_in_notepad() {
    let mut f = fixture("new-text");
    right_click(&mut f.shell, (600, 400));
    hover_item(&mut f.shell, "New");
    click_item(&mut f.shell, "Text Document");
    press(&mut f.shell, Key::Enter);
    assert!(disk(&f, "WINDOWS/Desktop/New Text Document.txt").is_file());
    let index = f
        .shell
        .icons
        .iter()
        .position(|icon| icon.label == "New Text Document.txt")
        .expect("desktop icon");
    let at = center(f.shell.icon_hit(index));
    double_click(&mut f.shell, at);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert_eq!(
        launch.arguments,
        "C:\\WINDOWS\\Desktop\\New Text Document.txt"
    );
}

#[test]
fn delete_asks_then_moves_to_the_recycle_bin_and_ctrl_z_puts_it_back() {
    let mut f = fixture("delete");
    std::fs::write(disk(&f, "My Documents/old.txt"), b"hello").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.dialog_title(), Some("Delete File"));
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("move 'old.txt' to the Recycle Bin")));
    press(&mut f.shell, Key::Char('n'));
    assert!(disk(&f, "My Documents/old.txt").exists());
    press(&mut f.shell, Key::Delete);
    press(&mut f.shell, Key::Enter);
    assert!(!disk(&f, "My Documents/old.txt").exists());
    // In the user's bin, as Windows keeps it: $R with the file, $I with
    // where it was.
    let items = f.shell.bin_items();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].original, "C:\\My Documents\\old.txt");
    assert_eq!((items[0].name(), items[0].size), ("old.txt", 5));
    let bin = f.root.join("C").join("$Recycle.Bin").join("S-1-5-21-0-0-0-500");
    assert_eq!(std::fs::read(bin.join(format!("$R{}", items[0].key))).unwrap(), b"hello");
    assert!(bin.join(format!("$I{}", items[0].key)).exists());
    // The bin is not shown at the root of drive C:.
    f.shell.explore(Vec::new());
    assert!(!f.shell.explorer.as_ref().unwrap().entries.iter().any(|e| e.name.eq_ignore_ascii_case("$Recycle.Bin")));
    // Ctrl+Z puts it back, selected.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
    assert_eq!(std::fs::read(disk(&f, "My Documents/old.txt")).unwrap(), b"hello");
    assert!(f.shell.bin_items().is_empty());
    let explorer = f.shell.explorer.as_ref().unwrap();
    assert_eq!(explorer.selected.map(|i| explorer.entries[i].name.clone()).as_deref(), Some("old.txt"));
    // Ctrl+Z again: nothing more to put back.
    assert!(!f.shell.key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() }));
}

#[test]
fn shift_delete_deletes_for_good() {
    let mut f = fixture("delete-forever");
    std::fs::write(disk(&f, "My Documents/old.txt"), b"x").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    f.shell.key(Key::Delete, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Confirm File Delete"));
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("permanently delete 'old.txt'")));
    press(&mut f.shell, Key::Enter);
    assert!(!disk(&f, "My Documents/old.txt").exists());
    assert!(f.shell.bin_items().is_empty());
}

#[test]
fn several_items_go_to_the_bin_together_and_come_back_together() {
    let mut f = fixture("delete-several");
    std::fs::create_dir_all(disk(&f, "My Documents/Photos")).unwrap();
    std::fs::write(disk(&f, "My Documents/Photos/cat.bmp"), vec![0u8; 3000]).unwrap();
    std::fs::write(disk(&f, "My Documents/a.txt"), b"a").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    f.shell.execute(Command::SelectAll, Place::Explorer);
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.dialog_title(), Some("Delete Multiple Items"));
    press(&mut f.shell, Key::Enter);
    assert!(!disk(&f, "My Documents/Photos").exists() && !disk(&f, "My Documents/a.txt").exists());
    let items = f.shell.bin_items();
    assert_eq!(items.len(), 2);
    let photos = items.iter().find(|i| i.name() == "Photos").unwrap();
    assert!(photos.dir && photos.size == 3000, "a folder's size is all it holds");
    // A file of the same name made since: the restored one is "(2)".
    std::fs::write(disk(&f, "My Documents/a.txt"), b"new").unwrap();
    f.shell.key(Key::Char('z'), Mods { ctrl: true, ..Mods::default() });
    assert_eq!(std::fs::read(disk(&f, "My Documents/Photos/cat.bmp")).unwrap().len(), 3000);
    assert_eq!(std::fs::read(disk(&f, "My Documents/a (2).txt")).unwrap(), b"a");
    assert_eq!(std::fs::read(disk(&f, "My Documents/a.txt")).unwrap(), b"new");
}

#[test]
fn copy_paste_and_cut_paste_files() {
    let mut f = fixture("clipboard");
    std::fs::write(disk(&f, "My Documents/note.txt"), b"hi").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    ctrl(&mut f.shell, 'c');
    ctrl(&mut f.shell, 'v');
    assert_eq!(
        std::fs::read(disk(&f, "My Documents/Copy of note.txt")).unwrap(),
        b"hi"
    );
    // Cut the original and paste it on the desktop.
    f.shell.select_name(Place::Explorer, "note.txt");
    ctrl(&mut f.shell, 'x');
    click(&mut f.shell, (700, 500));
    ctrl(&mut f.shell, 'v');
    assert!(disk(&f, "WINDOWS/Desktop/note.txt").exists());
    assert!(!disk(&f, "My Documents/note.txt").exists());
}

#[test]
fn rename_rejects_invalid_and_duplicate_names() {
    let mut f = fixture("rename");
    std::fs::write(disk(&f, "My Documents/a.txt"), b"").unwrap();
    std::fs::write(disk(&f, "My Documents/b.txt"), b"").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    press(&mut f.shell, Key::F2);
    type_text(&mut f.shell, "b.txt");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Error Renaming File"));
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::F2);
    press(&mut f.shell, Key::End);
    for _ in 0..4 {
        press(&mut f.shell, Key::Backspace);
    }
    type_text(&mut f.shell, "?.txt");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog_title().is_some());
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::F2);
    type_text(&mut f.shell, "Letter.txt");
    press(&mut f.shell, Key::Escape);
    assert!(disk(&f, "My Documents/a.txt").exists());
}

#[test]
fn properties_names_ini_and_inf_files_as_windows_does() {
    let mut f = fixture("ini-inf-types");
    std::fs::write(disk(&f, "My Documents/win.ini"), b"[windows]\r\n").unwrap();
    std::fs::write(disk(&f, "My Documents/setup.inf"), b"[Version]\r\n").unwrap();
    f.shell.explore(parse_path(setup::DOCUMENTS));
    for (file, want) in [("win.ini", "Type: Configuration settings"), ("setup.inf", "Type: Setup Information")] {
        f.shell.select_name(Place::Explorer, file);
        f.shell.execute(Command::Properties, Place::Explorer);
        let lines = &f.shell.dialog.as_ref().expect("Properties dialog").lines;
        assert!(lines.iter().any(|line| line == want), "{file}: {lines:?}");
        press(&mut f.shell, Key::Escape);
    }
}
