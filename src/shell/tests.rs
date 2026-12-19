//! Shell behaviour driven through pointer and key input, on a temporary
//! drive C: set up like a fresh install.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

struct Fixture {
    shell: Shell,
    root: std::path::PathBuf,
    /// The test's own mixer: the speaker and the volume slider painted
    /// from it (#1055).
    _mixer: crate::audio::mixer::OwnMixer,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture(tag: &str) -> Fixture {
    // The taskbar has a clock: the test's own stands still, so that two
    // paints of the shell show the same minute (#909).
    crate::win32::clock::stop();
    // The master volume too: the tray's speaker and the quick settings'
    // slider are painted from it, and a sound test elsewhere in the run
    // muting the system's mixer between two paints changed the frame
    // (#909, #1055). Before the shell starts: it sets the kept volume.
    let mixer = crate::audio::mixer::own_for_test();
    let root = crate::win32::crt::TestDir::new(&format!("shell-{tag}")).kept();
    let source = root.join("source");
    std::fs::create_dir_all(&source).unwrap();
    // The genuine programs when present (for their icons); the shell only
    // needs the files to exist otherwise.
    for name in ["NOTEPAD.EXE", "MSPAINT.EXE"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("binaries/win95")
            .join(name);
        let bytes = std::fs::read(path).unwrap_or_else(|_| b"MZ".to_vec());
        std::fs::write(source.join(name), bytes).unwrap();
    }
    let volume = Volume::Host(root.join("C"));
    setup::install(&volume, Some(&source)).unwrap();
    // The registry (the user's background) on the test's own drive C:.
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.join("C")));
    let mut shell = Shell::new(Some(volume), Vec::new());
    shell.set_screen(1024, 700);
    Fixture { shell, root, _mixer: mixer }
}

/// Where two paints of the shell differ, for an assert's message: the
/// box around the differing pixels, how many, a few of them (x, y, one
/// colour, the other) and which of the shell's parts they fall in (the
/// tray's icons, the open quick settings, the taskbar), so a frame that
/// changed between paints names what changed it (#1055).
fn frame_difference(shell: &Shell, a: &Surface, b: &Surface) -> String {
    if (a.width, a.height) != (b.width, b.height) {
        return format!("sizes {}x{} and {}x{}", a.width, a.height, b.width, b.height);
    }
    let differ: Vec<(i32, i32)> = (0..a.height)
        .flat_map(|y| (0..a.width).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get(x, y) != b.get(x, y))
        .collect();
    let Some(&(x0, y0)) = differ.first() else { return "the same".to_owned() };
    let (mut left, mut top, mut right, mut bottom) = (x0, y0, x0, y0);
    for &(x, y) in &differ {
        (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x), bottom.max(y));
    }
    let samples: Vec<String> = differ.iter().step_by((differ.len() / 4).max(1)).take(4).map(|&(x, y)| format!("({x},{y}) {:06x} vs {:06x}", a.get(x, y).unwrap_or_default(), b.get(x, y).unwrap_or_default())).collect();
    let mut parts: Vec<(String, Rect)> = shell.tray_icons().into_iter().map(|(icon, rect)| (format!("{icon:?}"), rect)).collect();
    if let Some(quick) = shell.quick.as_ref() {
        parts.extend(quick.items().into_iter().map(|item| (format!("quick {:?}", item.id), item.rect)));
        parts.push(("the quick settings".to_owned(), quick.rect));
    }
    parts.push(("the taskbar".to_owned(), Rect::new(0, shell.screen.1 - TASKBAR_HEIGHT, shell.screen.0, shell.screen.1)));
    let within: Vec<&str> = parts.iter().filter(|(_, r)| differ.iter().any(|&(x, y)| r.contains(x, y))).map(|(name, _)| name.as_str()).collect();
    format!("{} pixels differ in ({left},{top})-({right},{bottom}), e.g. {}; in {}", differ.len(), samples.join(", "), if within.is_empty() { "none of the shell's named parts".to_owned() } else { within.join(", ") })
}

fn center(rect: Rect) -> (i32, i32) {
    (rect.left + rect.width() / 2, rect.top + rect.height() / 2)
}

fn click(shell: &mut Shell, (x, y): (i32, i32)) {
    shell.pointer_move(x, y);
    shell.pointer_down(x, y, Button::Left, false, &[]);
    shell.pointer_up(x, y, Button::Left, false);
}

fn right_click(shell: &mut Shell, (x, y): (i32, i32)) {
    shell.pointer_down(x, y, Button::Right, false, &[]);
    shell.pointer_up(x, y, Button::Right, false);
}

fn hover_item(shell: &mut Shell, label: &str) {
    let rect = shell
        .menu_item_rect(label)
        .unwrap_or_else(|| panic!("menu item {label} is open"));
    let (x, y) = center(rect);
    shell.pointer_move(x, y);
}

fn click_item(shell: &mut Shell, label: &str) {
    let rect = shell
        .menu_item_rect(label)
        .unwrap_or_else(|| panic!("menu item {label} is open"));
    click(shell, center(rect));
}

fn press(shell: &mut Shell, key: Key) {
    shell.key(key, Mods::default());
}

fn ctrl(shell: &mut Shell, ch: char) {
    shell.key(
        Key::Char(ch),
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
}

fn type_text(shell: &mut Shell, text: &str) {
    for ch in text.chars() {
        press(shell, Key::Char(ch));
    }
}

fn disk(fixture: &Fixture, path: &str) -> std::path::PathBuf {
    fixture.root.join("C").join(path)
}

fn double_click(shell: &mut Shell, at: (i32, i32)) {
    click(shell, at);
    click(shell, at);
}

#[test]
fn start_menu_programs_launch_shortcuts_by_mouse() {
    let mut f = fixture("start-mouse");
    let start = f.shell.start_rect();
    click(&mut f.shell, center(start));
    assert!(f.shell.menu_open());
    hover_item(&mut f.shell, "Programs");
    hover_item(&mut f.shell, "Accessories");
    // The Accessories folder lists both shortcuts, without extensions.
    assert!(f.shell.menu_item_rect("Paint").is_some());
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
    // Arrows walk the menu: Down to Programs, Right into it, then
    // Accessories and its first shortcut.
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Right);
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
    let menu = &f.shell.menu.as_ref().unwrap().menu;
    assert_eq!(menu.hot_label(), Some("Paint"));
    assert!(!menu.labels().contains(&"&Programs"));
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.menu_open());
    assert_eq!(
        f.shell.take_launch().unwrap().path,
        "\\WINDOWS\\MSPAINT.EXE"
    );

    // Backspace edits the search; with nothing left the usual items return.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "no");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Notepad"));
    press(&mut f.shell, Key::Backspace);
    press(&mut f.shell, Key::Backspace);
    assert_eq!(f.shell.search_text(), Some(""));
    assert!(f.shell.menu_item_rect("Programs").is_some());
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
    let labels: Vec<String> = f
        .shell
        .menu
        .as_ref()
        .unwrap()
        .menu
        .labels()
        .iter()
        .map(|l| l.to_string())
        .collect();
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
    let menu = &f.shell.menu.as_ref().unwrap().menu;
    assert_eq!(
        menu.labels().iter().filter(|l| l.eq_ignore_ascii_case("notepad")).count(),
        1,
        "{:?}",
        menu.labels()
    );
    // Down moves to the next match, Up back.
    press(&mut f.shell, Key::Escape);
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "a");
    let first = f.shell.menu.as_ref().unwrap().menu.hot_label().map(String::from);
    press(&mut f.shell, Key::Down);
    let second = f.shell.menu.as_ref().unwrap().menu.hot_label().map(String::from);
    assert_ne!(first, second);
    press(&mut f.shell, Key::Up);
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label().map(String::from), first);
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
    let rects = f.shell.task_rects(2);
    let mark = |r: Rect| surface.get(r.left + r.width() / 2, r.bottom - 1);
    assert_ne!(mark(rects[0]), Some(theme::accent()));
    assert_eq!(mark(rects[1]), Some(theme::accent()));
}

#[test]
fn the_menu_button_and_clock_share_the_taskbar() {
    let f = fixture("taskbar");
    let start = f.shell.start_rect();
    let tray = f.shell.tray_rect();
    let clock = f.shell.clock_rect();
    let tasks = f.shell.task_rects(3);
    assert!(start.bottom <= 700 && start.top >= 700 - TASKBAR_HEIGHT);
    assert!(tasks[0].left > start.right);
    assert!(tasks[2].right <= tray.left);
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
    // A 12-hour clock is wider, and the tray makes room for it.
    let narrow = f.shell.clock_rect().width();
    ClockFormat { twelve_hour: true, ..ClockFormat::default() }.save("HKEY_USERS\\.DEFAULT");
    assert!(f.shell.clock_format().twelve_hour);
    assert!(f.shell.clock_rect().width() > narrow);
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
    let started = super::now();
    click(&mut f.shell, at);
    std::thread::sleep(Duration::from_millis(3));
    assert_eq!(super::now(), started, "the test's time stands still");
    click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    f.shell.explorer = None;
    assert_eq!(f.shell.explorer_path(), None);
    // A millisecond short of the double-click time is still one.
    click(&mut f.shell, at);
    super::test_time::pass(DOUBLE_CLICK - Duration::from_millis(1));
    assert_eq!(super::now(), started + DOUBLE_CLICK - Duration::from_millis(1));
    click(&mut f.shell, at);
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    f.shell.explorer = None;
    // The whole of it later: two clicks, and the folder stays shut.
    click(&mut f.shell, at);
    super::test_time::pass(DOUBLE_CLICK);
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
fn run_dialog_starts_programs_with_arguments() {
    let mut f = fixture("run");
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "run");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    type_text(&mut f.shell, "notepad C:\\README.TXT");
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(
        (launch.path.as_str(), launch.arguments.as_str()),
        ("\\WINDOWS\\NOTEPAD.EXE", "C:\\README.TXT")
    );
}

#[test]
fn run_dialog_opens_a_url_in_the_default_browser() {
    let mut f = fixture("run-url");
    let run = |f: &mut Fixture, text: &str| {
        f.shell.key(Key::Logo, Mods::default());
        type_text(&mut f.shell, "run");
        press(&mut f.shell, Key::Enter);
        type_text(&mut f.shell, text);
        press(&mut f.shell, Key::Enter);
    };
    // Nothing opens https yet: the user is told, nothing starts.
    run(&mut f, "https://example.com/");
    assert!(f.shell.take_launch().is_none());
    assert_eq!(f.shell.dialog_title(), Some("https://example.com/"));
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("no program associated")));
    press(&mut f.shell, Key::Enter);
    // Firefox registered and chosen as the default browser (its signed
    // UserChoice names its FirefoxURL class): the URL opens in Firefox.
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Firefox", "C:\\ff\\firefox.exe");
    let class = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-308046B0AF4A39CB\\shell\\open\\command";
    crate::win32::registry::set_string(class, "", b"\"C:\\ff\\firefox.exe\" -osint -url \"%1\"");
    let hkcu = f.shell.user_hkcu();
    let choice = format!("{hkcu}\\Software\\Microsoft\\Windows\\Shell\\Associations\\UrlAssociations\\https\\UserChoice");
    crate::win32::registry::set_string(&choice, "ProgId", b"FirefoxURL-308046B0AF4A39CB");
    run(&mut f, "https://example.com/");
    let launch = f.shell.take_launch().expect("Firefox starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\ff\\firefox.exe", "-osint -url \"https://example.com/\""));
}

/// Firefox as its silent install registers it (#593): RegisteredApplications,
/// its Capabilities' URLAssociations and its FirefoxURL class, but no
/// UserChoice and no `https` class.
fn firefox_registered(f: &Fixture) {
    use crate::win32::registry;
    let program = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
    std::fs::create_dir_all(disk(f, "Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(disk(f, "Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    let client = "Firefox-308046B0AF4A39CB";
    let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", b"Firefox");
    for scheme in ["http", "https"] {
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), scheme, b"FirefoxURL-308046B0AF4A39CB");
    }
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\FirefoxURL-308046B0AF4A39CB\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
}

#[test]
fn a_url_no_browser_is_chosen_for_asks_which_registered_one_opens_it() {
    // #593: after Firefox's silent install, Run `https://example.com/`
    // said there was no program associated with it.
    let mut f = fixture("url-chooser");
    let run = |f: &mut Fixture, text: &str| {
        f.shell.key(Key::Logo, Mods::default());
        type_text(&mut f.shell, "run");
        press(&mut f.shell, Key::Enter);
        type_text(&mut f.shell, text);
        press(&mut f.shell, Key::Enter);
    };
    firefox_registered(&f);
    let hkcu = f.shell.user_hkcu();
    run(&mut f, "https://example.com/");
    assert!(f.shell.take_launch().is_none(), "asked first");
    assert_eq!(f.shell.dialog_title(), Some("Open with"));
    let chooser = f.shell.url_chooser().expect("How do you want to open this?");
    assert_eq!(chooser.choices.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["Firefox"]);
    assert!(f.shell.dialog.as_ref().unwrap().lines[0].contains("How do you want to open this?"));
    // Painted: its rows and box inside the dialog.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let (rows, tick) = f.shell.url_chooser_rects().unwrap();
    let frame = f.shell.dialog.as_ref().unwrap().rect;
    let ok = f.shell.dialog_button_rect("OK").unwrap();
    assert!(rows.iter().chain([&tick]).all(|r| frame.contains(r.left, r.top) && r.bottom <= ok.top), "{rows:?} {tick:?} in {frame:?}");
    // The box clicked off and on again; Escape: nothing opens.
    click(&mut f.shell, center(tick));
    assert!(!f.shell.url_chooser().unwrap().always);
    click(&mut f.shell, center(tick));
    assert!(f.shell.url_chooser().unwrap().always);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog.is_none() && f.shell.take_launch().is_none());
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https"), None);
    // Firefox, always: it opens the link, and is https's default.
    run(&mut f, "https://example.com/");
    let firefox = center(f.shell.url_chooser_rects().unwrap().0[0]);
    click(&mut f.shell, firefox);
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().expect("Firefox starts");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Mozilla Firefox\\firefox.exe", "-osint -url \"https://example.com/\""));
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https").as_deref(), Some("FirefoxURL-308046B0AF4A39CB"));
    assert!(crate::win32::userchoice::signed(&hkcu, "https"));
    // The next link opens without a question.
    run(&mut f, "https://example.org/");
    assert!(f.shell.dialog.is_none());
    assert_eq!(f.shell.take_launch().map(|l| l.arguments), Some("-osint -url \"https://example.org/\"".into()));
    // A program's ShellExecute of an http link (no choice for http yet):
    // the shell asks; a double click on Firefox opens it.
    crate::win32::prompt::attach_host();
    assert!(crate::win32::explorer::ask(crate::win32::explorer::Request::OpenUrl("http://example.com/".into())));
    f.shell.poll_prompts();
    assert!(f.shell.url_chooser().is_some());
    let row = center(f.shell.url_chooser_rects().unwrap().0[0]);
    f.shell.last_click = None;
    click(&mut f.shell, row);
    click(&mut f.shell, row);
    assert_eq!(f.shell.take_launch().map(|l| l.arguments), Some("-osint -url \"http://example.com/\"".into()));
    // The Menu button's search offers to run a link it can ask about.
    assert!(!f.shell.runnable("ftp://example.com/"));
}

/// What the VLC, Firefox and Notepad++ installers write (#581): their
/// program under `App Paths`, in a folder not on PATH.
fn app_paths_installed(f: &Fixture) {
    let key = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths";
    for (name, dir, file) in [
        ("vlc.exe", "Program Files/VideoLAN/VLC", "vlc.exe"),
        ("firefox.exe", "Program Files/Mozilla Firefox", "firefox.exe"),
        ("notepad++.exe", "Program Files/Notepad++", "notepad++.exe"),
    ] {
        std::fs::create_dir_all(disk(f, dir)).unwrap();
        std::fs::write(disk(f, &format!("{dir}/{file}")), b"MZ").unwrap();
        let program = format!("C:\\{}\\{file}", dir.replace('/', "\\"));
        crate::win32::registry::set_string(&format!("{key}\\{name}"), "", program.as_bytes());
    }
}

fn run_dialog(f: &mut Fixture, text: &str, mods: Mods) {
    // Win+R, as on Windows.
    f.shell.key(Key::Char('r'), Mods { logo: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    ctrl(&mut f.shell, 'a');
    press(&mut f.shell, Key::Backspace);
    type_text(&mut f.shell, text);
    f.shell.key(Key::Enter, mods);
}

#[test]
fn run_finds_programs_by_their_app_paths_key() {
    let mut f = fixture("run-apppaths");
    app_paths_installed(&f);
    for (typed, path, arguments) in [
        ("vlc", "\\Program Files\\VideoLAN\\VLC\\vlc.exe", ""),
        ("firefox https://example.com/", "\\Program Files\\Mozilla Firefox\\firefox.exe", "https://example.com/"),
        ("notepad++ C:\\README.TXT", "\\Program Files\\Notepad++\\notepad++.exe", "C:\\README.TXT"),
        ("VLC.EXE", "\\Program Files\\VideoLAN\\VLC\\vlc.exe", ""),
    ] {
        run_dialog(&mut f, typed, Mods::default());
        let launch = f.shell.take_launch().unwrap_or_else(|| panic!("{typed} starts: {:?}", f.shell.dialog.as_ref().map(|d| d.lines.clone())));
        assert_eq!((launch.path.as_str(), launch.arguments.as_str()), (path, arguments), "{typed}");
    }
    // The Windows folder still comes first: Notepad is the one there.
    run_dialog(&mut f, "notepad", Mods::default());
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // What is nowhere: as Windows says it.
    run_dialog(&mut f, "nothing-here", Mods::default());
    assert!(f.shell.take_launch().is_none());
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("Cannot find the file 'nothing-here'")));
}

#[test]
fn run_remembers_what_ran_and_suggests_it_and_app_paths_names() {
    let mut f = fixture("run-history");
    app_paths_installed(&f);
    run_dialog(&mut f, "vlc", Mods::default());
    f.shell.take_launch().unwrap();
    run_dialog(&mut f, "notepad C:\\README.TXT", Mods::default());
    f.shell.take_launch().unwrap();
    // Not remembered: what did not open.
    run_dialog(&mut f, "nothing-here", Mods::default());
    press(&mut f.shell, Key::Enter);
    let hkcu = f.shell.user_hkcu();
    assert_eq!(run::history(&hkcu), ["notepad C:\\README.TXT", "vlc"]);
    // The dialog opens with the last command; typing lists the history's
    // and App Paths' matches; Down takes one.
    f.shell.execute(Command::Run, Place::Desktop);
    let text = |f: &Fixture| match &f.shell.dialog.as_ref().unwrap().kind {
        DialogKind::Run(run) => (run.edit.text.clone(), run.list.clone()),
        _ => panic!("the Run dialog"),
    };
    assert_eq!(text(&f).0, "notepad C:\\README.TXT");
    type_text(&mut f.shell, "n");
    assert_eq!(text(&f), ("n".to_string(), vec!["notepad C:\\README.TXT".to_string(), "notepad++".to_string()]));
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Down);
    assert_eq!(text(&f).0, "notepad++");
    // A suggestion clicked.
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "f");
    let dialog = f.shell.dialog.as_ref().unwrap();
    let row = Shell::run_list_rects(dialog)[0];
    click(&mut f.shell, center(row));
    assert_eq!(text(&f).0, "firefox");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Mozilla Firefox\\firefox.exe");
    assert_eq!(run::history(&hkcu)[0], "firefox");
    // Escape closes the list, then the dialog.
    f.shell.execute(Command::Run, Place::Desktop);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.dialog_title(), Some("Run"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog.is_none());
}

#[test]
fn run_expands_variables_and_opens_folders() {
    let mut f = fixture("run-vars");
    run_dialog(&mut f, "%windir%\\NOTEPAD.EXE %windir%\\WIN.INI", Mods::default());
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\WINDOWS\\NOTEPAD.EXE", "C:\\WINDOWS\\WIN.INI"));
    let hkcu = f.shell.user_hkcu();
    assert_eq!(run::history(&hkcu)[0], "%windir%\\NOTEPAD.EXE %windir%\\WIN.INI", "remembered as typed");
    // A folder opens in a folder window, by its path or its name.
    run_dialog(&mut f, "%SystemRoot%", Mods::default());
    assert_eq!(f.shell.explorer.as_ref().map(|e| path_text(&e.path)), Some("\\WINDOWS".to_string()));
    f.shell.explorer = None;
    run_dialog(&mut f, "windows", Mods::default());
    assert_eq!(f.shell.explorer.as_ref().map(|e| path_text(&e.path)), Some("\\WINDOWS".to_string()));
}

#[test]
fn run_with_ctrl_shift_enter_starts_as_administrator() {
    let mut f = fixture("run-admin");
    app_paths_installed(&f);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    run_dialog(&mut f, "vlc --fullscreen", Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(f.shell.dialog.is_none());
    assert!(f.shell.elevation_shown().is_some(), "she is asked");
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\VideoLAN\\VLC\\vlc.exe", "--fullscreen"));
    assert!(launch.token.unwrap().elevated);
    // Enter alone: as herself.
    run_dialog(&mut f, "vlc", Mods::default());
    assert!(f.shell.elevation_shown().is_none());
    assert!(f.shell.take_launch().unwrap().token.is_none());
    end_accounts();
}

#[test]
fn the_menu_search_offers_to_run_what_run_would_open() {
    let mut f = fixture("run-search");
    app_paths_installed(&f);
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "vlc");
    let labels: Vec<String> = f.shell.menu.as_ref().unwrap().menu.labels().into_iter().map(String::from).collect();
    assert!(labels.iter().any(|l| l == "Run \"vlc\""), "{labels:?}");
    // A program deeper than the search looks, found by its key alone:
    // the one result, and Enter runs it.
    press(&mut f.shell, Key::Escape);
    std::fs::create_dir_all(disk(&f, "A/B/C/D/E/F/G")).unwrap();
    std::fs::write(disk(&f, "A/B/C/D/E/F/G/deep.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths\\deep.exe", "", b"C:\\A\\B\\C\\D\\E\\F\\G\\deep.exe");
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "deep");
    let labels: Vec<String> = f.shell.menu.as_ref().unwrap().menu.labels().into_iter().map(String::from).collect();
    assert_eq!(labels, ["Run \"deep\""]);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\A\\B\\C\\D\\E\\F\\G\\deep.exe");
    // What Run would not open is not offered.
    f.shell.key(Key::Logo, Mods::default());
    type_text(&mut f.shell, "zzqx");
    let labels: Vec<String> = f.shell.menu.as_ref().unwrap().menu.labels().into_iter().map(String::from).collect();
    assert_eq!(labels, ["No programs found"]);
}

#[test]
fn programs_start_while_others_run_and_are_asked_at_shut_down() {
    let mut f = fixture("busy");
    f.shell.running = vec!["NOTEPAD.EXE".into()];
    f.shell.open_path(parse_path("\\WINDOWS\\MSPAINT.EXE"), 0);
    assert_eq!(f.shell.take_launch().unwrap().name, "MSPAINT.EXE");
    f.shell.execute(Command::ShutDown, Place::Desktop);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("NOTEPAD.EXE")));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.quit, "the session ends; the programs are asked to close");
}

#[test]
fn ctrl_alt_del_offers_lock_sleep_restart_and_shut_down() {
    let mut f = fixture("security");
    f.shell.can_sleep = true;
    f.shell.security_options();
    assert!(f.shell.secure_shown());
    assert!(matches!(f.shell.power_screen(), Some(power::Screen::Options { sleep: true, .. })));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.power_screen().is_none());
    f.shell.security_options();
    press(&mut f.shell, Key::Char('s'));
    assert!(f.shell.sleep && f.shell.power_screen().is_none());
    f.shell.security_options();
    press(&mut f.shell, Key::Char('r'));
    assert!(f.shell.restart);
    // Sleep is in the Start menu when the machine can sleep.
    assert!(f.shell.start_items().iter().any(|i| i.label == "S&leep"));
    f.shell.can_sleep = false;
    assert!(!f.shell.start_items().iter().any(|i| i.label == "S&leep"));
}

#[test]
fn blocked_screen_hands_the_choice_to_the_host() {
    let mut f = fixture("blocked");
    let blocked = power::Screen::Blocked { ending: power::Ending::ShutDown, programs: vec![("NOTEPAD.EXE".into(), power::Holding::Refused)] };
    f.shell.show_power(Some(blocked.clone()));
    assert!(f.shell.secure_shown());
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.take_power_choice(), Some(power::Choice::Cancel));
    // The host closes the screen when it is done.
    assert_eq!(f.shell.power_screen(), Some(&blocked));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_power_choice(), Some(power::Choice::Force));
    f.shell.show_power(None);
    assert!(!f.shell.secure_shown());
}

#[test]
fn shut_down_asks_first() {
    let mut f = fixture("shutdown");
    f.shell.key(
        Key::F4,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.quit);
}

#[test]
fn no_is_chosen_by_a_press_on_it_not_by_a_release() {
    // #165, at the screen size it was seen at: No's centre is (1000, 554).
    // QEMU's PS/2 mouse sent the press with the rest of a long move it had
    // held back, so the press came at (635, 554), outside the question,
    // and the release on No. As on Windows, that chooses nothing.
    let mut f = fixture("shutdown-no");
    f.shell.set_screen(1920, 1080);
    let alt = Mods { alt: true, ..Mods::default() };
    f.shell.key(Key::F4, alt);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"));
    let no = f.shell.dialog_button_rect("No").unwrap();
    assert_eq!(center(no), (1000, 554));
    f.shell.pointer_move(635, 554);
    f.shell.pointer_down(635, 554, Button::Left, false, &[]);
    f.shell.pointer_move(1000, 554);
    f.shell.pointer_up(1000, 554, Button::Left, false);
    assert_eq!(f.shell.dialog_title(), Some("Shut Down"), "a press outside the question is not a click on No");
    // A click on No closes it, and nothing shuts down.
    click(&mut f.shell, center(no));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(!f.shell.quit);
}

#[test]
fn programs_get_the_keyboard_only_when_focused() {
    let mut f = fixture("focus");
    assert!(f.shell.wants_keyboard());
    assert_eq!(
        f.shell.pointer_down(300, 300, Button::Left, true, &[]),
        PointerOutcome::Unhandled
    );
    assert!(!f.shell.wants_keyboard());
    assert!(!f.shell.key(Key::Char('a'), Mods::default()));
    let tasks = [Task {
        label: "Untitled - Notepad".into(),
        active: true,
        flashing: false,
        program: "NOTEPAD.EXE".into(),
        window: (0, 0), minimized: false,
        ..Default::default()
    }];
    let button = f.shell.task_rects(1)[0];
    let (x, y) = center(button);
    assert_eq!(
        f.shell.pointer_down(x, y, Button::Left, false, &tasks),
        PointerOutcome::Task(0)
    );
}

#[test]
fn every_layer_paints() {
    let mut f = fixture("paint");
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.open_menu(MenuOwner::Start, None, false);
    let mut surface = Surface::new(1024, 700, 24);
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(
            &mut surface,
            layer,
            &[Task {
                label: "Paint".into(),
                active: false,
                flashing: false,
                program: "MSPAINT.EXE".into(),
                window: (0, 0), minimized: false,
                ..Default::default()
            }],
        );
    }
    // The dark desktop, the black taskbar, and the menu with its search
    // field.
    assert_eq!(surface.get(1000, 600), Some(theme::desktop_shade(600, 700)));
    assert_eq!(surface.get(600, 690), Some(theme::taskbar()));
    let open = &f.shell.menu.as_ref().unwrap().menu;
    let programs = open.item_rect("Programs").unwrap();
    assert_eq!(
        surface.get(programs.right - 30, programs.top + 2),
        Some(theme::surface())
    );
    let search = open.search_rect().unwrap();
    assert_eq!(surface.get(search.left + 60, search.top), Some(theme::accent()));
    assert_eq!(
        surface.get(search.right - 20, search.top + 5),
        Some(theme::well())
    );
    // The folder window shows Notepad's own icon (not the generic one).
    let e = f.shell.explorer.as_ref().unwrap();
    let row = e
        .entries
        .iter()
        .position(|entry| entry.name == "NOTEPAD.EXE")
        .unwrap();
    let (icon, _) = f
        .shell
        .icon_for(&parse_path("\\WINDOWS\\NOTEPAD.EXE"), false, 16, 0);
    if crate::test_binary("win95/NOTEPAD.EXE").is_some() {
        assert_ne!(icon, icons::builtin(Builtin::Program));
    }
    assert!(row < f.shell.visible_rows(e));
}

#[test]
fn folder_window_minimizes_maximizes_and_restores() {
    let mut f = fixture("winstate");
    f.shell.explore(parse_path(setup::WINDOWS));
    let normal = f.shell.explorer.as_ref().unwrap().rect;

    // The maximize button fills the desktop above the taskbar.
    let max = Shell::max_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(max));
    assert_eq!(
        f.shell.explorer.as_ref().unwrap().rect,
        Rect::new(0, 0, 1024, 700 - TASKBAR_HEIGHT)
    );
    // Double-clicking the title bar restores it.
    let caption = Shell::caption_rect(f.shell.explorer.as_ref().unwrap());
    double_click(&mut f.shell, (caption.left + 100, caption.top + 8));
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, normal);

    // Minimize hides it; its taskbar button brings it back, and clicking
    // the button of the window in use minimizes it again.
    let min = Shell::min_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(min));
    assert!(!f.shell.foreground_explorer());
    assert!(!f.shell.in_explorer(normal.left + 50, normal.top + 50));
    let button = center(f.shell.task_rects(1)[0]);
    click(&mut f.shell, button);
    assert!(f.shell.foreground_explorer());
    click(&mut f.shell, button);
    assert!(!f.shell.foreground_explorer());
    click(&mut f.shell, button);

    // The window menu from the keyboard: Alt+Shift+Space (Alt+Space is
    // the launcher's, #507), X maximizes; from the caption icon, R
    // restores.
    f.shell.key(
        Key::Char(' '),
        Mods {
            alt: true,
            shift: true,
            ..Mods::default()
        },
    );
    assert!(f.shell.menu_open());
    press(&mut f.shell, Key::Char('x'));
    assert!(f.shell.explorer.as_ref().unwrap().restore.is_some());
    let icon = Shell::icon_rect(f.shell.explorer.as_ref().unwrap());
    click(&mut f.shell, center(icon));
    press(&mut f.shell, Key::Char('r'));
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, normal);
}

#[test]
fn tray_icons_report_clicks_and_show_tips() {
    let mut f = fixture("tray");
    f.shell.set_tray(vec![TrayItem {
        icon: None,
        tip: "Volume".into(),
        ..TrayItem::default()
    }]);
    let icon = center(f.shell.tray_icon_rect(0));
    // The clock and icon take space from the task buttons.
    assert!(f.shell.task_rects(1)[0].right <= f.shell.tray_rect().left);

    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Left, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::Down(Button::Left))
    );
    assert_eq!(
        f.shell.pointer_up(icon.0, icon.1, Button::Left, false),
        PointerOutcome::Tray(0, TrayEvent::Up(Button::Left))
    );
    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Left, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::DoubleClick(Button::Left))
    );
    f.shell.pointer_up(icon.0, icon.1, Button::Left, false);
    assert_eq!(
        f.shell
            .pointer_down(icon.0, icon.1, Button::Right, false, &[]),
        PointerOutcome::Tray(0, TrayEvent::Down(Button::Right))
    );
    assert_eq!(
        f.shell.pointer_up(icon.0, icon.1, Button::Right, false),
        PointerOutcome::Tray(0, TrayEvent::Up(Button::Right))
    );
    assert_eq!(TrayEvent::DoubleClick(Button::Left).message(), 0x203);
    assert_eq!(TrayEvent::Up(Button::Right).message(), 0x205);

    // Hovering shows the tip above the taskbar.
    assert!(f.shell.pointer_move(icon.0, icon.1));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let tray = f.shell.tray_rect();
    assert_eq!(
        surface.get(icon.0, tray.top - 20),
        Some(theme::raised()),
        "tooltip background"
    );
}

/// A firewall store the test can look into.
#[derive(Clone, Default)]
struct SharedStore(std::rc::Rc<RefCell<crate::win32::firewall::MemoryStore>>);

impl PolicyStore for SharedStore {
    fn load(&self) -> crate::win32::firewall::Policy {
        self.0.borrow().load()
    }
    fn save(&mut self, policy: &crate::win32::firewall::Policy) {
        self.0.borrow_mut().save(policy)
    }
    fn generation(&self) -> u64 {
        self.0.borrow().generation()
    }
}

#[test]
fn system_prompts_show_on_top_one_at_a_time_and_record_the_answer() {
    let mut f = fixture("prompts");
    // A message already open stays until it is closed.
    f.shell.show_message("Note", "Something happened.");
    let first = prompt::post("OTW Firewall", "OTW Firewall has blocked some features of server.exe.", "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    let second = prompt::post("Elevation", "Allow this app to make changes to your device?", "setup.exe", "C:\\SETUP.EXE", ["Yes", "No"]);
    assert!(!f.shell.poll_prompts());
    assert_eq!(f.shell.dialog_title(), Some("Note"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.poll_prompts());
    let shown = f.shell.prompt_shown().unwrap();
    assert_eq!((shown.id, shown.title.as_str()), (first, "OTW Firewall"));
    // It paints over everything with the program named.
    let lines = &f.shell.dialog.as_ref().unwrap().lines;
    assert!(lines.iter().any(|l| l == "Name: server.exe"));
    assert!(lines.iter().any(|l| l == "Path: C:\\SERVER.EXE"));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let rect = f.shell.dialog.as_ref().unwrap().rect;
    assert_eq!(surface.get(rect.left + 4, rect.top + 40), Some(theme::accent()));
    // Its answers have their own labels; the first is chosen by mouse.
    let allow = f.shell.dialog_button_rect("Allow access").unwrap();
    assert!(f.shell.dialog_button_rect("Keep blocking").unwrap().left > allow.left);
    click(&mut f.shell, center(allow));
    assert_eq!(prompt::take_answer(first), Some(0));
    // The next one follows at once; Escape (or closing it) is the second answer.
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(second));
    assert!(f.shell.dialog_button_rect("Yes").is_some());
    press(&mut f.shell, Key::Escape);
    assert_eq!(prompt::take_answer(second), Some(1));
    assert!(f.shell.dialog.is_none());
}

#[test]
fn the_firewall_window_opens_from_the_start_menu_and_saves_each_change() {
    let mut f = fixture("firewall");
    let store = SharedStore::default();
    f.shell.set_firewall_store(Box::new(store.clone()));
    f.shell.open_menu(MenuOwner::Start, None, false);
    click_item(&mut f.shell, "Settings");
    assert!(!f.shell.menu_open());
    // Settings lists the Firewall among its sections.
    let row = f.shell.settings().expect("Settings is open").nav_row(settings::Section::Firewall).unwrap();
    click(&mut f.shell, center(row));
    let panel = f.shell.firewall_panel().expect("the Firewall page is open");
    let switch = panel.switch_rect(firewall::Setting::Enabled);
    let allow = panel.allow_app_rect();
    // Turning it off is saved at once.
    click(&mut f.shell, center(switch));
    assert!(!store.load().settings.enabled);
    assert_eq!(store.0.borrow().saves, 1);
    click(&mut f.shell, center(switch));
    assert!(store.load().settings.enabled);
    // Allow an app: its path typed, Enter adds the rule (Notepad exists).
    click(&mut f.shell, center(allow));
    type_text(&mut f.shell, "WINDOWS\\NOTEPAD.EXE");
    press(&mut f.shell, Key::Enter);
    let rules = store.load().rules;
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].program.as_deref(), Some("C:\\WINDOWS\\NOTEPAD.EXE"));
    assert_eq!(rules[0].action, crate::win32::firewall::Action::Allow);
    // Keys go to the window while it is in use; Escape closes it.
    press(&mut f.shell, Key::Char(' '));
    assert!(!store.load().rules[0].enabled, "Space switches the selected rule");
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let rect = f.shell.firewall_panel().unwrap().rect;
    assert_eq!(surface.get(rect.left + 10, rect.bottom - 6), Some(theme::surface()));
    let window = f.shell.settings().unwrap().rect;
    assert_eq!(surface.get(window.left + 10, window.top + 5), Some(theme::caption(true)));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.firewall_panel().is_none());
}

#[test]
fn the_firewall_window_follows_changes_made_elsewhere() {
    let mut f = fixture("firewall-follow");
    let store = SharedStore::default();
    f.shell.set_firewall_store(Box::new(store.clone()));
    f.shell.open_firewall();
    // (`poll_prompts` does this each step; it is not called here, so the
    // test leaves the system's prompts to the one that posts them.)
    assert!(!f.shell.refresh_firewall());
    // An answer to a prompt stores a rule (here, straight in the store).
    let mut policy = store.load();
    crate::win32::firewall::record_answer(&mut policy, "C:\\SERVER.EXE", crate::win32::firewall::Action::Block);
    store.0.borrow_mut().save(&policy);
    assert!(f.shell.refresh_firewall());
    assert_eq!(f.shell.firewall_panel().unwrap().policy.rules.len(), 1);
    // Clicks outside it go on as usual (the desktop).
    let panel = f.shell.firewall_panel().unwrap().rect;
    f.shell.pointer_down(panel.right + 20, panel.top + 20, Button::Left, false, &[]);
    f.shell.pointer_up(panel.right + 20, panel.top + 20, Button::Left, false);
    assert!(f.shell.firewall_panel().is_some());
}

// ── Users ──────────────────────────────────────────────────────────────

/// The fixture's drive as drive C: for the subsystem (this thread), with
/// the real account store on it.
fn with_accounts(f: &mut Fixture) {
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(f.root.join("C")));
    f.shell.enable_accounts(Box::new(DriveAccounts));
}

fn create_first(f: &mut Fixture, name: &str, password: &str) {
    type_text(&mut f.shell, name);
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Enter);
}

fn end_accounts() {
    crate::win32::security::store::end_session();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
}

#[test]
fn the_first_account_is_made_on_a_computer_without_any() {
    let mut f = fixture("first-account");
    std::fs::write(disk(&f, "My Documents/letter.txt"), b"Dear").unwrap();
    std::fs::write(disk(&f, "WINDOWS/Desktop/notes.txt"), b"todo").unwrap();
    with_accounts(&mut f);
    assert!(f.shell.login_shown());
    assert_eq!(f.shell.login_screen().unwrap().mode, login::Mode::Setup);
    // Nothing else answers meanwhile: no menu, no programs.
    press(&mut f.shell, Key::Logo);
    assert!(!f.shell.menu_open());
    assert!(f.shell.wants_keyboard());
    create_first(&mut f, "Alice", "secret");
    assert!(!f.shell.login_shown());
    let user = f.shell.user().unwrap();
    assert_eq!(user.user.name, "Alice");
    assert!(user.user.admin && !user.elevated, "the shell's programs run unelevated");
    assert_eq!(crate::win32::security::store::session().unwrap().user.name, "Alice");
    // The account store is on the drive, the password only as a hash.
    let sam = std::fs::read_to_string(disk(&f, "WINDOWS/system32/config/SAM")).unwrap();
    assert!(sam.contains("Alice") && !sam.contains("secret"));
    // What the drive had is Alice's now; the Start Menu is everyone's.
    assert_eq!(std::fs::read(disk(&f, "Users/Alice/Documents/letter.txt")).unwrap(), b"Dear");
    assert_eq!(std::fs::read(disk(&f, "Users/Alice/Desktop/notes.txt")).unwrap(), b"todo");
    assert!(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Accessories/Notepad.lnk").is_file());
    assert!(disk(&f, "Users/Public/Desktop").is_dir());
    assert!(disk(&f, "Users/Alice/AppData/Roaming").is_dir());
    // Her desktop shows her files, her Start menu everyone's programs.
    assert!(f.shell.icons.iter().any(|i| i.label == "notes.txt"));
    let start = f.shell.start_rect();
    click(&mut f.shell, center(start));
    hover_item(&mut f.shell, "Programs");
    hover_item(&mut f.shell, "Accessories");
    click_item(&mut f.shell, "Notepad");
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    end_accounts();
}

#[test]
fn a_shortcut_on_the_old_and_the_public_desktop_shows_once() {
    // Issue #96: the image puts the App Center's shortcut on both the
    // desktop of a drive without accounts and the public one.
    let mut f = fixture("one-app-center");
    std::fs::create_dir_all(disk(&f, "Users/Public/Desktop")).unwrap();
    std::fs::write(disk(&f, "WINDOWS/Desktop/App Center.lnk"), b"link").unwrap();
    std::fs::write(disk(&f, "Users/Public/Desktop/App Center.lnk"), b"link").unwrap();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    // The migration did not give Alice her own copy...
    assert!(!disk(&f, "Users/Alice/Desktop/App Center.lnk").exists());
    let count = |f: &Fixture| f.shell.icons.iter().filter(|i| i.label == "App Center").count();
    assert_eq!(count(&f), 1);
    // ...and a desktop that has one already (migrated by v0.2.0) shows
    // the shortcut once too: her own.
    std::fs::write(disk(&f, "Users/Alice/Desktop/App Center.lnk"), b"link").unwrap();
    f.shell.refresh();
    assert_eq!(count(&f), 1);
    let icon = f.shell.icons.iter().find(|i| i.label == "App Center").unwrap();
    assert!(matches!(&icon.target, Target::Path(p) if p.iter().any(|s| s == "Alice")), "{:?}", icon.target);
    end_accounts();
}

#[test]
fn logging_off_and_on_again_checks_the_password() {
    let mut f = fixture("log-on");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.menu_item_rect("Lock").is_some());
    click_item(&mut f.shell, "Log Off Alice...");
    // The host asks her programs first, then logs her off.
    assert!(f.shell.log_off_requested);
    f.shell.log_off();
    assert_eq!(f.shell.take_session_end().unwrap().user.name, "Alice");
    assert!(f.shell.user().is_none());
    assert!(crate::win32::security::store::session().is_none());
    let screen = f.shell.login_screen().unwrap();
    assert_eq!(screen.mode, login::Mode::LogOn);
    assert_eq!(screen.users, vec![login::Tile { name: "Alice".into(), admin: true }]);
    type_text(&mut f.shell, "wrong");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    assert!(f.shell.login_screen().unwrap().error.as_deref().unwrap().contains("incorrect"));
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    end_accounts();
}

#[test]
fn log_off_asks_the_host_to_ask_the_programs_first() {
    let mut f = fixture("log-off-asks");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // From the Start menu: nothing ends yet, she is still on.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Log Off Alice...");
    assert!(f.shell.log_off_requested);
    assert!(f.shell.take_session_end().is_none(), "her programs are asked before they end");
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    assert!(!f.shell.login_shown());
    // The host took the request and Cancel was chosen: she stays.
    f.shell.log_off_requested = false;
    // From Ctrl+Alt+Del the same.
    f.shell.security_options();
    press(&mut f.shell, Key::Char('o'));
    assert!(f.shell.log_off_requested);
    assert!(f.shell.take_session_end().is_none());
    assert!(f.shell.user().is_some() && !f.shell.login_shown());
    assert!(f.shell.power_screen().is_none());
    // Once the programs are gone the host logs her off: the log-on screen.
    f.shell.log_off();
    assert_eq!(f.shell.take_session_end().unwrap().user.name, "Alice");
    assert!(f.shell.user().is_none() && f.shell.login_shown());
    end_accounts();
}

#[test]
fn log_off_closes_task_manager_and_the_next_session_starts_without_it() {
    let mut f = fixture("log-off-taskmgr");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // Task Manager open (Ctrl+Shift+Esc), End task waiting on a program,
    // a desktop icon selected.
    f.shell.open_task_manager();
    assert!(f.shell.task_manager().is_some());
    f.shell.closing.push(taskmgr::Closing { pid: 0x1234, deadline: crate::shell::now() + std::time::Duration::from_secs(5) });
    f.shell.waited.push(0x1234);
    f.shell.desktop_selected = Some(0);
    // Log off: it goes with the session, as taskmgr.exe does (#571).
    f.shell.log_off();
    assert!(f.shell.task_manager().is_none());
    assert!(!f.shell.taskmgr_focus && f.shell.closing.is_empty() && f.shell.waited.is_empty());
    assert_eq!(f.shell.desktop_selected, None);
    // Log on again: no Task Manager.
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert!(f.shell.task_manager().is_none());
    end_accounts();
}

#[test]
fn a_locked_computer_opens_only_for_its_user() {
    let mut f = fixture("lock");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Lock");
    assert_eq!(f.shell.login_screen().unwrap().mode, login::Mode::Locked);
    assert!(f.shell.take_session_end().is_none(), "her programs go on");
    type_text(&mut f.shell, "nope");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert_eq!(f.shell.user().unwrap().user.name, "Alice");
    end_accounts();
}

#[test]
fn explorer_keeps_other_users_files_closed() {
    let mut f = fixture("explorer-access");
    std::fs::create_dir_all(disk(&f, "Users/Bob/Documents")).unwrap();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.explore(parse_path("C:\\Users\\Bob"));
    assert_eq!(f.shell.dialog_title(), Some("Bob"));
    assert!(f.shell.explorer_path().is_none());
    f.shell.dialog = None;
    // Her own folders open; the system's do, read-only.
    f.shell.explore(parse_path("C:\\Users\\Alice"));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\Users\\Alice"));
    f.shell.explore(parse_path("C:\\WINDOWS"));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    f.shell.execute(Command::NewFolder, Place::Explorer);
    assert!(f.shell.dialog_title().is_some(), "no new folders in C:\\WINDOWS");
    assert!(!disk(&f, "WINDOWS/New Folder").exists());
    end_accounts();
}

#[test]
fn the_shells_own_commands_can_be_searched() {
    let mut f = fixture("search-commands");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "firew");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Firewall"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.firewall_panel().is_some());
    // #592: "Default apps" opens Settings' Apps on its Default apps tab,
    // "Apps" on Installed apps.
    for (typed, label, tab) in [("default apps", "Default apps", apps::Tab::Defaults), ("apps", "Apps", apps::Tab::Installed)] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some(label));
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.apps_page().map(|p| p.tab), Some(tab), "{typed}");
    }
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "lock");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Lock"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.login_shown());
    end_accounts();
}

#[test]
fn the_background_has_no_taskbar() {
    // The bare-metal desktop paints the background only when the shell
    // changes, not when a program's taskbar button does (#270: the
    // buttons are taken with the windows, after the background).
    let mut f = fixture("background-tasks");
    f.shell.explore(parse_path(setup::WINDOWS));
    let task = |label: &str, active| Task { label: label.into(), active, flashing: false, program: "VLC.EXE".into(), window: (0, 0), minimized: false, ..Default::default() };
    let mut without = Surface::new(1024, 700, 24);
    f.shell.paint(&mut without, Layer::Background, &[]);
    let mut with = Surface::new(1024, 700, 24);
    f.shell.paint(&mut with, Layer::Background, &[task("clip.mp4 - VLC media player", true), task("Paint (Not responding)", false)]);
    assert!(without.pixels == with.pixels, "the same background");
    let mut top = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top, Layer::Top, &[]);
    let mut top_with = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top_with, Layer::Top, &[task("clip.mp4 - VLC media player", true)]);
    assert!(top.pixels != top_with.pixels, "the buttons are on top");
}

#[test]
fn the_log_on_screen_paints_over_everything() {
    let mut f = fixture("login-paint");
    with_accounts(&mut f);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    assert!(surface.pixels.iter().all(|&p| p == 0), "nothing under it");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(surface.pixels.iter().any(|&p| p != 0));
    end_accounts();
}

// ── User Account Control ───────────────────────────────────────────────

/// A program whose manifest asks for an administrator, at `path` on the
/// fixture's drive.
fn admin_program(f: &Fixture, path: &str) {
    use crate::kernel::resources::{testing as pe, RT_MANIFEST};
    let file = disk(f, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = pe::image_with(false, &[(RT_MANIFEST, 1, pe::manifest_text("requireAdministrator").into_bytes())]);
    std::fs::write(file, bytes).unwrap();
}

/// Another account, made in the store directly.
fn add_account(name: &str, password: &str, kind: AccountType) {
    let mut accounts = crate::win32::security::store::load();
    accounts.create(name, password, kind, b"salt").unwrap();
    crate::win32::security::store::save(&accounts).unwrap();
}

fn log_on_as(f: &mut Fixture, index: usize, password: &str) {
    f.shell.log_off();
    f.shell.take_session_end();
    for _ in 0..index {
        press(&mut f.shell, Key::Down);
    }
    type_text(&mut f.shell, password);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown(), "logged on");
}

#[test]
fn a_windows_installer_package_opens_with_msiexec() {
    let mut f = fixture("msi");
    std::fs::create_dir_all(f.root.join("C/WINDOWS/SYSTEM")).unwrap();
    std::fs::write(f.root.join("C/WINDOWS/SYSTEM/msiexec.exe"), b"MZ").unwrap();
    std::fs::create_dir_all(f.root.join("C/Downloads")).unwrap();
    std::fs::write(f.root.join("C/Downloads/app.msi"), b"package").unwrap();
    f.shell.open_path(parse_path("C:\\Downloads\\app.msi"), 0);
    let launch = f.shell.take_launch().expect("msiexec starts");
    assert!(launch.path.to_ascii_lowercase().ends_with("windows\\system\\msiexec.exe"), "{}", launch.path);
    assert!(launch.arguments.starts_with("/i \"") && launch.arguments.to_ascii_lowercase().contains("downloads\\app.msi\""), "{}", launch.arguments);
}

#[test]
fn an_administrator_consents_before_a_program_gets_full_rights() {
    let mut f = fixture("uac-consent");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    assert!(f.shell.take_launch().is_none(), "not before she agrees");
    let screen = f.shell.elevation_shown().expect("she is asked");
    assert_eq!(screen.mode, elevate::Mode::Consent);
    assert!(screen.app_path.ends_with("SETUP\\INSTALL.EXE"));
    // Over everything: programs get no input, the shell's menu stays shut.
    assert!(f.shell.secure_shown() && f.shell.wants_keyboard() && f.shell.has_focus());
    press(&mut f.shell, Key::Logo);
    assert!(!f.shell.menu_open());
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    assert!(surface.pixels.iter().all(|&p| p == 0), "nothing under it is painted");
    // No: it does not start.
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.elevation_shown().is_none() && !f.shell.secure_shown());
    assert!(f.shell.take_launch().is_none());
    // Yes: it starts with her full rights.
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().expect("it starts");
    let token = launch.token.expect("elevated");
    assert!(token.elevated && token.is_admin() && token.user.name == "Alice" && !token.virtualized);
    // A program that asks for nothing starts at once, as she is.
    f.shell.open_path(parse_path("C:\\WINDOWS\\NOTEPAD.EXE"), 0);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(f.shell.take_launch().unwrap().token, None);
    end_accounts();
}

#[test]
fn a_standard_user_types_an_administrators_password() {
    let mut f = fixture("uac-credentials");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    assert_eq!(f.shell.user().unwrap().user.name, "Bob");
    // The session keeps Bob's password's NT hash for NTLM (#651).
    let nt_hash = |password: &str| crate::win32::hash::md4(&password.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>());
    assert_eq!(crate::win32::security::store::logon_secret(), Some(nt_hash("pw")));
    admin_program(&f, "SETUP/INSTALL.EXE");
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    let screen = f.shell.elevation_shown().expect("Bob is asked");
    assert_eq!(screen.mode, elevate::Mode::Credentials);
    assert_eq!(screen.admins, vec!["Alice".to_string()]);
    // A wrong password is refused; the prompt stays.
    type_text(&mut f.shell, "guess");
    press(&mut f.shell, Key::Enter);
    let screen = f.shell.elevation_shown().expect("still asked");
    assert!(screen.error.as_deref().unwrap().contains("incorrect"));
    assert!(f.shell.take_launch().is_none());
    // Bob's own password is no administrator's.
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_some());
    // Alice's: the program runs as Alice, elevated.
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    let token = f.shell.take_launch().unwrap().token.unwrap();
    assert_eq!(token.user.name, "Alice");
    assert!(token.is_admin());
    // Escape declines.
    f.shell.open_path(parse_path("C:\\SETUP\\INSTALL.EXE"), 0);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.elevation_shown().is_none() && f.shell.take_launch().is_none());
    // An administrator's password typed to elevate is not the session's.
    assert_eq!(crate::win32::security::store::logon_secret(), Some(nt_hash("pw")));
    f.shell.log_off();
    assert_eq!(crate::win32::security::store::logon_secret(), None, "gone at log off");
    end_accounts();
}

#[test]
fn allowing_a_program_through_the_firewall_takes_an_administrator() {
    // Windows' "Allow access" has the shield: a standard user could let
    // any program accept connections for everyone. Keep blocking does not.
    let mut f = fixture("uac-firewall");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    let text = "OTW Firewall has blocked some features of server.exe.";
    let asked = prompt::post_change("OTW Firewall", text, "server.exe", "C:\\SERVER.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Enter);
    assert_eq!(prompt::take_answer(asked), None, "not by Bob alone");
    let screen = f.shell.elevation_shown().expect("an administrator's password is asked for");
    assert_eq!(screen.mode, elevate::Mode::Credentials);
    // Declined: the question comes back, and Keep blocking needs nobody.
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.prompt_shown().map(|r| r.id), Some(asked));
    assert_eq!(prompt::take_answer(asked), None);
    press(&mut f.shell, Key::Enter);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(prompt::take_answer(asked), Some(0), "allowed with Alice's password");
    let blocked = prompt::post_change("OTW Firewall", text, "other.exe", "C:\\OTHER.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(prompt::take_answer(blocked), Some(1));
    // An administrator consents (unelevated, as she always is).
    log_on_as(&mut f, 0, "secret");
    let again = prompt::post_change("OTW Firewall", text, "third.exe", "C:\\THIRD.EXE", ["Allow access", "Keep blocking"]);
    assert!(f.shell.poll_prompts());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.elevation_shown().map(|s| s.mode), Some(elevate::Mode::Consent));
    press(&mut f.shell, Key::Char('y'));
    assert_eq!(prompt::take_answer(again), Some(0));
    end_accounts();
}

#[test]
fn programs_elevation_prompts_show_on_the_secure_screen() {
    let mut f = fixture("uac-program");
    with_accounts(&mut f);
    // Not over the log-on screen.
    let early = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    assert!(!f.shell.poll_prompts());
    create_first(&mut f, "Alice", "secret");
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.elevation_shown().map(|s| s.id), Some(early));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    assert_eq!(prompt::take_elevation(early), Some(elevation::Answer::consent()));
    // An asker that ends takes its prompt away.
    let gone = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    assert!(f.shell.poll_prompts());
    assert!(prompt::withdraw(gone));
    assert!(f.shell.poll_prompts());
    assert!(f.shell.elevation_shown().is_none());
    // Logging off says No to one waiting.
    let waiting = prompt::post_elevation("Setup", "C:\\SETUP.EXE", "Unknown", "Alice", true);
    f.shell.poll_prompts();
    f.shell.log_off();
    assert_eq!(prompt::take_elevation(waiting), Some(elevation::Answer::declined()));
    end_accounts();
}

#[test]
fn run_as_administrator_from_explorer_and_the_menu_search() {
    let mut f = fixture("uac-runas");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    std::fs::create_dir_all(disk(&f, "WINDOWS/HELP")).unwrap();
    f.shell.explore(parse_path("C:\\WINDOWS"));
    f.shell.select_name(Place::Explorer, "NOTEPAD.EXE");
    let labels: Vec<String> = f.shell.context_items(Place::Explorer).iter().map(|i| i.label.clone()).collect();
    assert!(labels.iter().any(|l| l == "Run as &administrator"));
    f.shell.execute(Command::RunAsAdmin(parse_path("C:\\WINDOWS\\NOTEPAD.EXE")), Place::Explorer);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(launch.token.unwrap().elevated);
    // Ctrl+Shift+Enter on a search result.
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "notepad");
    f.shell.key(Key::Enter, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(!f.shell.menu_open());
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.take_launch().unwrap().token.unwrap().elevated);
    // Folders and documents have no such item.
    assert!(f.shell.select_name(Place::Explorer, "HELP").is_some());
    let labels: Vec<String> = f.shell.context_items(Place::Explorer).iter().map(|i| i.label.clone()).collect();
    assert!(!labels.iter().any(|l| l.contains("administrator")));
    end_accounts();
}

#[test]
fn the_network_page_sets_a_static_address_after_asking_and_the_tray_shows_the_network() {
    use crate::platform::netcard::CardStatus;
    use crate::win32::netcfg;
    use std::net::Ipv4Addr;
    let mut f = fixture("network");
    let qemu = CardStatus {
        driver: "virtio-net".into(),
        mac: [0x52, 0x54, 0, 0x12, 0x34, 0x56],
        link: true,
        dhcp: true,
        address: Some((Ipv4Addr::new(10, 0, 2, 15), 24)),
        gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        dns: vec![Ipv4Addr::new(10, 0, 2, 3)],
        ..CardStatus::default()
    };
    netcfg::set_test_cards(Some(vec![qemu.clone()]));
    network::forget_tray();
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    // The taskbar's icon: connected; it opens its panel, which leads to
    // the page.
    let icon = f.shell.network_icon_rect().expect("a card: the icon shows");
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Cable(wlan::Reach::Unknown)));
    click(&mut f.shell, center(icon));
    let link = center(quick_item(&f.shell, quick::Id::Link(settings::Section::Network)));
    click(&mut f.shell, link);
    let page = f.shell.settings().unwrap().network.as_ref().expect("the Network page");
    assert!(!page.unlocked);
    let tab = page.tab_rect(network::Tab::Addresses);
    click(&mut f.shell, center(tab));
    let manual = f.shell.settings().unwrap().network.as_ref().unwrap().choice_rect(0, true, 140);
    click(&mut f.shell, center(manual));
    assert!(f.shell.elevation_shown().is_some(), "an administrator is asked");
    press(&mut f.shell, Key::Char('y'));
    let page = f.shell.settings().unwrap().network.as_ref().unwrap();
    assert!(page.unlocked);
    let (manual, address, apply) = (page.choice_rect(0, true, 140), page.field_rect(network::Field::Address).unwrap(), page.action_rect());
    click(&mut f.shell, center(manual));
    click(&mut f.shell, center(address));
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "10.0.2.50");
    click(&mut f.shell, center(apply));
    let page = f.shell.settings().unwrap().network.as_ref().unwrap();
    assert_eq!(page.message.as_ref().map(|m| m.1), Some(false), "{:?}", page.message);
    // Kept where Windows keeps it, and on the card at once.
    let kept = netcfg::load(&netcfg::guid(&qemu.mac));
    assert_eq!(kept.config.address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
    assert_eq!(kept.config.dns, vec![Ipv4Addr::new(10, 0, 2, 3)]);
    assert_eq!(netcfg::cards()[0].address, Some((Ipv4Addr::new(10, 0, 2, 50), 24)));
    // No cable: the icon says so.
    netcfg::set_test_cards(Some(vec![CardStatus { link: false, ..qemu }]));
    network::forget_tray();
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    netcfg::set_test_cards(None);
    network::forget_tray();
    end_accounts();
}

#[test]
fn the_date_and_time_page_changes_the_clock_only_for_an_administrator() {
    use crate::win32::clock::{self, sntp, zone};
    let mut f = fixture("datetime");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.open_settings(settings::Section::DateTime);
    let page = f.shell.settings().unwrap().datetime.as_ref().expect("shown at once");
    assert!(!page.unlocked, "Alice's own rights are not an administrator's full rights");
    // The zone: asks first, then changes the computer's.
    let row = page.zones.iter().position(|z| z.key == "UTC").unwrap();
    let utc_row = page.zone_rect(row).unwrap();
    click(&mut f.shell, center(utc_row));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let page = f.shell.settings().unwrap().datetime.as_ref().unwrap();
    assert!(page.unlocked);
    let tokyo = page.zones.iter().position(|z| z.key == "Tokyo Standard Time").unwrap();
    f.shell.settings.as_mut().unwrap().datetime.as_mut().unwrap().scroll = tokyo;
    let rect = f.shell.settings().unwrap().datetime.as_ref().unwrap().zone_rect(tokyo).unwrap();
    click(&mut f.shell, center(rect));
    assert_eq!(zone::current().key, "Tokyo Standard Time");
    assert_eq!(zone::load().tzi.bias, -540, "kept in the registry");
    // The clock, by hand: 08:00 in Tokyo is 23:00 UTC the day before.
    let before = clock::now_us();
    let automatic = f.shell.settings().unwrap().datetime.as_ref().unwrap().automatic_rect();
    click(&mut f.shell, center(automatic));
    assert!(!sntp::enabled());
    let page = f.shell.settings().unwrap().datetime.as_ref().unwrap();
    let (date, set) = (page.date_rect(), page.set_rect());
    click(&mut f.shell, center(date));
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "02/01/2031");
    press(&mut f.shell, Key::Tab);
    f.shell.key(Key::Char('a'), Mods { ctrl: true, ..Mods::default() });
    type_text(&mut f.shell, "08:00");
    click(&mut f.shell, center(set));
    let utc = clock::SystemTime::of_us(clock::now_us());
    assert_eq!((utc.year, utc.month, utc.day, utc.hour), (2031, 1, 1, 23));
    assert_eq!(clock::local_now().hour, 8);
    clock::set_now_us(before);
    // The clock's format is Alice's own.
    let twelve = f.shell.settings().unwrap().datetime.as_ref().unwrap().hours_rect(true);
    click(&mut f.shell, center(twelve));
    assert!(f.shell.clock_format().twelve_hour);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    zone::save(&zone::utc());
    end_accounts();
}

#[test]
fn the_user_accounts_and_firewall_windows_need_an_administrator() {
    let mut f = fixture("uac-users");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "user acc");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("User Accounts"));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.users_panel().is_none());
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    let panel = f.shell.users_panel().expect("open");
    assert_eq!(panel.rows, vec![users::Row { name: "Alice".into(), admin: true }]);
    // Add Bob, a standard user, by keyboard.
    f.shell.key(Key::Char('a'), Mods { alt: true, ..Mods::default() });
    type_text(&mut f.shell, "Bob");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    let panel = f.shell.users_panel().unwrap();
    assert!(panel.form.is_none(), "{:?}", panel.error);
    assert_eq!(panel.selected_row(), Some(&users::Row { name: "Bob".into(), admin: false }));
    assert!(crate::win32::security::store::load().verify("Bob", "pw").is_some());
    // Alice cannot be demoted: she is the only administrator.
    press(&mut f.shell, Key::Up);
    f.shell.key(Key::Char('t'), Mods { alt: true, ..Mods::default() });
    assert!(f.shell.users_panel().unwrap().error.as_deref().unwrap().contains("only administrator"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.users_panel().is_none());
    // The Firewall window asks too; No leaves it shut.
    f.shell.execute(Command::Firewall, Place::Desktop);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.firewall_panel().is_none());
    // Bob logs on with his password.
    log_on_as(&mut f, 1, "pw");
    let bob = f.shell.user().unwrap();
    assert!(bob.user.name == "Bob" && !bob.user.admin);
    // He needs Alice's password for the window.
    f.shell.execute(Command::Users, Place::Desktop);
    assert_eq!(f.shell.elevation_shown().unwrap().mode, elevate::Mode::Credentials);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.users_panel().is_some());
    // He cannot delete himself.
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Delete);
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.users_panel().unwrap().error.as_deref().unwrap().contains("logged on"));
    assert!(crate::win32::security::store::load().find("Bob").is_some());
    end_accounts();
}

#[test]
fn explorer_continues_with_an_administrators_rights() {
    let mut f = fixture("uac-explorer");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.explore(parse_path("C:\\WINDOWS"));
    f.shell.execute(Command::NewFolder, Place::Explorer);
    assert!(f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("administrator permission")));
    // Continue: the User Account Control screen, then the folder.
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(disk(&f, "WINDOWS/New Folder").is_dir());
    assert!(f.shell.rename.is_none(), "renaming would go on unelevated");
    // Deleting it asks again; No keeps it.
    f.shell.select_name(Place::Explorer, "New Folder");
    f.shell.delete_confirmed(parse_path("C:\\WINDOWS\\New Folder"));
    press(&mut f.shell, Key::Char('y'));
    press(&mut f.shell, Key::Char('n'));
    assert!(disk(&f, "WINDOWS/New Folder").is_dir());
    // The account store is nobody's, an administrator's neither: no Continue.
    f.shell.delete_confirmed(parse_path("C:\\WINDOWS\\system32\\config\\SAM"));
    assert!(!f.shell.dialog.as_ref().unwrap().lines.iter().any(|l| l.contains("Continue")));
    end_accounts();
}

// ── Settings ───────────────────────────────────────────────────────────

fn ctrl_tab(shell: &mut Shell, back: bool) {
    shell.key(Key::Tab, Mods { ctrl: true, shift: back, ..Mods::default() });
}

#[test]
fn settings_opens_from_the_menu_and_search_and_goes_through_its_sections() {
    let mut f = fixture("settings-nav");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "settin");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Settings"));
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    // Without accounts there is no User accounts section.
    assert!(!window.sections.contains(&settings::Section::Users));
    assert!(window.sections.contains(&settings::Section::Firewall));
    let first = window.sections[0];
    assert_eq!(window.section, first);
    // Ctrl+Tab goes through the sections and round.
    let count = window.sections.len();
    for _ in 0..count {
        ctrl_tab(&mut f.shell, false);
    }
    assert_eq!(f.shell.settings().unwrap().section, first);
    ctrl_tab(&mut f.shell, true);
    assert_eq!(f.shell.settings().unwrap().section, *f.shell.settings().unwrap().sections.last().unwrap());
    // The legacy user has every right: the Firewall page opens at once.
    let row = f.shell.settings().unwrap().nav_row(settings::Section::Firewall).unwrap();
    click(&mut f.shell, center(row));
    assert!(f.shell.firewall_panel().is_some());
    assert!(f.shell.elevation_shown().is_none());
    // It paints over the desktop (in front of programs: in use), its list
    // on the left.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    let nav = f.shell.settings().unwrap().nav_rect();
    assert_eq!(surface.get(nav.left + 2, nav.bottom - 4), Some(theme::well()));
    // The caption moves it; Alt+F4 closes it.
    let caption = f.shell.settings().unwrap().caption_rect();
    let (x, y) = (caption.left + 60, caption.top + 6);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    f.shell.pointer_move(x + 25, y + 15);
    f.shell.pointer_up(x + 25, y + 15, Button::Left, false);
    assert_eq!(f.shell.settings().unwrap().caption_rect().left, caption.left + 25);
    assert_eq!(f.shell.firewall_panel().unwrap().rect, f.shell.settings().unwrap().content_rect());
    f.shell.key(Key::F4, Mods { alt: true, ..Mods::default() });
    assert!(f.shell.settings().is_none());
    // The close button closes it too.
    f.shell.execute(Command::Settings(None), Place::Desktop);
    let close = f.shell.settings().unwrap().close_rect();
    click(&mut f.shell, center(close));
    assert!(f.shell.settings().is_none());
}

#[test]
fn administrators_sections_wait_for_an_administrator() {
    let mut f = fixture("settings-admin");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    f.shell.open_settings(settings::Section::Firewall);
    // Going to the section asks nothing yet: the page says what it needs.
    assert!(f.shell.settings().unwrap().locked());
    assert!(f.shell.elevation_shown().is_none() && f.shell.firewall_panel().is_none());
    let unlock = f.shell.settings().unwrap().unlock_rect();
    click(&mut f.shell, center(unlock));
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.firewall_panel().is_some());
    // User accounts asks again; No leaves it locked, the Firewall open.
    let row = f.shell.settings().unwrap().nav_row(settings::Section::Users).unwrap();
    click(&mut f.shell, center(row));
    assert!(f.shell.settings().unwrap().locked());
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_some());
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.users_panel().is_none() && f.shell.firewall_panel().is_some());
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Users);
    // Logging off closes it.
    f.shell.log_off();
    assert!(f.shell.settings().is_none());
    end_accounts();
}

#[test]
fn the_display_page_shows_a_mode_and_takes_it_back_without_an_answer() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display");
    adapter::tests::install_memory(Takes::Now, Mode::new(1024, 768));
    // The desktop's context menu has Display settings.
    right_click(&mut f.shell, (900, 300));
    click_item(&mut f.shell, "Display settings");
    let page = f.shell.settings().and_then(|w| w.display.as_ref()).expect("the Display page");
    assert_eq!(page.modes.len(), 3);
    assert_eq!(page.selected_mode(), Some(Mode::new(1024, 768)));
    // Up (the largest are first), Enter: 1280x1024 now, and the question.
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    let generation = adapter::generation();
    let page = f.shell.settings().unwrap().display.as_ref().unwrap();
    assert_eq!(page.confirm.as_ref().map(|c| c.previous), Some(Mode::new(1024, 768)));
    // Unanswered, it goes back.
    let started = page.confirm.as_ref().unwrap().started;
    let outcome = f.shell.display_page().unwrap().tick(started + std::time::Duration::from_secs(display::CONFIRM_SECONDS));
    f.shell.display_outcome(outcome);
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
    assert_eq!(adapter::generation(), generation + 1);
    assert_eq!(adapter::saved(), None);
    // Kept: it stays, and is the mode for the next start too.
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    let keep = f.shell.settings().unwrap().display.as_ref().unwrap().keep_rect();
    click(&mut f.shell, center(keep));
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    assert_eq!(adapter::saved(), Some(Mode::new(1280, 1024)));
    assert!(f.shell.settings().unwrap().display.as_ref().unwrap().confirm.is_none());
    // The screen follows (the host's set_screen): the window stays on it.
    f.shell.set_screen(800, 600);
    let window = f.shell.settings().unwrap().rect;
    assert!(window.right <= 800 && window.bottom <= 600 - TASKBAR_HEIGHT);
}

#[test]
fn closing_settings_while_it_asks_takes_the_mode_back() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display-close");
    adapter::tests::install_memory(Takes::Now, Mode::new(1024, 768));
    f.shell.open_settings(settings::Section::Display);
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    f.shell.key(Key::F4, Mods { alt: true, ..Mods::default() });
    assert!(f.shell.settings().is_none());
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768), "unanswered is Revert");
    // The close button, too.
    f.shell.open_settings(settings::Section::Display);
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    let close = f.shell.settings().unwrap().close_rect();
    click(&mut f.shell, center(close));
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
}

#[test]
fn a_firmware_display_keeps_the_choice_for_the_next_start() {
    use crate::win32::adapter::{self, Mode, Takes};
    let mut f = fixture("settings-display-next");
    adapter::tests::install_memory(Takes::NextStart, Mode::new(1024, 768));
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "screen res");
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Enter);
    let page = f.shell.settings().unwrap().display.as_ref().unwrap();
    assert!(page.confirm.is_none(), "nothing to keep: the screen did not change");
    assert!(page.message.as_deref().unwrap().contains("800 \u{d7} 600"));
    assert_eq!(adapter::saved(), Some(Mode::new(800, 600)));
    assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
}

#[test]
fn you_change_your_own_password_with_the_current_one() {
    let mut f = fixture("settings-account");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "change your pass");
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    assert_eq!(window.section, settings::Section::Account);
    let page = window.account.as_ref().expect("the Your account page");
    assert!(page.name == "Bob" && !page.admin);
    // A wrong current password changes nothing.
    type_text(&mut f.shell, "wrong");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "new");
    press(&mut f.shell, Key::Tab);
    type_text(&mut f.shell, "new");
    press(&mut f.shell, Key::Enter);
    let page = f.shell.settings().unwrap().account.as_ref().unwrap();
    assert!(page.error.as_deref().unwrap().contains("not right"));
    assert!(crate::win32::security::store::load().verify("Bob", "pw").is_some());
    // The right one: changed, no administrator asked.
    press(&mut f.shell, Key::Tab);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.elevation_shown().is_none());
    assert!(f.shell.settings().unwrap().account.as_ref().unwrap().done.is_some());
    let accounts = crate::win32::security::store::load();
    assert!(accounts.verify("Bob", "new").is_some() && accounts.verify("Bob", "pw").is_none());
    // The section list has it first; Escape closes the window.
    assert_eq!(f.shell.settings().unwrap().sections[0], settings::Section::Account);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.settings().is_none());
    end_accounts();
}

#[test]
fn restart_asks_first_and_says_what_an_update_waiting_does() {
    let mut f = fixture("restart");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "restart");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Restart..."));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), Some("Restart"));
    press(&mut f.shell, Key::Char('n'));
    assert!(!f.shell.restart);
    // With a kernel staged, the menu offers to restart and install it.
    f.shell.updates.staged = Some("0.9.0".into());
    let items = f.shell.start_items();
    assert!(items.iter().any(|i| i.label == "R&estart and install OTW 0.9.0..."), "{:?}", items.iter().map(|i| &i.label).collect::<Vec<_>>());
    f.shell.execute(Command::Restart, Place::Desktop);
    assert!(f.shell.dialog.as_ref().unwrap().lines.join(" ").contains("OTW 0.9.0 is installed as it starts"));
    press(&mut f.shell, Key::Char('y'));
    assert!(f.shell.restart);
}

#[test]
fn the_menu_search_finds_settings_taskbar() {
    // #597: "taskbar", "notification area", "tray icons" and "hidden
    // icons" find Settings → Taskbar, and Enter opens it there.
    let mut f = fixture("search-taskbar");
    for (typed, label) in [
        ("taskbar", "Taskbar settings"),
        ("notification area", "Notification area icons"),
        ("tray icons", "System tray icons"),
        ("hidden icons", "Show hidden icons"),
    ] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some(label), "{typed}");
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar), "{typed}");
    }
}

#[test]
fn the_menu_search_finds_the_keyboard_layouts() {
    // #505: "keyboard", "layout", "input language" and "language" find
    // Settings → Keyboard, and Enter opens it there.
    let mut f = fixture("search-keyboard");
    for (typed, label) in [
        ("keyboard", "Keyboard layouts"),
        ("keyboard set", "Keyboard settings"),
        ("input lang", "Input language"),
        ("language", "Language and region"),
        // The Menu search's matcher (#690): case for all of Unicode, and
        // accents a little lower.
        ("KEYBOARD", "Keyboard layouts"),
        ("INPUT LANG", "Input language"),
        ("l\u{E1}nguage", "Language and region"),
    ] {
        f.shell.close_settings();
        press(&mut f.shell, Key::Logo);
        type_text(&mut f.shell, typed);
        assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some(label), "{typed}");
        press(&mut f.shell, Key::Enter);
        assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Keyboard), "{typed}");
    }
}

#[test]
fn settings_has_an_updates_page_reached_from_search() {
    let mut f = fixture("updates-page");
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "updates");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Updates"));
    press(&mut f.shell, Key::Enter);
    let window = f.shell.settings().expect("Settings is open");
    assert_eq!(window.section, settings::Section::Updates);
    let page = window.updates.as_ref().expect("the page is made");
    assert_eq!(page.view.headline, "OTW has not looked for updates yet.");
    // No updater on this drive: Check now is off, and the page says why.
    assert!(!page.view.can_check);
    // It paints.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

#[test]
fn an_update_shows_in_the_notification_area_and_its_toast_opens_the_page() {
    let mut f = fixture("updates-tray");
    assert!(f.shell.update_icon_rect().is_none());
    let tray_before = f.shell.tray_rect();
    f.shell.updates.staged = Some("0.9.0".into());
    let icon = f.shell.update_icon_rect().expect("the update icon shows");
    assert_eq!(f.shell.tray_rect().width(), tray_before.width() + TRAY_SLOT);
    // Its tip says what waits.
    f.shell.pointer_move(icon.left + 8, icon.top + 8);
    assert_eq!(f.shell.hover_target(), Some(usize::MAX - 1));
    click(&mut f.shell, center(icon));
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Updates);
    f.shell.close_settings();
    // A notice: a card once someone is on the desktop; a click opens the
    // page; it goes by itself after a while (into the list).
    let now = crate::shell::now();
    f.shell.post_notice(updates::Toast::new("Updates are ready", "OTW 0.9.0. Click to install.").notice());
    assert!(f.shell.tick_notice(now));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).expect("a card");
    click(&mut f.shell, (card.left + 20, card.top + 20));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.settings().unwrap().section, settings::Section::Updates);
    assert_eq!(f.shell.notices().count(), 0, "used: out of the list");
    f.shell.post_notice(updates::Toast::new("a", "b").notice());
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(updates::TOAST_SECONDS - 1)));
    assert!(f.shell.tick_notice(now + Duration::from_secs(updates::TOAST_SECONDS)));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.notices().count(), 1);
}

#[test]
fn the_settings_window_resizes_by_its_borders_with_the_resize_cursor() {
    let mut f = fixture("settings-resize");
    f.shell.open_settings(settings::Section::About);
    let rect = f.shell.settings().unwrap().rect;
    let (mid_x, mid_y) = center(rect);
    // Over the borders and corners: the resize cursors; inside: the arrow.
    assert_eq!(f.shell.cursor(rect.right - 1, mid_y, false), Some(Shape::SizeWe));
    assert_eq!(f.shell.cursor(rect.left, mid_y, false), Some(Shape::SizeWe));
    assert_eq!(f.shell.cursor(mid_x, rect.bottom - 1, false), Some(Shape::SizeNs));
    assert_eq!(f.shell.cursor(rect.right - 1, rect.bottom - 1, false), Some(Shape::SizeNwse));
    assert_eq!(f.shell.cursor(rect.left, rect.bottom - 1, false), Some(Shape::SizeNesw));
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // Settings is in front of programs' windows.
    assert_eq!(f.shell.cursor(mid_x, mid_y, true), Some(Shape::Arrow));
    // Dragging the right border: wider, the cursor staying ↔ wherever the
    // pointer goes meanwhile.
    let (x, y) = (rect.right - 1, mid_y);
    assert_eq!(f.shell.pointer_down(x, y, Button::Left, false, &[]), PointerOutcome::Handled);
    assert!(f.shell.pointer_move(x + 60, y + 30));
    assert_eq!(f.shell.cursor(x + 60, y + 30, false), Some(Shape::SizeWe));
    let after = f.shell.settings().unwrap().rect;
    assert_eq!((after.left, after.top, after.width(), after.height()), (rect.left, rect.top, rect.width() + 60, rect.height()));
    // The pages follow the window.
    assert_eq!(f.shell.settings().unwrap().content_rect().right, after.right - 3);
    f.shell.pointer_up(x + 60, y + 30, Button::Left, false);
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // No smaller than its minimum, by the top-left corner.
    let (x, y) = (after.left + 1, after.top + 1);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert_eq!(f.shell.cursor(x, y, false), Some(Shape::SizeNwse));
    f.shell.pointer_move(x + 2000, y + 2000);
    f.shell.pointer_up(x + 2000, y + 2000, Button::Left, false);
    let small = f.shell.settings().unwrap().rect;
    assert_eq!((small.width(), small.height()), settings::MIN_SIZE);
    assert_eq!((small.right, small.bottom), (after.right, after.bottom));
}

#[test]
fn the_folder_window_resizes_by_its_borders_unless_maximized() {
    let mut f = fixture("explorer-resize");
    let at = center(f.shell.icon_hit(0));
    double_click(&mut f.shell, at);
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let (mid_x, mid_y) = center(rect);
    assert_eq!(f.shell.cursor(rect.right - 2, rect.top + 1, false), Some(Shape::SizeNesw));
    assert_eq!(f.shell.cursor(mid_x, rect.top, false), Some(Shape::SizeNs));
    assert_eq!(f.shell.cursor(mid_x, mid_y, false), Some(Shape::Arrow));
    // By the bottom-right corner.
    let (x, y) = (rect.right - 1, rect.bottom - 1);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    f.shell.pointer_move(x + 40, y + 20);
    assert_eq!(f.shell.cursor(x + 40, y + 20, false), Some(Shape::SizeNwse));
    f.shell.pointer_up(x + 40, y + 20, Button::Left, false);
    let after = f.shell.explorer.as_ref().unwrap().rect;
    assert_eq!(after, Rect::new(rect.left, rect.top, rect.right + 40, rect.bottom + 20));
    // Maximized, it has no borders to resize by.
    f.shell.execute(Command::Maximize, Place::Explorer);
    let max = f.shell.explorer.as_ref().unwrap().rect;
    assert_eq!(f.shell.cursor(max.right - 1, max.top + 200, false), Some(Shape::Arrow));
    f.shell.pointer_down(max.right - 1, max.top + 200, Button::Left, false, &[]);
    f.shell.pointer_move(max.right - 100, max.top + 200);
    f.shell.pointer_up(max.right - 100, max.top + 200, Button::Left, false);
    assert_eq!(f.shell.explorer.as_ref().unwrap().rect, max);
}

#[test]
fn over_a_program_the_shell_leaves_the_pointer_to_the_program() {
    let f = fixture("program-cursor");
    assert_eq!(f.shell.cursor(500, 300, true), None);
    assert_eq!(f.shell.cursor(500, 300, false), Some(Shape::Arrow));
    // The taskbar is the shell's.
    assert_eq!(f.shell.cursor(500, 699, true), Some(Shape::Arrow));
}

/// A picture on the test's drive C: (a JPEG of 61x45), at `folder`.
fn put_picture(f: &Fixture, folder: &str, name: &str) -> VolPath {
    let bytes = std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("binaries/test-images/base444.jpg")).unwrap();
    let dir = f.root.join("C").join(folder);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), bytes).unwrap();
    let mut path: VolPath = folder.split('/').map(str::to_string).collect();
    path.push(name.to_string());
    path
}

fn background(f: &Fixture) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Background, &[]);
    surface
}

#[test]
fn personalisation_changes_the_background_at_once_and_keeps_it() {
    let mut f = fixture("personalise");
    f.shell.open_settings(settings::Section::Personalise);
    let page = f.shell.settings().unwrap().personalise.as_ref().expect("the page");
    assert!(page.preview.is_some(), "a preview of the desktop");
    let dusk = crate::win32::wallpaper::PRESETS.iter().position(|p| p.name == "Dusk").unwrap();
    let tile = page.preset_rect(dusk).unwrap();
    click(&mut f.shell, center(tile));
    assert_eq!(f.shell.wallpaper().preset, Some("Dusk"));
    // Shown at once: the desktop's top row is Dusk's.
    assert_eq!(background(&f).get(1000, 0), Some(crate::win32::wallpaper::PRESETS[dusk].top));
    // Kept as the user's, where Windows keeps it.
    let desktop = "HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop";
    assert_eq!(crate::win32::registry::query(desktop, "OtwBackground").unwrap().1, b"Dusk");
    // A plain colour from the swatches.
    let swatch = f.shell.settings().unwrap().personalise.as_ref().unwrap().colour_rect(2).unwrap();
    click(&mut f.shell, center(swatch));
    assert_eq!((f.shell.wallpaper().preset, f.shell.wallpaper().colour), (None, crate::win32::wallpaper::COLOURS[2]));
    assert_eq!(background(&f).get(500, 300), Some(crate::win32::wallpaper::COLOURS[2]));
    // The next start shows it again.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(again.wallpaper(), f.shell.wallpaper());
}

/// #552: the quick settings' Dark mode tile switches the whole shell to
/// the light look and back, keeps the choice where Windows keeps it and
/// tells programs.
#[test]
fn the_dark_mode_tile_switches_the_look_keeps_it_and_tells_programs() {
    use crate::win32::theme::{self, Mode, LIGHT};
    let mut f = fixture("dark-tile");
    assert_eq!(theme::mode(), Mode::Dark);
    let told = theme::test_broadcasts();
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::DarkMode));
    let state = |shell: &Shell| shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == quick::Id::Tile(quick::Tile::DarkMode)).unwrap().state;
    assert_eq!(state(&f.shell), "On");
    click(&mut f.shell, center(tile));
    assert_eq!(theme::mode(), Mode::Light);
    assert_eq!(state(&f.shell), "Off", "the panel shows it at once");
    let key = format!("HKEY_USERS\\.DEFAULT\\{}", theme::PERSONALIZE);
    for value in ["AppsUseLightTheme", "SystemUsesLightTheme"] {
        assert_eq!(crate::win32::registry::query(&key, value), Some((4, 1u32.to_le_bytes().to_vec())), "{value}");
    }
    assert_eq!(theme::test_broadcasts(), told + 1, "programs told");
    // Drawn light: the taskbar and the panel's face.
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    assert_eq!(screen.get(600, 690), Some(LIGHT.taskbar));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(screen.get(panel.left + 6, panel.bottom - 6), Some(LIGHT.surface));
    // The next start is light too; the tile back, dark.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    drop(again);
    assert_eq!(theme::mode(), Mode::Light);
    click(&mut f.shell, center(tile));
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(crate::win32::registry::query(&key, "AppsUseLightTheme"), Some((4, 0u32.to_le_bytes().to_vec())));
    assert_eq!(theme::test_broadcasts(), told + 2);
}

/// #552: Personalisation chooses the look too; a program that writes the
/// values (as on Windows) switches it, and everyone is told.
#[test]
fn personalisation_chooses_the_look_and_a_program_writing_it_switches_it() {
    use crate::win32::theme::{self, Mode};
    let mut f = fixture("personalise-look");
    f.shell.open_settings(settings::Section::Personalise);
    let light = f.shell.settings().unwrap().personalise.as_ref().unwrap().look_rect(Mode::Light);
    click(&mut f.shell, center(light));
    assert_eq!(theme::mode(), Mode::Light);
    let told = theme::test_broadcasts();
    click(&mut f.shell, center(light));
    assert_eq!(theme::test_broadcasts(), told, "the look in use again: nothing");
    // A program writes dark.
    let key = format!("HKEY_USERS\\.DEFAULT\\{}", theme::PERSONALIZE);
    crate::win32::registry::set(&key, "SystemUsesLightTheme", 4, &0u32.to_le_bytes());
    crate::win32::registry::set(&key, "AppsUseLightTheme", 4, &0u32.to_le_bytes());
    let later = crate::shell::now() + Duration::from_secs(5);
    assert!(f.shell.poll_look(later), "followed");
    assert_eq!(theme::mode(), Mode::Dark);
    assert_eq!(theme::test_broadcasts(), told + 1);
    assert!(!f.shell.poll_look(later + Duration::from_secs(5)), "nothing more");
}

/// #555: tiles edited in the panel are kept in the user's profile
/// (`Tiles`) and shown so the next time it opens.
#[test]
fn edited_tiles_are_kept_and_shown_next_time() {
    let mut f = fixture("quick-edit");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let edit = center(quick_item(&f.shell, quick::Id::Edit));
    click(&mut f.shell, edit);
    let first = f.shell.quick.as_ref().unwrap().shown_tiles()[0];
    let unpin = center(quick_item(&f.shell, quick::Id::Unpin(first)));
    click(&mut f.shell, unpin);
    // The second tile dragged onto the first's place.
    let tiles = f.shell.quick.as_ref().unwrap().shown_tiles();
    let (from, to) = (center(quick_item(&f.shell, quick::Id::Tile(tiles[1]))), center(quick_item(&f.shell, quick::Id::Tile(tiles[0]))));
    f.shell.pointer_move(from.0, from.1);
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(to.0, to.1);
    f.shell.pointer_up(to.0, to.1, Button::Left, false);
    assert_eq!(f.shell.quick.as_ref().unwrap().shown_tiles()[0], tiles[1], "dragged");
    let done = center(quick_item(&f.shell, quick::Id::Done));
    click(&mut f.shell, done);
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    let saved = String::from_utf8_lossy(&crate::win32::registry::query(key, "Tiles").expect("kept").1).trim_end_matches('\0').to_string();
    assert!(!saved.split(',').any(|k| k == first.key()), "{saved}");
    // Closed and opened again: without it.
    press(&mut f.shell, Key::Escape);
    click(&mut f.shell, center(speaker));
    assert!(!f.shell.quick.as_ref().unwrap().shown_tiles().contains(&first));
    assert_eq!(f.shell.quick.as_ref().unwrap().shown_tiles()[0], tiles[1]);
}

/// #551: the Night light tile warms the screen over a moment and is kept;
/// the frame the shell composes (what screenshots and captures take) is
/// not tinted.
#[test]
fn the_night_light_tile_warms_the_screen_but_not_the_frame() {
    use crate::shell::night;
    let mut f = fixture("night-tile");
    let start = crate::shell::now();
    assert_eq!(f.shell.night_strength(start), 0);
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let tile = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::NightLight)));
    click(&mut f.shell, tile);
    assert!(f.shell.night_settings().on);
    let state = f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == quick::Id::Tile(quick::Tile::NightLight)).unwrap().state;
    assert_eq!(state, "On");
    let later = crate::shell::now() + night::RAMP;
    assert_eq!(f.shell.night_strength(later), night::DEFAULT_STRENGTH);
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    assert_eq!(crate::win32::registry::query(key, "NightLight"), Some((4, 1u32.to_le_bytes().to_vec())));
    // The frame the shell composes is the same with night light on and
    // off: nothing in it is tinted.
    let mut warm = Surface::new(1024, 700, 32);
    f.shell.paint(&mut warm, Layer::Top, &[]);
    f.shell.night.change(night::Settings::default(), crate::shell::now(), true);
    let mut plain = Surface::new(1024, 700, 32);
    f.shell.paint(&mut plain, Layer::Top, &[]);
    assert!(warm.pixels == plain.pixels, "the frame is not tinted: {}", frame_difference(&f.shell, &warm, &plain));
    // The next start shows it at once.
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(again.night_strength(start), night::DEFAULT_STRENGTH);
    // Off again (the panel still open).
    let tile = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::NightLight)));
    click(&mut f.shell, tile);
    assert!(!f.shell.night_settings().on);
    assert_eq!(f.shell.night_strength(crate::shell::now() + night::RAMP), 0);
}

/// #553: the Accessibility page's switches act at once: each is kept
/// where Windows keeps it and told to programs (WM_SETTINGCHANGE with its
/// SET action); high contrast is what the shell draws in, reduce motion
/// makes night light change without its ramp, and "longer" notices are
/// what Settings' Notifications page and SPI_GETMESSAGEDURATION say.
#[test]
fn the_accessibility_switches_act_at_once_are_kept_and_told() {
    use crate::shell::access_page::Switch;
    use crate::shell::night;
    use crate::win32::access::{self, SPI_SETCLIENTAREAANIMATION, SPI_SETHIGHCONTRAST, SPI_SETMESSAGEDURATION};
    let mut f = fixture("access-page");
    access::test_told();
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let at = center(quick_item(&f.shell, quick::Id::Tile(quick::Tile::Accessibility)));
    click(&mut f.shell, at);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Accessibility);
    // High contrast: the shell draws in it, programs are told.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::HighContrast)));
    click(&mut f.shell, at);
    assert!(access::high_contrast());
    assert_eq!(access::test_told(), [SPI_SETHIGHCONTRAST]);
    let hkcu = Token::legacy().hkcu().join("\\");
    let flags = crate::win32::registry::query(&format!("{hkcu}\\{}", access::HIGH_CONTRAST_KEY), "Flags").map(|(_, d)| d);
    assert_eq!(flags, Some(b"127".to_vec()));
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    assert_eq!(screen.get(600, 690), Some(crate::win32::theme::HIGH_CONTRAST.taskbar));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(screen.get(panel.left + 6, panel.bottom - 6), Some(crate::win32::theme::HIGH_CONTRAST.surface));
    let state = |shell: &Shell, id| shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).unwrap().state;
    assert_eq!(state(&f.shell, quick::Id::Switch(Switch::HighContrast)), "On", "the page shows it at once");
    // Reduce motion: night light is at once.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::ReduceMotion)));
    click(&mut f.shell, at);
    assert!(!access::animation());
    assert_eq!(access::test_told(), [SPI_SETCLIENTAREAANIMATION]);
    f.shell.set_night(night::Settings { on: true, ..night::Settings::default() });
    assert_eq!(f.shell.night_strength(crate::shell::now()), night::DEFAULT_STRENGTH, "no ramp");
    // Longer notices: 30 s, as the Notifications page reads them.
    let at = center(quick_item(&f.shell, quick::Id::Switch(Switch::LongerNotices)));
    click(&mut f.shell, at);
    assert_eq!(access::current().message_seconds, 30);
    assert_eq!(f.shell.notice_prefs().seconds, 30);
    assert_eq!(access::test_told(), [SPI_SETMESSAGEDURATION]);
    // The Notifications page's choice is what programs read too.
    f.shell.set_notice_prefs(&notice::Prefs { seconds: 7, ..f.shell.notice_prefs() });
    assert_eq!(access::current().message_seconds, 7);
    assert_eq!(access::test_told(), [SPI_SETMESSAGEDURATION]);
    // Back to the tile: what is on, in words. Kept for the next start.
    let kept = access::current();
    access::set(access::Settings::default());
    let again = Shell::new(f.shell.volume().cloned(), Vec::new());
    drop(again);
    assert_eq!(access::current(), kept, "loaded at the start");
    // Sticky keys go off when a modifier is held with a key.
    access::set(kept.with_sticky_keys(true));
    f.shell.sticky_keys_off();
    assert!(!access::sticky_keys());
}

/// #551: the Display page sets night light's strength and schedule.
#[test]
fn the_display_page_sets_night_lights_strength_and_schedule() {
    use crate::shell::night::{Schedule, Settings};
    let mut f = fixture("night-page");
    f.shell.open_settings(settings::Section::Display);
    let page = |f: &Fixture| f.shell.settings().unwrap().display.as_ref().unwrap().night;
    assert_eq!(page(&f), Settings::default());
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().strength_rect(1);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().strength, 60);
    assert_eq!(page(&f).strength, 60, "the page shows it");
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().schedule_rect(2);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().schedule, Schedule::Hours { on: 21 * 60, off: 7 * 60 });
    let rect = f.shell.settings().unwrap().display.as_ref().unwrap().hour_rect(1, 1);
    click(&mut f.shell, center(rect));
    assert_eq!(f.shell.night_settings().schedule, Schedule::Hours { on: 21 * 60, off: 7 * 60 + 30 });
    // Kept.
    let key = "HKEY_USERS\\.DEFAULT\\Software\\OTW\\QuickSettings";
    assert_eq!(Settings::load(key), f.shell.night_settings());
    // N by the keyboard turns it on.
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.night_settings().on);
}

#[test]
fn browse_chooses_a_picture_from_the_users_folders() {
    let mut f = fixture("personalise-browse");
    let picture = put_picture(&f, "My Documents", "lake.jpg");
    f.shell.open_settings(settings::Section::Personalise);
    let browse = f.shell.settings().unwrap().personalise.as_ref().unwrap().browse_rect();
    click(&mut f.shell, center(browse));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    let chooser = page.chooser.as_ref().expect("the chooser");
    // Only folders and pictures.
    let index = chooser.entries.iter().position(|e| e.name == "lake.jpg").expect("the picture is listed");
    assert!(chooser.entries.iter().all(|e| e.is_dir || crate::win32::wallpaper::is_picture(&e.name)));
    let row = page.entry_rect(index).unwrap();
    click(&mut f.shell, center(row));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    assert!(page.chooser.is_none());
    assert_eq!(f.shell.wallpaper().image, f.shell.volume().unwrap().guest_path(&picture));
    // Filled: the picture's colours, not the gradient.
    assert_ne!(background(&f).get(512, 350), Some(theme::desktop_shade(350, 700)));
    // Fit: the colour round it.
    let fit = page.fit_rect(crate::win32::wallpaper::Fit::Fit);
    click(&mut f.shell, center(fit));
    assert_eq!(f.shell.wallpaper().fit, crate::win32::wallpaper::Fit::Fit);
    let colour = f.shell.wallpaper().colour;
    let view = background(&f);
    // 61x45 on 1024x700 is as tall as it fits: the colour at the sides.
    assert_eq!(view.get(5, 350), Some(colour));
    assert_ne!(view.get(512, 350), Some(colour));
    // Remove: back to the gradient.
    let remove = f.shell.settings().unwrap().personalise.as_ref().unwrap().remove_rect();
    click(&mut f.shell, center(remove));
    assert!(f.shell.wallpaper().image.is_empty());
}

#[test]
fn a_picture_in_a_folder_window_becomes_the_background() {
    let mut f = fixture("set-background");
    let picture = put_picture(&f, "My Documents", "lake.jpg");
    f.shell.explore(vec!["My Documents".to_string()]);
    let e = f.shell.explorer.as_ref().unwrap();
    let index = e.entries.iter().position(|entry| entry.name == "lake.jpg").unwrap();
    let rows = f.shell.rows_rect(e);
    let at = (rows.left + 40, rows.top + index as i32 * ROW_HEIGHT + 5);
    click(&mut f.shell, at);
    right_click(&mut f.shell, at);
    let item = f.shell.menu_item_rect("Set as desktop background").expect("the menu offers it");
    click(&mut f.shell, center(item));
    assert_eq!(f.shell.wallpaper().image, f.shell.volume().unwrap().guest_path(&picture));
    // Not for other files.
    let other = e_index(&f, "Readme.txt");
    if let Some(other) = other {
        let at = (rows.left + 40, rows.top + other as i32 * ROW_HEIGHT + 5);
        click(&mut f.shell, at);
        right_click(&mut f.shell, at);
        assert!(f.shell.menu_item_rect("Set as desktop background").is_none());
    }
}

fn e_index(f: &Fixture, name: &str) -> Option<usize> {
    f.shell.explorer.as_ref()?.entries.iter().position(|e| e.name == name)
}

#[test]
fn the_desktops_menu_opens_personalisation() {
    let mut f = fixture("personalise-menu");
    right_click(&mut f.shell, (600, 400));
    let item = f.shell.menu_item_rect("Personalise").expect("the desktop's menu has it");
    click(&mut f.shell, center(item));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Personalise));
}

#[test]
fn a_programs_new_background_shows_and_is_kept_when_asked() {
    use crate::win32::wallpaper::{self, Wallpaper};
    let mut f = fixture("personalise-program");
    put_picture(&f, "My Documents", "lake.jpg");
    let asked = Wallpaper { image: "C:\\My Documents\\lake.jpg".into(), ..f.shell.wallpaper().clone() };
    wallpaper::request(asked.clone(), true);
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.wallpaper(), &asked);
    assert!(!f.shell.poll_prompts(), "once");
    assert_ne!(background(&f).get(512, 350), Some(theme::desktop_shade(350, 700)));
    let desktop = "HKEY_USERS\\.DEFAULT\\Control Panel\\Desktop";
    assert_eq!(crate::win32::registry::query(desktop, "Wallpaper").unwrap().1, b"C:\\My Documents\\lake.jpg");
    // Not kept: shown only.
    wallpaper::request(Wallpaper::default(), false);
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.wallpaper(), &Wallpaper::default());
    assert_eq!(crate::win32::registry::query(desktop, "Wallpaper").unwrap().1, b"C:\\My Documents\\lake.jpg");
}

#[test]
fn the_chooser_goes_up_to_the_drive_and_no_further() {
    let mut f = fixture("personalise-up");
    f.shell.open_settings(settings::Section::Personalise);
    let browse = f.shell.settings().unwrap().personalise.as_ref().unwrap().browse_rect();
    click(&mut f.shell, center(browse));
    let page = f.shell.settings().unwrap().personalise.as_ref().unwrap();
    assert_eq!(page.chooser.as_ref().unwrap().folder, vec!["My Documents".to_string()], "the user's pictures (Windows 95's My Documents)");
    let up = page.up_rect();
    click(&mut f.shell, center(up));
    let chooser = f.shell.settings().unwrap().personalise.as_ref().unwrap().chooser.clone().unwrap();
    assert!(chooser.folder.is_empty(), "drive C:");
    assert_eq!(chooser.title, "C:\\");
    // One drive: nothing above it.
    assert!(!chooser.can_go_up);
    // Escape closes the chooser.
    f.shell.key(Key::Escape, Mods::default());
    assert!(f.shell.settings().unwrap().personalise.as_ref().unwrap().chooser.is_none());
}

#[test]
fn a_picture_that_cannot_be_read_says_so_and_the_colour_shows() {
    let mut f = fixture("personalise-broken");
    let dir = f.root.join("C").join("My Documents");
    std::fs::write(dir.join("broken.jpg"), b"\xFF\xD8\xFF\xE0 not really").unwrap();
    f.shell.set_wallpaper_picture(&vec!["My Documents".to_string(), "broken.jpg".to_string()]);
    assert_eq!(f.shell.dialog_title(), Some("Desktop background"));
    let colour = f.shell.wallpaper().colour;
    assert_eq!(background(&f).get(512, 350), Some(colour));
}

// ── Compressed (zipped) folders ─────────────────────────────────────────

/// Where an entry's row is in the folder window.
fn row_at(shell: &Shell, name: &str) -> (i32, i32) {
    let e = shell.explorer.as_ref().expect("a folder window");
    let index = e.entries.iter().position(|entry| entry.name == name).unwrap_or_else(|| panic!("{name} is listed"));
    let rows = shell.rows_rect(e);
    (rows.left + 40, rows.top + (index - e.scroll) as i32 * ROW_HEIGHT + 8)
}

fn ctrl_click(shell: &mut Shell, at: (i32, i32)) {
    shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    click(shell, at);
    shell.set_modifiers(Mods::default());
}

/// The names in a ZIP file on the test drive.
fn zip_names(f: &Fixture, path: &str) -> Vec<String> {
    let mut file = std::fs::File::open(disk(f, path)).unwrap();
    crate::archive::zip::Archive::read(&mut file).unwrap().entries.into_iter().map(|e| e.name).collect()
}

fn finish_jobs(shell: &mut Shell) {
    for _ in 0..10_000 {
        if shell.job.is_none() || shell.job.as_ref().is_some_and(|w| w.waiting) {
            return;
        }
        shell.tick();
    }
    panic!("the job does not end");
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

// ── Task Manager and programs that stop responding ──────────────────────

/// A program's description, as its process would publish it (`procs`).
fn running(name: &str, token: crate::win32::security::Token) -> crate::win32::procs::Info {
    let pid = crate::win32::kobj::with(|k| k.new_pid(0, false));
    let info = crate::win32::procs::Info {
        pid,
        path: format!("C:\\Program Files\\{name}"),
        token,
        threads: vec![1],
        windows: vec![crate::win32::procs::Window { hwnd: 0x30_0002 + pid, thread: 1, title: format!("{name} - window"), visible: true }],
        ..Default::default()
    };
    crate::win32::procs::put(info.clone());
    info
}

fn task_row(shell: &Shell, pid: u32) -> Rect {
    let window = shell.task_manager().expect("open");
    let index = window.rows.iter().position(|r| r.pid == pid).expect("listed");
    window.row_rect(index).expect("shown")
}

#[test]
fn ctrl_shift_escape_and_the_menu_open_task_manager_over_the_other_windows() {
    let mut f = fixture("taskmgr-open");
    let info = running("ALPHA.EXE", Token::legacy());
    f.shell.key(Key::Escape, Mods { ctrl: true, shift: true, ..Mods::default() });
    let window = f.shell.task_manager().expect("Ctrl+Shift+Esc opens it");
    assert!(window.rows.iter().any(|r| r.pid == info.pid && r.title == "ALPHA.EXE - window"));
    assert!(!f.shell.menu_open(), "not the Menu button's menu");
    // It has the keyboard: keys move its selection, a program gets none.
    assert!(f.shell.wants_keyboard() && f.shell.has_focus());
    press(&mut f.shell, Key::Down);
    assert!(f.shell.task_manager().unwrap().selected.is_some());
    // It stays on top: a click in it is its own, even over the folder window.
    f.shell.open_settings_home();
    let (x, y) = center(f.shell.task_manager().unwrap().tab_rect(taskmgr::Tab::Performance));
    click(&mut f.shell, (x, y));
    assert_eq!(f.shell.task_manager().unwrap().tab, taskmgr::Tab::Performance);
    let (x, y) = center(f.shell.task_manager().unwrap().close_rect());
    click(&mut f.shell, (x, y));
    assert!(f.shell.task_manager().is_none());
    // The Menu button's menu, and its search, have it.
    press(&mut f.shell, Key::Logo);
    click_item(&mut f.shell, "Task Manager");
    assert!(f.shell.task_manager().is_some());
    crate::win32::procs::terminate(info.pid, 0);
}

#[test]
fn end_task_asks_the_program_to_close_and_ends_it_if_it_does_not() {
    let mut f = fixture("taskmgr-end");
    let info = running("STUBBORN.EXE", Token::legacy());
    f.shell.open_task_manager();
    let row = center(task_row(&f.shell, info.pid));
    click(&mut f.shell, row);
    let end = center(f.shell.task_manager().unwrap().end_task_rect());
    click(&mut f.shell, end);
    // Asked first: WM_CLOSE to its window, and it still runs.
    let inbox = crate::win32::kobj::with(|k| k.inbox.get(&info.pid).cloned().unwrap_or_default());
    assert!(inbox.iter().any(|m| m.message == 0x0010 && m.hwnd == info.windows[0].hwnd));
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    assert_eq!(f.shell.closing.len(), 1);
    // Five seconds later it is ended.
    f.shell.closing[0].deadline = crate::shell::now();
    f.shell.tick();
    assert_eq!(crate::win32::kobj::exit_code(info.pid), Some(1));
    assert!(f.shell.task_manager().unwrap().rows.iter().all(|r| r.pid != info.pid));
}

#[test]
fn end_process_tree_asks_and_ends_the_program_with_those_it_started() {
    let mut f = fixture("taskmgr-tree");
    let parent = running("PARENT.EXE", Token::legacy());
    let child_pid = crate::win32::kobj::with(|k| k.new_pid(parent.pid, false));
    crate::win32::procs::put(crate::win32::procs::Info { pid: child_pid, parent: parent.pid, path: "C:\\CHILD.EXE".into(), ..Default::default() });
    f.shell.open_task_manager();
    let row = center(task_row(&f.shell, parent.pid));
    click(&mut f.shell, row);
    let tree = center(f.shell.task_manager().unwrap().end_tree_rect());
    click(&mut f.shell, tree);
    assert_eq!(f.shell.dialog_title(), Some("Task Manager"));
    assert_eq!(crate::win32::kobj::exit_code(parent.pid), None, "not before the answer");
    press(&mut f.shell, Key::Char('y'));
    assert!(crate::win32::kobj::exit_code(parent.pid).is_some());
    assert!(crate::win32::kobj::exit_code(child_pid).is_some());
}

#[test]
fn a_standard_user_needs_an_administrator_to_end_another_users_program() {
    let mut f = fixture("taskmgr-rights");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    let bob = f.shell.user().unwrap().clone();
    let mine = running("MINE.EXE", bob);
    let mut alice = Token::legacy();
    alice.user.name = "Alice".into();
    alice.user.sid = crate::win32::security::Sid::new(5, &[21, 9, 9, 9, 1000]);
    alice.user.profile = Some("C:\\Users\\Alice".into());
    alice.elevated = false;
    let theirs = running("THEIRS.EXE", alice);
    f.shell.open_task_manager();
    // His own: ended (it has a window: asked to close first).
    let row = center(task_row(&f.shell, mine.pid));
    click(&mut f.shell, row);
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.elevation_shown().is_none());
    assert_eq!(f.shell.closing.iter().filter(|c| c.pid == mine.pid).count(), 1);
    // Alice's: an administrator is asked for first.
    let row = center(task_row(&f.shell, theirs.pid));
    click(&mut f.shell, row);
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.elevation_shown().is_some(), "User Account Control");
    assert_eq!(crate::win32::kobj::exit_code(theirs.pid), None);
    for pid in [mine.pid, theirs.pid] {
        crate::win32::procs::terminate(pid, 0);
    }
    end_accounts();
}

#[test]
fn a_program_that_does_not_respond_can_be_closed_or_waited_for() {
    let mut f = fixture("not-responding");
    let info = running("HANG.EXE", Token::legacy());
    f.shell.program_not_responding(info.pid);
    assert_eq!(f.shell.dialog_title(), Some("HANG.EXE - window"));
    assert!(f.shell.dialog_button_rect("Close the program").is_some());
    // Wait: it is not asked about again while it does not respond.
    let wait = f.shell.dialog_button_rect("Wait").unwrap();
    click(&mut f.shell, center(wait));
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(f.shell.waited, vec![info.pid]);
    // (It answers again: the wait is forgotten.)
    f.shell.tick();
    assert!(f.shell.waited.is_empty());
    f.shell.program_not_responding(info.pid);
    let close = f.shell.dialog_button_rect("Close the program").unwrap();
    click(&mut f.shell, center(close));
    assert!(crate::win32::kobj::exit_code(info.pid).is_some(), "ended at once");
}

/// #872: Alt+F4 on a window that does not respond asks the same question
/// as a click on it (the desktop calls `close_not_responding` for the
/// process with the keyboard); the question has the keyboard and is
/// answered by key (Esc and W wait, C closes); the key asks again after
/// "Wait", which a click does not; and it leaves another question that
/// shows alone.
#[test]
fn alt_f4_on_a_program_that_does_not_respond_asks_to_close_it_or_wait() {
    let mut f = fixture("not-responding-key");
    let info = running("HANG.EXE", Token::legacy());
    assert!(f.shell.close_not_responding(info.pid), "the question shows");
    assert_eq!(f.shell.dialog_title(), Some("HANG.EXE - window"));
    assert!(f.shell.dialog_button_rect("Close the program").is_some() && f.shell.dialog_button_rect("Wait").is_some());
    assert!(f.shell.wants_keyboard(), "the next keys are the question's");
    // Asked while it shows: nothing new.
    assert!(!f.shell.close_not_responding(info.pid));
    // W: wait.
    press(&mut f.shell, Key::Char('w'));
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(f.shell.waited, vec![info.pid]);
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    // A click does not ask again, the key does.
    f.shell.program_not_responding(info.pid);
    assert!(f.shell.dialog_title().is_none());
    assert!(f.shell.close_not_responding(info.pid));
    assert!(f.shell.waited.is_empty());
    // Esc: wait, too.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.dialog_title().is_none());
    assert_eq!(crate::win32::kobj::exit_code(info.pid), None);
    // C: the program is ended at once.
    assert!(f.shell.close_not_responding(info.pid));
    press(&mut f.shell, Key::Char('c'));
    assert!(f.shell.dialog_title().is_none());
    assert!(crate::win32::kobj::exit_code(info.pid).is_some(), "ended at once");
    // A process that is no more: no question.
    assert!(!f.shell.close_not_responding(0x7FFF_FFF0));
    assert!(f.shell.dialog_title().is_none());
}

#[test]
fn a_window_that_does_not_respond_is_washed_out_and_says_so() {
    let mut surface = Surface::new(400, 300, 24);
    surface.pixels.fill(0x101010);
    let window = crate::win32::GuestWindow { x: 50, y: 40, width: 200, height: 150, style: crate::win32::user::WS_CAPTION | 0x0008_0000, title: "Hang test".into(), visible: true, ..Default::default() };
    taskmgr::ghost(&mut surface, &taskmgr::Ghost::of(&window));
    assert_eq!(surface.pixels[10], 0x101010, "outside: as it was");
    let inside = surface.pixels[(150 * 400 + 100) as usize];
    assert!(inside > 0x707070, "washed out: {inside:#x}");
    // The caption bar is drawn again, with its text.
    let caption: Vec<u32> = (44..60).flat_map(|y| (60..200).map(move |x| (x, y))).map(|(x, y)| surface.pixels[(y * 400 + x) as usize]).collect();
    assert!(caption.iter().any(|&p| p == theme::caption_inactive()));
    assert!(caption.iter().any(|&p| p != theme::caption_inactive()));
}

// ── Apps and file associations ───────────────────────────────────────────

/// A program on the fixture's drive, registered as installed by `key` in
/// `root`'s uninstall keys.
fn installed_program(f: &Fixture, root: &str, key: &str, program: &str) {
    let file = disk(f, &program[3..].replace('\\', "/"));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"MZ").unwrap();
    let uninstall = format!("{}\\uninstall.exe", program.rsplit_once('\\').unwrap().0);
    std::fs::write(disk(f, &uninstall[3..].replace('\\', "/")), b"MZ").unwrap();
    let path = format!("{root}\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{key}");
    crate::win32::registry::set_string(&path, "DisplayName", key.as_bytes());
    crate::win32::registry::set_string(&path, "DisplayIcon", format!("{program},0").as_bytes());
    crate::win32::registry::set_string(&path, "UninstallString", format!("\"{uninstall}\" /S").as_bytes());
}

#[test]
fn a_text_file_opens_in_the_program_the_user_chose() {
    let mut f = fixture("default-app");
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Editor", "C:\\Program Files\\Editor\\EDIT.EXE");
    std::fs::write(disk(&f, "My Documents/notes.txt"), b"hi").unwrap();
    // Windows 95's association first: Notepad.
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // Settings' Default apps: .txt with Editor.
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.show_kind(".txt");
    let kind = page.kinds.iter().find(|k| k.ext == ".txt").unwrap();
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["Notepad", "Edit"]);
    let at = center(page.choice_rect(1));
    click(&mut f.shell, at);
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Program Files\\Editor\\EDIT.EXE", "\"C:\\My Documents\\notes.txt\""));
    // Open with: Notepad this once, the choice stays.
    f.shell.explore(parse_path(setup::DOCUMENTS));
    press(&mut f.shell, Key::Home);
    let items = f.shell.context_items(Place::Explorer);
    let open_with = items.iter().find(|i| i.label == "Open wit&h").expect("Open with");
    let popup::Kind::Submenu(programs) = &open_with.kind else { panic!("a submenu") };
    let notepad = programs.iter().find(|i| i.label == "Notepad").expect("Notepad among them");
    let popup::Kind::Command(command) = notepad.kind.clone() else { panic!("a command") };
    f.shell.execute(command, Place::Explorer);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    f.shell.open_path(parse_path("C:\\My Documents\\notes.txt"), 0);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\Program Files\\Editor\\EDIT.EXE");
}

/// #726, #728: a program installed into a folder named in Polish, whose
/// association its installer wrote with RegSetValueExW (`"%1"`), opens a
/// document named in Polish, Japanese and an emoji: a double-click and
/// the Run box start it with both paths whole.
#[test]
fn a_document_named_in_any_language_opens_in_a_program_in_such_a_folder() {
    let mut f = fixture("unicode-open");
    let program = "C:\\Programy\\Żółw 漢字\\notepad++.exe";
    std::fs::create_dir_all(disk(&f, "Programy/Żółw 漢字")).unwrap();
    std::fs::write(disk(&f, "Programy/Żółw 漢字/notepad++.exe"), b"MZ").unwrap();
    let classes = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes";
    crate::win32::registry::set_string(&format!("{classes}\\.txt"), "", b"Notepad++_file");
    crate::win32::registry::set_string(&format!("{classes}\\Notepad++_file\\shell\\open\\command"), "", format!("\"{program}\" \"%1\"").as_bytes());
    std::fs::create_dir_all(disk(&f, "Dane")).unwrap();
    std::fs::write(disk(&f, "Dane/Zażółć 漢字 🐢.txt"), b"hi").unwrap();
    f.shell.open_path(parse_path("C:\\Dane\\Zażółć 漢字 🐢.txt"), 0);
    let launch = f.shell.take_launch().expect("it opens");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Programy\\Żółw 漢字\\notepad++.exe", "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
    // The command line it gets: the program quoted, the document whole.
    assert_eq!(crate::shell::launch::command_line(&launch.name, &launch.arguments), "notepad++.exe \"C:\\Dane\\Zażółć 漢字 🐢.txt\"");
    // Typed in the Run box.
    run_dialog(&mut f, &format!("\"{program}\" \"C:\\Dane\\Zażółć 漢字 🐢.txt\""), Mods::default());
    let launch = f.shell.take_launch().expect("it runs");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str()), ("\\Programy\\Żółw 漢字\\notepad++.exe", "\"C:\\Dane\\Zażółć 漢字 🐢.txt\""));
    // The folder typed in the Run box opens in Explorer.
    run_dialog(&mut f, "C:\\Dane", Mods::default());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\Dane"), "{:?}", f.shell.dialog.as_ref().map(|d| d.lines.clone()));
}

#[test]
fn apps_uninstall_the_users_programs_at_once_and_everyones_with_an_administrator() {
    let mut f = fixture("uninstall");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    let hkcu = f.shell.user_hkcu();
    installed_program(&f, &format!("{hkcu}\\Software"), "Mine", "C:\\Users\\Alice\\Mine\\MINE.EXE");
    installed_program(&f, "HKEY_LOCAL_MACHINE\\SOFTWARE", "Shared", "C:\\Program Files\\Shared\\SHARED.EXE");
    f.shell.open_settings(settings::Section::Apps);
    let names: Vec<String> = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap().shown().iter().map(|a| a.name.clone()).collect();
    assert_eq!(names, ["Mine", "Shared"]);
    // Hers: it starts as she is.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.key(Key::Home, Mods::default());
    let outcome = page.key(Key::Delete, Mods::default());
    f.shell.apps_outcome(outcome);
    let launch = f.shell.take_launch().expect("runs");
    assert_eq!((launch.path.as_str(), launch.arguments.as_str(), launch.token.is_some()), ("\\Users\\Alice\\Mine\\uninstall.exe", "/S", false));
    // Everyone's: User Account Control first.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    page.key(Key::End, Mods::default());
    let outcome = page.key(Key::Delete, Mods::default());
    f.shell.apps_outcome(outcome);
    assert!(f.shell.take_launch().is_none());
    assert!(f.shell.elevation_shown().is_some());
    // The uninstaller removed its key: the page says so.
    press(&mut f.shell, Key::Char('n'));
    crate::win32::registry::delete_key("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Shared");
    f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap().read_at = None;
    f.shell.tick_settings();
    let page = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap();
    assert_eq!(page.shown().len(), 1);
    assert_eq!(page.message.as_ref().map(|m| m.0.as_str()), Some("Shared was uninstalled."));
    end_accounts();
}

#[test]
fn the_bluetooth_icon_shows_with_an_adapter_and_opens_its_page() {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Prompt, Request, Status};
    let mut f = fixture("bluetooth");
    // No adapter: no icon, and the page says so.
    bt::set_test_status(None);
    bluetooth::forget_tray();
    assert!(f.shell.bluetooth_icon_rect().is_none());
    let width = f.shell.tray_rect().width();
    f.shell.open_settings(settings::Section::Bluetooth);
    let page = f.shell.settings().unwrap().bluetooth.as_ref().expect("the page");
    assert!(!page.status.present);
    let inside = center(page.rect);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, inside);
    assert!(bt::take_test_requests().is_empty());
    f.shell.close_settings();
    // An adapter: the icon takes a slot, and opens the page.
    let mouse = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Mouse".into(), kind: DeviceKind::Mouse, ..DeviceStatus::default() };
    let status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![mouse.clone()], ..Status::default() };
    bt::set_test_status(Some(status.clone()));
    bluetooth::forget_tray();
    let icon = f.shell.bluetooth_icon_rect().expect("an adapter: the icon shows");
    assert_eq!(f.shell.tray_rect().width(), width + TRAY_SLOT);
    f.shell.pointer_move(icon.left + 4, icon.top + 4);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(bluetooth::tray_tip(), "Bluetooth: on");
    click(&mut f.shell, center(icon));
    let link = center(quick_item(&f.shell, quick::Id::Link(settings::Section::Bluetooth)));
    click(&mut f.shell, link);
    let window = f.shell.settings().expect("Settings opened");
    assert_eq!(window.section, settings::Section::Bluetooth);
    let pair = window.bluetooth.as_ref().unwrap().action_rect(0).expect("a Pair button");
    click(&mut f.shell, center(pair));
    assert_eq!(bt::take_test_requests(), [Request::Pair { address: mouse.address, le: false }]);
    // The adapter asks: the open page shows it at its next reading.
    let prompt = Prompt::Confirm { address: mouse.address, name: "Mouse".into(), passkey: 12 };
    bt::set_test_status(Some(Status { prompt: Some(prompt), ..status.clone() }));
    f.shell.settings.as_mut().unwrap().bluetooth.as_mut().unwrap().read_at = None;
    assert!(f.shell.tick_settings());
    let yes = f.shell.settings().unwrap().bluetooth.as_ref().unwrap().answer_rect(true).expect("the pairing panel");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, center(yes));
    press(&mut f.shell, Key::Escape);
    assert_eq!(bt::take_test_requests(), [Request::Answer(true), Request::Answer(false)]);
    assert!(f.shell.settings().is_some(), "Escape answered the pairing, it did not close Settings");
    bt::set_test_status(None);
    bluetooth::forget_tray();
}

#[test]
fn the_bluetooth_panel_connects_a_device_and_notices_say_when_one_comes_by_itself() {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Request, Status};
    use bt_panel::Part;
    let mut f = fixture("bt-panel");
    let keys = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Keyboard".into(), kind: DeviceKind::Keyboard, paired: true, ..DeviceStatus::default() };
    let mut status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![keys.clone()], ..Status::default() };
    let report = |status: &Status| {
        bt::set_test_status(Some(status.clone()));
        bluetooth::forget_tray();
    };
    report(&status);
    // The icon: on, nothing connected (the rune on its oval).
    assert_eq!(bluetooth::tray_icon(&status), icons::Builtin::Bluetooth);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now()), "the first look is not news");
    // The panel from the icon; Connect asks the adapter, and what the user
    // asked is no notice.
    let icon = f.shell.bluetooth_icon_rect().expect("the icon");
    click(&mut f.shell, center(icon));
    let toggle = center(quick_item(&f.shell, quick::Id::Bt(Part::Toggle(0))));
    click(&mut f.shell, toggle);
    assert_eq!(bt::take_test_requests(), [Request::Connect(keys.address)]);
    status.devices[0].connected = true;
    report(&status);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now()));
    assert_eq!(bluetooth::tray_tip(), "Bluetooth: on, Keyboard connected");
    assert_eq!(bluetooth::tray_icon(&status), icons::Builtin::BluetoothConnected);
    press(&mut f.shell, Key::Escape);
    // It goes by itself: a short notice naming it, which opens Settings.
    status.devices[0].connected = false;
    report(&status);
    assert!(f.shell.tick_bluetooth_notices(crate::shell::now() + bt_panel::ASKED_FOR));
    f.shell.tick_notice(crate::shell::now());
    let card = f.shell.notices().banners[0].notice.clone();
    assert_eq!((card.title.as_str(), card.glyph, card.seconds, card.sound, card.app.id.as_str()), ("Keyboard disconnected", icons::Builtin::Keyboard, Some(updates::NOTICE_SECONDS), false, notice::BLUETOOTH));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let rect = f.shell.banner_rect(card.id).unwrap();
    click(&mut f.shell, (rect.left + 20, rect.top + 20));
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.settings().expect("Settings").section, settings::Section::Bluetooth);
    // Settings' switch turns notices off, kept for the user.
    let switch = f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices_rect();
    assert!(f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices);
    click(&mut f.shell, center(switch));
    assert!(!f.shell.bt_notices_on());
    assert!(!f.shell.settings().unwrap().bluetooth.as_ref().unwrap().notices);
    status.devices[0].connected = true;
    report(&status);
    assert!(!f.shell.tick_bluetooth_notices(crate::shell::now() + bt_panel::ASKED_FOR));
    f.shell.tick_notice(crate::shell::now());
    assert!(f.shell.notices().banners.is_empty());
    // The same switch as Bluetooth's among the senders of notices.
    assert!(!f.shell.app_prefs(notice::BLUETOOTH).enabled);
    f.shell.set_bt_notices(true);
    bt::set_test_status(None);
    bluetooth::forget_tray();
}

#[test]
fn a_shortcut_shows_the_icon_it_names_or_its_targets() {
    let f = fixture("link-icon");
    // A 64-bit program with two icons: red first, green second.
    let mut resources = icons::tests::icon_resources(1, 1, 0xFF0000);
    resources.extend(icons::tests::icon_resources(2, 2, 0x00FF00));
    std::fs::create_dir_all(disk(&f, "Firefox")).unwrap();
    std::fs::write(disk(&f, "Firefox/firefox.exe"), crate::kernel::resources::testing::image_with(true, &resources)).unwrap();
    let target = "C:\\Firefox\\firefox.exe".to_string();
    let plain = lnk::ShellLink { target: target.clone(), ..Default::default() };
    let named = lnk::ShellLink { target: target.clone(), icon_location: target.clone(), icon_index: 1, ..Default::default() };
    // A location that is not there: the target's icon after all.
    let missing = lnk::ShellLink { target, icon_location: "C:\\gone.dll".into(), ..Default::default() };
    for (name, link, color) in [("plain", plain, 0xFF0000), ("named", named, 0x00FF00), ("missing", missing, 0xFF0000)] {
        std::fs::write(disk(&f, &format!("{name}.lnk")), lnk::write(&link)).unwrap();
        let (icon, shortcut) = f.shell.icon_for(&parse_path(&format!("\\{name}.lnk")), false, 32, 0);
        assert!(shortcut);
        assert_eq!((icon.width, icon.pixels[0]), (32, Some(color)), "{name}");
    }
}

#[test]
fn default_apps_choose_the_web_browser_links_open_with() {
    // Issue #118: Default apps had kinds of file only, no web browser.
    use crate::win32::registry;
    let mut f = fixture("default-browser");
    let hkcu = f.shell.user_hkcu();
    for (client, name, folder) in [("Firefox-1", "Firefox", "Mozilla Firefox"), ("Brave-1", "Brave", "Brave")] {
        let program = format!("C:\\Program Files\\{folder}\\{}.exe", name.to_ascii_lowercase());
        std::fs::create_dir_all(disk(&f, &format!("Program Files/{folder}"))).unwrap();
        std::fs::write(disk(&f, &program[3..].replace('\\', "/")), b"MZ").unwrap();
        let caps = format!("Software\\Clients\\StartMenuInternet\\{client}\\Capabilities");
        registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", client, caps.as_bytes());
        registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", name.as_bytes());
        for (assoc, section, class) in [("http", "URLAssociations", "URL"), ("https", "URLAssociations", "URL"), (".htm", "FileAssociations", "HTML"), (".html", "FileAssociations", "HTML")] {
            registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\{section}"), assoc, format!("{client}{class}").as_bytes());
            registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\{client}{class}\\shell\\open\\command"), "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
        }
    }
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.show_kind(apps::WEB_BROWSER);
    assert_eq!(page.kind, Some(0), "the first row");
    let kind = &page.kinds[0];
    assert_eq!(kind.current, None, "none chosen yet");
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["Brave", "Firefox"]);
    let at = center(page.choice_rect(1));
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, at);
    assert_eq!(crate::win32::userchoice::chosen(&hkcu, "https").as_deref(), Some("Firefox-1URL"));
    assert!(crate::win32::userchoice::signed(&hkcu, ".html"));
    let page = f.shell.apps_page().unwrap();
    assert_eq!(page.kinds[0].current.as_ref().map(|h| h.name.as_str()), Some("Firefox"));
    assert_eq!(page.message.as_ref().map(|(m, _)| m.as_str()), Some("Web links open with Firefox from now on."));
    // A link opens with it.
    let (program, _) = f.shell.url_handler("https://example.com/").unwrap();
    assert_eq!(program.last().map(String::as_str), Some("firefox.exe"));
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

#[test]
fn a_program_opens_a_folder_in_the_folder_window_with_its_items_selected() {
    use crate::win32::explorer::{self, Request};
    // Issue #122: `start C:\WINDOWS` in cmd (ShellExecuteEx of a folder)
    // succeeded and opened nothing.
    let mut f = fixture("open-folder");
    crate::win32::prompt::attach_host();
    assert!(explorer::ask(Request::Folder { path: "c:\\windows".into(), select: Vec::new() }));
    assert!(f.shell.poll_prompts());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"), "its own spelling");
    assert!(f.shell.foreground_explorer(), "in front, the keyboard's");
    let selected = |shell: &Shell| {
        let e = shell.explorer.as_ref().unwrap();
        let mut names: Vec<String> = e.marked.iter().map(|&i| e.entries[i].name.clone()).collect();
        if names.is_empty() {
            names.extend(e.selected.map(|i| e.entries[i].name.clone()));
        }
        names
    };
    assert!(selected(&f.shell).is_empty());
    // SHOpenFolderAndSelectItems of one file (Firefox's "Show in
    // Folder"): its folder, the file selected.
    explorer::ask(explorer::select_items("C:\\WINDOWS\\notepad.exe", &[]));
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS"));
    assert_eq!(selected(&f.shell), ["NOTEPAD.EXE"]);
    // Several items of a folder.
    explorer::ask(explorer::select_items("C:\\WINDOWS", &["C:\\WINDOWS\\NOTEPAD.EXE".into(), "MSPAINT.EXE".into()]));
    f.shell.poll_prompts();
    let mut both = selected(&f.shell);
    both.sort();
    assert_eq!(both, ["MSPAINT.EXE", "NOTEPAD.EXE"]);
    // The drive's root; then a folder that is not there changes nothing.
    explorer::ask(Request::Folder { path: "C:\\".into(), select: Vec::new() });
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    explorer::ask(Request::Folder { path: "C:\\Nowhere".into(), select: Vec::new() });
    f.shell.poll_prompts();
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\"));
    // ms-settings:defaultapps: Settings, on Default apps.
    explorer::ask(Request::Settings("defaultapps".into()));
    f.shell.poll_prompts();
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).expect("the Apps page");
    assert_eq!(page.tab, apps::Tab::Defaults);
    assert_eq!(page.kind.and_then(|k| page.kinds.get(k)).map(|k| k.ext.as_str()), Some(apps::WEB_BROWSER));
    assert_eq!(settings::section_of_page("network-proxy"), (Some(settings::Section::Network), false));
    assert_eq!(settings::section_of_page("nosuchpage"), (None, false));
    assert_eq!(volume::from_guest("D:\\setup\\x"), ["D:", "setup", "x"]);
    assert_eq!(volume::from_guest("C:\\WINDOWS"), ["WINDOWS"]);
}

#[test]
fn scheduled_tasks_start_from_the_session_when_their_time_comes() {
    // #73: a task registered with the Task Scheduler (here a logon task
    // and one asked to run now) is started as programs are, as the user
    // on the desktop (the legacy user: no accounts).
    use crate::win32::taskschd::{runner, store, task};
    let mut f = fixture("tasks");
    let mut def = task::TaskDef::default();
    def.triggers.push(task::Trigger { kind: task::LOGON, props: task::Props::default() });
    let mut action = task::Action::default();
    action.props.set("Path", Some("C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe".into()));
    action.props.set("Arguments", Some("do-task \"308046B0AF4A39CB\"".into()));
    def.actions.push(action);
    assert!(store::create_folder("\\Mozilla"));
    assert!(store::write("\\Mozilla\\Agent", &def, 0));
    // Not without a session.
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_none());
    f.shell.enable_tasks();
    f.shell.poll_prompts();
    let run = f.shell.take_launch().expect("the logon task runs");
    assert_eq!(run.path, "C:\\Program Files\\Mozilla Firefox\\default-browser-agent.exe");
    assert_eq!(run.name, "default-browser-agent.exe");
    assert_eq!(run.arguments, "do-task \"308046B0AF4A39CB\"");
    assert!(run.token.is_none(), "as the user, unelevated");
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_none(), "once per logon");
    runner::request("\\Mozilla\\Agent");
    f.shell.poll_prompts();
    assert!(f.shell.take_launch().is_some());
}

#[test]
fn the_speaker_in_the_tray_changes_the_volume_and_a_restart_keeps_it() {
    // The test's own mixer (`fixture`), at full volume.
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    let mut f = fixture("speaker");
    assert_eq!(master(), (1.0, false), "nothing kept yet: the volume as it was");
    let icon = f.shell.speaker_icon_rect().expect("the speaker shows");
    let (x, y) = center(icon);
    // Its tooltip.
    f.shell.pointer_move(x, y);
    assert_eq!(f.shell.hover_target(), Some(sound::TRAY_HOVER));
    // The wheel over it: three notches down.
    assert!(f.shell.wheel(x, y, -3));
    assert_eq!(master(), (0.94, false));
    // A click opens the quick settings above it; their slider sets the
    // volume.
    click(&mut f.shell, (x, y));
    let quick = f.shell.quick.clone().expect("the panel is open");
    assert_eq!(quick.view, quick::View::Main);
    assert!(quick.rect.bottom < f.shell.screen.1 - TASKBAR_HEIGHT);
    let item = |f: &Fixture, id: quick::Id| f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).expect("shown").rect;
    let slider = item(&f, quick::Id::Volume);
    click(&mut f.shell, (slider.left + (slider.width() - 1) / 2, slider.top + 4));
    assert!((master().0 - 0.5).abs() < 0.01, "{:?}", master());
    // The knob dragged to the left.
    f.shell.pointer_down(slider.left + (slider.width() - 1) / 2, slider.top + 4, Button::Left, false, &[]);
    f.shell.pointer_move(slider.left + (slider.width() - 1) / 5, slider.top + 4);
    f.shell.pointer_up(slider.left + (slider.width() - 1) / 5, slider.top + 4, Button::Left, false);
    assert!((master().0 - 0.2).abs() < 0.01, "{:?}", master());
    f.shell.pointer_move(slider.right, slider.top + 4);
    assert!((master().0 - 0.2).abs() < 0.01, "let go: the knob stays");
    // The speaker button mutes; the wheel over the slider unmutes.
    let at = center(item(&f, quick::Id::Mute));
    click(&mut f.shell, at);
    assert!(master().1);
    assert_eq!(sound::tray_icon(master().0, master().1), icons::Builtin::SpeakerMuted);
    assert!(f.shell.wheel(slider.left + 4, slider.top + 4, 1));
    assert!(!master().1);
    let volume = master().0;
    assert!((volume - 0.22).abs() < 0.011, "{volume}");
    // A click elsewhere closes the panel; so does the speaker again.
    click(&mut f.shell, (300, 200));
    assert!(f.shell.quick.is_none());
    click(&mut f.shell, (x, y));
    assert!(f.shell.quick.is_some());
    click(&mut f.shell, (x, y));
    assert!(f.shell.quick.is_none());
    // Escape closes it too.
    click(&mut f.shell, (x, y));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.quick.is_none());
    // The arrow by the volume: the sound page, and its link the Sound page
    // of Settings.
    click(&mut f.shell, (x, y));
    let at = center(item(&f, quick::Id::SoundMore));
    click(&mut f.shell, at);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Sound);
    let at = center(item(&f, quick::Id::Link(settings::Section::Sound)));
    click(&mut f.shell, at);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Sound));
    // Kept once it has stayed still a moment, in the registry.
    let now = crate::shell::now();
    assert_eq!(f.shell.keep_volume(now), None, "not while it may still move");
    let kept = f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    assert_eq!(kept, master());
    assert_eq!(f.shell.keep_volume(now + 2 * sound::SAVE_AFTER), None, "once");
    let percent = (volume * 100.0).round() as u32;
    assert_eq!(crate::win32::registry::query(sound::SAVED, "MasterVolume").unwrap().1, percent.to_le_bytes());
    // Muted and kept, then a restart: the mixer starts at full volume
    // again, and the desktop sets what was kept.
    crate::audio::mixer::with(|m| m.set_master(m.volume, true));
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER);
    crate::audio::mixer::with(|m| m.set_master(1.0, false));
    let _again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(master(), (percent as f32 / 100.0, true));
}

#[test]
fn each_output_keeps_its_volume_the_choice_survives_a_restart_and_the_microphone_names_who_records() {
    use crate::audio::outputs::{Kind, Output, Outputs};
    let _mixer = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    let offer = || {
        crate::audio::mixer::with(|m| {
            m.outputs = Outputs::new();
            m.set_master(1.0, false);
            m.add_output(Output::new("hda:0:14", "Speakers", "HD Audio", Kind::Speakers, true));
            m.add_output(Output::new("hda:0:21", "Headphones", "HD Audio", Kind::Headphones, true));
        })
    };
    offer();
    let mut f = fixture("outputs");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    let item = |f: &Fixture, id: quick::Id| f.shell.quick.as_ref().unwrap().items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?}")).rect;
    // The arrow by the volume: the outputs; the headphones chosen.
    click(&mut f.shell, center(speaker));
    let at = center(item(&f, quick::Id::SoundMore));
    click(&mut f.shell, at);
    let at = center(item(&f, quick::Id::Output(1)));
    click(&mut f.shell, at);
    assert_eq!(crate::audio::mixer::with(|m| m.outputs.current_id().map(str::to_owned)).as_deref(), Some("hda:0:21"));
    // Turned down there; back on the speakers, their own volume.
    let slider = item(&f, quick::Id::Volume);
    click(&mut f.shell, (slider.left + (slider.width() - 1) * 3 / 10, slider.top + 4));
    assert!((master().0 - 0.3).abs() < 0.011, "{:?}", master());
    let at = center(item(&f, quick::Id::Output(0)));
    click(&mut f.shell, at);
    assert_eq!(master(), (1.0, false));
    // Kept once still: each output's level and the one chosen.
    let now = crate::shell::now();
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    let kept = sound::kept();
    assert_eq!(kept.chosen.as_deref(), Some("hda:0:14"));
    assert!(kept.levels.iter().any(|(id, v, m)| id == "hda:0:21" && (v - 0.3).abs() < 0.011 && !m), "{kept:?}");
    // A restart: the driver offers its outputs again; the desktop sets
    // what was kept. The headphones chosen and kept, then restarted.
    let at = center(item(&f, quick::Id::Output(1)));
    click(&mut f.shell, at);
    f.shell.keep_volume(now);
    f.shell.keep_volume(now + sound::SAVE_AFTER).expect("kept");
    offer();
    let _again = Shell::new(f.shell.volume().cloned(), Vec::new());
    assert_eq!(crate::audio::mixer::with(|m| m.outputs.current_id().map(str::to_owned)).as_deref(), Some("hda:0:21"));
    assert!((master().0 - 0.3).abs() < 0.011, "the headphones at their own level: {:?}", master());
    f.shell.close_panel(false);

    // The microphone: nothing in the notification area while unused.
    let stream = crate::audio::input::with(|r| {
        r.attach_hardware("HD Audio");
        r.set_level(0.8, false);
        r.open(42, 48_000, "firefox.exe")
    });
    f.shell.tick();
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).is_none());
    // A program records: the icon shows and names it.
    crate::audio::input::with(|r| r.set_running(stream, true));
    assert!(f.shell.tick(), "the taskbar changes");
    let mic = f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).expect("the microphone shows");
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "firefox.exe is using your microphone");
    f.shell.pointer_move(center(mic).0, center(mic).1);
    assert_eq!(f.shell.hover_target(), Some(sound::MIC_HOVER));
    // Its panel: the program, a way to it, and the mute.
    click(&mut f.shell, center(mic));
    assert_eq!(f.shell.quick.as_ref().map(|q| q.view), Some(quick::View::Microphone));
    let at = center(item(&f, quick::Id::MicMute));
    click(&mut f.shell, at);
    assert!(crate::audio::input::with(|r| r.muted));
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "firefox.exe is using your microphone\nMicrophone muted");
    let at = center(item(&f, quick::Id::OpenProgram(0)));
    click(&mut f.shell, at);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.take_switch(), Some((42, 0)), "the desktop brings the program forward");
    // It stops: the icon stays while muted, and goes once unmuted.
    crate::audio::input::with(|r| r.set_running(stream, false));
    f.shell.tick();
    assert_eq!(f.shell.tray_tip(tray::TrayIcon::Microphone), "Microphone muted");
    crate::audio::input::with(|r| r.set_level(0.8, false));
    assert!(f.shell.tick());
    assert!(f.shell.tray_icon_rect_of(tray::TrayIcon::Microphone).is_none());
    // (As the other tests expect the system.)
    crate::audio::input::with(|r| {
        r.close(stream);
        r.set_level(1.0, false);
        r.detach_hardware();
    });
    crate::audio::mixer::with(|m| {
        m.outputs = Outputs::new();
        m.set_master(1.0, false);
    });
}

#[test]
fn the_system_offers_a_file_and_yes_opens_it() {
    // The report of the kernel's last stop (#28): copied to C:\OTW, and
    // offered at the next start.
    let mut f = fixture("offer-file");
    std::fs::create_dir_all(f.root.join("C/OTW")).unwrap();
    std::fs::write(f.root.join("C/OTW/CRASH.TXT"), b"OTW has stopped.").unwrap();
    let path = vec![String::from("OTW"), String::from("CRASH.TXT")];
    f.shell.offer_to_open("OTW stopped unexpectedly", "Show its report?", path.clone());
    assert_eq!(f.shell.dialog_title(), Some("OTW stopped unexpectedly"));
    let no = f.shell.dialog_button_rect("No").unwrap();
    click(&mut f.shell, center(no));
    assert_eq!(f.shell.dialog_title(), None);
    assert!(f.shell.take_launch().is_none(), "No opens nothing");
    f.shell.offer_to_open("OTW stopped unexpectedly", "Show its report?", path);
    let yes = f.shell.dialog_button_rect("Yes").unwrap();
    click(&mut f.shell, center(yes));
    let launch = f.shell.take_launch().expect("the report opens");
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(launch.arguments.contains("CRASH.TXT"), "{}", launch.arguments);
}

#[test]
fn a_program_that_stopped_working_is_told_with_one_answer_to_close_it() {
    let mut f = fixture("stopped");
    let crash = crate::win32::werfault::Crash {
        program: String::from("CRASH.EXE"),
        code: 0xC000_0005,
        address: 0x40_1234,
        place: Some(String::from("CRASH.EXE+0x1234")),
        dump: None,
        ui: true,
    };
    let (title, text) = crate::win32::werfault::dialog(&crash);
    f.shell.show_stopped(&title, &text);
    assert_eq!(f.shell.dialog_title(), Some("CRASH.EXE"));
    let lines = &f.shell.dialog.as_ref().unwrap().lines;
    assert_eq!(lines[0], "CRASH.EXE has stopped working");
    assert!(lines.iter().any(|l| l.contains("0xc0000005")), "{lines:?}");
    assert!(f.shell.dialog_button_rect("Yes").is_none());
    let close = f.shell.dialog_button_rect("Close program").expect("its one answer");
    click(&mut f.shell, center(close));
    assert_eq!(f.shell.dialog_title(), None);
    // Enter closes it too.
    f.shell.show_stopped(&title, &text);
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.dialog_title(), None);
}

/// An adapter with a mouse connected, and a cable with an address.
fn radios_and_cable() -> crate::platform::bluetooth::Status {
    use crate::platform::bluetooth::{self as bt, Address, DeviceKind, DeviceStatus, Status};
    use crate::platform::netcard::CardStatus;
    let mouse = DeviceStatus { address: Address([1, 2, 3, 4, 5, 6]), name: "Mouse".into(), kind: DeviceKind::Mouse, paired: true, connected: true, ..DeviceStatus::default() };
    let status = Status { present: true, adapter: "Intel 8087:0026".into(), powered: true, devices: vec![mouse], ..Status::default() };
    bt::set_test_status(Some(status.clone()));
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    bluetooth::forget_tray();
    network::forget_tray();
    status
}

fn no_radios() {
    crate::platform::bluetooth::set_test_status(None);
    crate::win32::netcfg::set_test_cards(None);
    bluetooth::forget_tray();
    network::forget_tray();
}

fn logo(shell: &mut Shell, ch: char, alt: bool) -> bool {
    shell.key(Key::Char(ch), Mods { logo: true, alt, ..Mods::default() })
}

fn quick_item(shell: &Shell, id: quick::Id) -> Rect {
    shell.quick.as_ref().expect("a panel is open").items().into_iter().find(|i| i.id == id).unwrap_or_else(|| panic!("{id:?} shown")).rect
}

#[test]
fn each_tray_icon_opens_its_panel_one_at_a_time_right_aligned_and_closing_as_windows_does() {
    let mut f = fixture("tray-panels");
    radios_and_cable();
    let network = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).expect("a card: the network icon");
    let bluetooth = f.shell.tray_icon_rect_of(tray::TrayIcon::Bluetooth).expect("an adapter: its icon");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    let clock = f.shell.tray_icon_rect_of(tray::TrayIcon::Clock).expect("the clock");
    // The network icon: the quick settings' network list, right-aligned
    // to the icon, above the taskbar.
    click(&mut f.shell, center(network));
    let quick = f.shell.quick.as_ref().expect("open");
    assert_eq!(quick.view, quick::View::Network);
    assert_eq!(quick.rect.right, network.right + panel::MARGIN);
    assert_eq!(quick.rect.bottom, 700 - TASKBAR_HEIGHT - panel::MARGIN);
    assert!(quick.items().iter().any(|i| i.name == "Ethernet" && i.state == "Connected"));
    // The Bluetooth icon: that panel instead, the other gone.
    click(&mut f.shell, center(bluetooth));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Bluetooth);
    // Its second click closes it.
    click(&mut f.shell, center(bluetooth));
    assert!(f.shell.quick.is_none());
    // The clock: its own panel; a click on the desktop closes it.
    click(&mut f.shell, center(clock));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Clock);
    assert!(f.shell.quick.as_ref().unwrap().rect.right <= 1024 - panel::MARGIN);
    click(&mut f.shell, (300, 200));
    assert!(f.shell.quick.is_none());
    // The speaker: the quick settings, with the tiles the computer has.
    click(&mut f.shell, center(speaker));
    let ids: Vec<_> = f.shell.quick.as_ref().unwrap().items().iter().map(|i| i.id).collect();
    for id in [quick::Id::Tile(quick::Tile::Network), quick::Id::Tile(quick::Tile::Bluetooth), quick::Id::Tile(quick::Tile::Airplane), quick::Id::Volume, quick::Id::AllSettings] {
        assert!(ids.contains(&id), "{id:?} in {ids:?}");
    }
    // Opening the Menu button's menu closes it.
    let start = center(f.shell.start_rect());
    click(&mut f.shell, start);
    assert!(f.shell.quick.is_none() && f.shell.menu_open());
    press(&mut f.shell, Key::Escape);
    // The right button: the icon's Settings page.
    right_click(&mut f.shell, center(bluetooth));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Bluetooth));
    // The gear: Settings at its start.
    f.shell.close_settings();
    click(&mut f.shell, center(speaker));
    let gear = center(quick_item(&f.shell, quick::Id::AllSettings));
    click(&mut f.shell, gear);
    assert!(f.shell.quick.is_none() && f.shell.settings().is_some());
    // Painted over everything, with each page.
    let mut surface = Surface::new(1024, 700, 24);
    for icon in [network, bluetooth, speaker, clock] {
        click(&mut f.shell, center(icon));
        f.shell.paint(&mut surface, Layer::Top, &[]);
        let r = f.shell.quick.as_ref().unwrap().rect;
        assert_eq!(surface.get(r.left + r.width() / 2, r.top), Some(theme::border()), "the panel's outline is drawn");
    }
    no_radios();
}

#[test]
fn the_keyboard_alone_opens_every_panel_moves_in_it_and_gives_the_focus_back() {
    let mut f = fixture("tray-keys");
    radios_and_cable();
    // Win+A: the quick settings, the first tile focused and spoken.
    assert!(logo(&mut f.shell, 'a', false));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Main);
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Network, button, Connected"));
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.spoken().as_deref(), Some("Bluetooth, toggle button, On, 1 connected"));
    // Space turns the radio off: asked, and "Turning off…" until it is.
    press(&mut f.shell, Key::Char(' '));
    assert_eq!(crate::platform::bluetooth::take_test_requests(), [crate::platform::bluetooth::Request::Power(false)]);
    assert_eq!(f.shell.spoken().as_deref(), Some("Bluetooth, toggle button, Turning off…, unavailable"));
    // Win+A again closes it, and the keyboard is the program's again.
    assert!(logo(&mut f.shell, 'A', false));
    assert!(f.shell.quick.is_none());
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    // Win+Alt+D: the clock's panel, and again to close.
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Clock);
    assert!(logo(&mut f.shell, 'd', true));
    assert!(f.shell.quick.is_none());
    // Win+B: the first icon, its tip spoken; the arrows move along.
    assert!(logo(&mut f.shell, 'b', false));
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Network));
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Ethernet, connected (10.0.2.15), notification area icon"));
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bluetooth));
    // Enter opens its panel with the focus in it; Esc closes it and the
    // focus is back on the icon; Esc again leaves the notification area.
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Bluetooth);
    assert_eq!(f.shell.spoken().as_deref(), Some("Back to quick settings, back button"));
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bluetooth));
    press(&mut f.shell, Key::End);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bell), "the bell is last");
    // Enter on the bell opens the notification centre, Esc comes back.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.centre().is_some());
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.centre().is_none());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Bell));
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Clock));
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.tray_focus, None);
    assert!(!f.shell.wants_keyboard());
    // The focused icon is painted with its ring.
    logo(&mut f.shell, 'b', false);
    let icon = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).unwrap();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(icon.left - 3, icon.top + 8), Some(theme::ring()));
    // The logo key alone closes it all and opens the Menu button's menu.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.quick.is_some());
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.quick.is_none() && f.shell.tray_focus.is_none() && f.shell.menu_open());
    // A click anywhere ends Win+B.
    press(&mut f.shell, Key::Escape);
    logo(&mut f.shell, 'b', false);
    click(&mut f.shell, (300, 200));
    assert_eq!(f.shell.tray_focus, None);
    no_radios();
}

#[test]
fn airplane_mode_turns_bluetooth_off_and_back_and_is_kept_in_the_users_profile() {
    use crate::platform::bluetooth::{self as bt, Request, Status};
    let mut f = fixture("airplane");
    let status = radios_and_cable();
    logo(&mut f.shell, 'a', false);
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::Airplane));
    click(&mut f.shell, center(tile));
    assert_eq!(bt::take_test_requests(), [Request::Power(false)]);
    assert_eq!(f.shell.airplane_saved(), (true, true));
    let spoken: Vec<_> = f.shell.quick.as_ref().unwrap().items().iter().map(panel::describe).collect();
    assert!(spoken.contains(&"Airplane mode, toggle button, On".to_owned()), "{spoken:?}");
    // The adapter follows.
    bt::set_test_status(Some(Status { powered: false, ..status.clone() }));
    // A restart: still on, from the registry.
    let mut again = Shell::new(f.shell.volume().cloned(), Vec::new());
    again.set_screen(1024, 700);
    assert_eq!(again.airplane_saved(), (true, true));
    logo(&mut again, 'a', false);
    let tile = quick_item(&again, quick::Id::Tile(quick::Tile::Airplane));
    click(&mut again, center(tile));
    assert_eq!(bt::take_test_requests(), [Request::Power(true)], "back as it was");
    assert_eq!(again.airplane_saved(), (false, false));
    no_radios();
}

#[test]
fn panels_follow_the_users_scale_and_stay_on_small_screens() {
    let mut f = fixture("panel-scale");
    radios_and_cable();
    logo(&mut f.shell, 'a', false);
    let normal = f.shell.quick.as_ref().unwrap().rect;
    press(&mut f.shell, Key::Escape);
    let desktop = format!("{}\\Control Panel\\Desktop", Token::legacy().hkcu().join("\\"));
    crate::win32::registry::set(&desktop, "LogPixels", 4, &144u32.to_le_bytes());
    logo(&mut f.shell, 'a', false);
    let large = f.shell.quick.as_ref().unwrap().rect;
    assert_eq!(large.width(), normal.width() * 3 / 2);
    assert_eq!(large.bottom, 700 - TASKBAR_HEIGHT - panel::Scale(150).px(panel::MARGIN));
    // A small screen at 200 %: still all on it.
    crate::win32::registry::set(&desktop, "LogPixels", 4, &192u32.to_le_bytes());
    f.shell.set_screen(640, 480);
    assert!(f.shell.quick.is_none(), "a new screen closes the panel");
    for (ch, alt) in [('a', false), ('d', true)] {
        logo(&mut f.shell, ch, alt);
        let r = f.shell.quick.as_ref().unwrap().rect;
        assert!(r.left >= 0 && r.right <= 640 && r.top >= 0 && r.bottom <= 480 - TASKBAR_HEIGHT, "{r:?}");
        press(&mut f.shell, Key::Escape);
    }
    crate::win32::registry::delete_value(&desktop, "LogPixels");
    no_radios();
}

// ── What a logon starts (#547) ──────────────────────────────────────────

const RUN_KEY: &str = "Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_ONCE_KEY: &str = "Microsoft\\Windows\\CurrentVersion\\RunOnce";

/// A program (no PE: needs no elevation) at `C:\Apps\NAME`.
fn startup_program(f: &Fixture, name: &str) {
    std::fs::create_dir_all(disk(f, "Apps")).unwrap();
    std::fs::write(disk(f, &format!("Apps/{name}")), b"MZ").unwrap();
}

/// What the shell asks the host to start now, in order: (file, arguments, elevated).
fn launches(f: &mut Fixture) -> Vec<(String, String, bool)> {
    f.shell.poll_prompts();
    std::iter::from_fn(|| f.shell.take_launch())
        .map(|l| (l.path.rsplit('\\').next().unwrap_or_default().to_string(), l.arguments, l.token.is_some_and(|t| t.elevated)))
        .collect()
}

fn files(list: &[(String, String, bool)]) -> Vec<&str> {
    list.iter().map(|l| l.0.as_str()).collect()
}

/// Alice (an administrator) and Bob (a standard user); Bob is on, startup
/// on, no startup delay. Everything a logon starts is set up: HKLM's
/// RunOnce and Run (both views), Bob's Run and RunOnce, a shortcut in his
/// Startup folder and a program in everyone's.
fn startup_fixture(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    for name in ["finish.exe", "agent.exe", "old.exe", "sync.exe", "welcome.exe", "tray.exe", "notes.exe", "everyone.exe"] {
        startup_program(&f, name);
    }
    use crate::win32::registry;
    registry::set("HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize", "StartupDelayInMSec", 4, &0u32.to_le_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish", b"C:\\Apps\\finish.exe /done");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_KEY}"), "Agent", b"\"C:\\Apps\\agent.exe\" /tray");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\{RUN_KEY}"), "Old", b"C:\\Apps\\old.exe");
    std::fs::create_dir_all(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup")).unwrap();
    std::fs::write(disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup/everyone.exe"), b"MZ").unwrap();
    f.shell.enable_startup();
    // Alice's logon ran first: what it started is done with.
    launches(&mut f);
    // HKLM's RunOnce is set again for Bob's logon.
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish", b"C:\\Apps\\finish.exe /done");
    log_on_as(&mut f, 1, "pw");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_KEY}"), "Sync", b"%SystemDrive%\\Apps\\sync.exe -min");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "Welcome", b"C:\\Apps\\welcome.exe");
    registry::set_string(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "!Retry", b"C:\\Apps\\missing.exe");
    let startup = disk(&f, "Users/Bob/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/Startup");
    std::fs::create_dir_all(&startup).unwrap();
    let link = lnk::ShellLink { target: "C:\\Apps\\notes.exe".into(), arguments: "/hidden".into(), ..Default::default() };
    std::fs::write(startup.join("Notes.lnk"), lnk::write(&link)).unwrap();
    std::fs::write(startup.join("desktop.ini"), b"[.ShellClassInfo]").unwrap();
    f
}

#[test]
fn a_logon_starts_the_run_keys_and_startup_folders_in_explorers_order_once() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-order");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    let started = launches(&mut f);
    // No HKLM RunOnce for a standard user; HKLM's Run (both views), his
    // Run, his RunOnce, everyone's Startup folder, his: all unelevated.
    assert_eq!(files(&started), ["agent.exe", "old.exe", "sync.exe", "welcome.exe", "everyone.exe", "notes.exe"]);
    assert!(started.iter().all(|l| !l.2), "as the user, unelevated");
    assert_eq!(started[0].1, "/tray");
    assert_eq!(started[2].1, "-min");
    assert_eq!(started[5].1, "/hidden", "the shortcut's arguments");
    // RunOnce: his is gone; the `!` one that could not run stays; HKLM's waits for an administrator.
    assert!(registry::query(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "Welcome").is_none());
    assert!(registry::query(&format!("{hkcu}\\Software\\{RUN_ONCE_KEY}"), "!Retry").is_some());
    assert!(registry::query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish").is_some());
    // On the drive at once: a restart (or the power going) does not run
    // RunOnce again.
    let saved = std::fs::read_to_string(disk(&f, "WINDOWS/REGISTRY.REG")).unwrap();
    assert!(saved.contains("\"Sync\"") && !saved.contains("welcome.exe"));
    // Once per logon: more time, and unlocking, start nothing again.
    assert!(launches(&mut f).is_empty());
    f.shell.lock();
    type_text(&mut f.shell, "pw");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.login_shown());
    assert!(launches(&mut f).is_empty(), "unlocking is no logon");
    // A new logon starts the Run keys and folders again, not RunOnce.
    log_on_as(&mut f, 1, "pw");
    assert_eq!(files(&launches(&mut f)), ["agent.exe", "old.exe", "sync.exe", "everyone.exe", "notes.exe"]);
    end_accounts();
}

#[test]
fn a_batch_file_in_a_startup_folder_runs_in_the_command_interpreter() {
    // #604: NET.CMD in everyone's Startup folder was skipped ("cannot
    // find"): nothing is associated with .cmd. Windows runs it, and a
    // shortcut's .bat with its arguments, with `%ComSpec% /c`.
    let mut f = startup_fixture("startup-batch");
    std::fs::create_dir_all(disk(&f, "WINDOWS/SYSTEM")).unwrap();
    std::fs::write(disk(&f, "WINDOWS/SYSTEM/CMD.EXE"), b"MZ").unwrap();
    let everyone = disk(&f, "ProgramData/Microsoft/Windows/Start Menu/Programs/Startup");
    std::fs::write(everyone.join("NET.CMD"), b"@echo off\r\n").unwrap();
    std::fs::write(disk(&f, "Apps/sync.bat"), b"@echo off\r\n").unwrap();
    let link = lnk::ShellLink { target: "C:\\Apps\\sync.bat".into(), arguments: "/quiet".into(), ..Default::default() };
    std::fs::write(everyone.join("Sync.lnk"), lnk::write(&link)).unwrap();
    let mut started: Vec<_> = launches(&mut f).into_iter().filter(|l| l.0 == "CMD.EXE").collect();
    started.sort();
    assert_eq!(
        started,
        [
            ("CMD.EXE".to_string(), "/c \"\"C:\\Apps\\sync.bat\" /quiet\"".to_string(), false),
            ("CMD.EXE".to_string(), "/c \"\"C:\\ProgramData\\Microsoft\\Windows\\Start Menu\\Programs\\Startup\\NET.CMD\"\"".to_string(), false),
        ]
    );
    end_accounts();
}

#[test]
fn an_administrators_logon_runs_hklm_runonce_elevated_first_and_deletes_it() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-admin");
    log_on_as(&mut f, 0, "secret");
    let started = launches(&mut f);
    assert_eq!(files(&started)[..4], ["finish.exe", "agent.exe", "old.exe", "everyone.exe"]);
    assert_eq!(started[0], ("finish.exe".to_string(), "/done".to_string(), true), "with her full rights");
    assert!(started[1..].iter().all(|l| !l.2));
    assert!(registry::query(&format!("HKEY_LOCAL_MACHINE\\SOFTWARE\\{RUN_ONCE_KEY}"), "Finish").is_none());
    end_accounts();
}

#[test]
fn a_startup_program_that_needs_an_administrator_is_skipped_not_asked_for() {
    let mut f = startup_fixture("startup-elevation");
    admin_program(&f, "Apps/agent.exe");
    let started = launches(&mut f);
    assert!(!files(&started).contains(&"agent.exe"));
    assert!(files(&started).contains(&"old.exe"));
    assert!(f.shell.elevation_shown().is_none(), "no prompt at logon");
    end_accounts();
}

#[test]
fn startup_programs_wait_for_the_startup_delay() {
    use crate::win32::registry;
    let mut f = startup_fixture("startup-delay");
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    registry::set(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Serialize"), "StartupDelayInMSec", 4, &150u32.to_le_bytes());
    assert!(launches(&mut f).is_empty(), "not yet");
    super::test_time::pass(std::time::Duration::from_millis(149));
    assert!(launches(&mut f).is_empty(), "nor a millisecond before it is over");
    super::test_time::pass(std::time::Duration::from_millis(1));
    assert_eq!(launches(&mut f).len(), 6);
    end_accounts();
}

#[test]
fn the_startup_page_switches_programs_off_and_everyones_takes_an_administrator() {
    use crate::win32::registry;
    use crate::win32::explorer::{self, Request};
    let mut f = startup_fixture("startup-page");
    launches(&mut f);
    let hkcu = f.shell.user().unwrap().hkcu().join("\\");
    // ms-settings:startupapps: Settings, on Startup apps.
    crate::win32::prompt::attach_host();
    explorer::ask(Request::Settings("startupapps".into()));
    f.shell.poll_prompts();
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).expect("the Apps page");
    assert_eq!(page.tab, apps::Tab::Startup);
    let names: Vec<String> = page.startup.iter().map(|(e, _)| e.display_name()).collect();
    assert_eq!(names, ["Agent", "Old", "Sync", "everyone", "Notes"], "no RunOnce");
    assert!(page.startup.iter().all(|(_, on)| *on));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let switch = |f: &Fixture, name: &str| {
        let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).unwrap();
        let i = page.startup.iter().position(|(e, _)| e.display_name() == name).unwrap();
        center(page.starter_switch_rect(i).unwrap())
    };
    // His own: at once, in his StartupApproved.
    let at = switch(&f, "Sync");
    click(&mut f.shell, at);
    let value = registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"), "Sync").unwrap();
    assert_eq!((value.0, value.1[0], value.1.len()), (3, 3, 12));
    assert!(std::fs::read_to_string(disk(&f, "WINDOWS/REGISTRY.REG")).unwrap().contains("StartupApproved\\Run]"), "saved at once");
    let at = switch(&f, "Notes");
    click(&mut f.shell, at);
    assert!(registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder"), "Notes.lnk").is_some());
    let page = f.shell.settings.as_ref().and_then(|w| w.apps.as_ref()).unwrap();
    assert!(page.startup.iter().any(|(e, on)| e.display_name() == "Sync" && !on));
    // Everyone's: an administrator's password first.
    let at = switch(&f, "Old");
    click(&mut f.shell, at);
    let machine = "HKEY_LOCAL_MACHINE\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32";
    assert!(registry::query(machine, "Old").is_none(), "not before an administrator agrees");
    assert_eq!(f.shell.elevation_shown().expect("asked").mode, elevate::Mode::Credentials);
    type_text(&mut f.shell, "secret");
    press(&mut f.shell, Key::Enter);
    assert_eq!(registry::query(machine, "Old").unwrap().1[0], 3);
    // His next logon starts what is still on.
    log_on_as(&mut f, 1, "pw");
    assert_eq!(files(&launches(&mut f)), ["agent.exe", "everyone.exe"]);
    // Switched on again from the keyboard: Space on the chosen row.
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.apps_page().unwrap();
    page.tab = apps::Tab::Startup;
    let i = page.startup.iter().position(|(e, _)| e.display_name() == "Sync").unwrap();
    page.starter = Some(i);
    let outcome = page.key(Key::Char(' '), Mods::default());
    f.shell.apps_outcome(outcome);
    assert_eq!(registry::query(&format!("{hkcu}\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run"), "Sync").unwrap().1[0], 2);
    // The Menu's search finds the page.
    f.shell.close_settings();
    press(&mut f.shell, Key::Logo);
    type_text(&mut f.shell, "startup ap");
    assert_eq!(f.shell.menu.as_ref().unwrap().menu.hot_label(), Some("Startup apps"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.apps_page().map(|p| p.tab), Some(apps::Tab::Startup));
    end_accounts();
}

#[test]
fn the_taskbar_clock_is_painted_again_at_once_when_the_time_the_zone_or_the_users_choice_changes() {
    use crate::win32::clock::{self, zone};
    let f = fixture("clock-changes");
    zone::save(&zone::utc());
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(!f.shell.clock_changed(), "just painted");
    // Another zone: at once, not at the next minute.
    zone::save(&zone::find("Tokyo Standard Time").unwrap());
    assert!(f.shell.clock_changed());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert!(!f.shell.clock_changed());
    // The clock set an hour on (the minute's number the same): at once.
    let before = clock::now_us();
    clock::set_now_us(before + 3_600_000_000);
    assert!(f.shell.clock_changed());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    clock::set_now_us(before);
    assert!(f.shell.clock_changed(), "and back");
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // The user's choices: the date off makes the clock narrower; seconds
    // on, wider again and painted every second.
    let wide = f.shell.clock_rect().width();
    clock_prefs(Prefs { date: false, ..Prefs::default() });
    assert!(f.shell.clock_changed());
    assert!(f.shell.clock_rect().width() < wide);
    let narrow = f.shell.clock_rect().width();
    clock_prefs(Prefs { date: false, seconds: true, ..Prefs::default() });
    assert!(f.shell.clock_changed());
    assert!(f.shell.clock_rect().width() > narrow);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    clock_prefs(Prefs::default());
    zone::save(&zone::utc());
}

use super::clock::{OtherClock, Prefs};

fn clock_prefs(prefs: Prefs) {
    prefs.save("HKEY_USERS\\.DEFAULT");
}

#[test]
fn the_clocks_calendar_marks_the_public_holidays_once_they_are_turned_on() {
    use crate::win32::clock::{calendar::Date, holidays, zone};
    let mut f = fixture("clock-holidays");
    zone::save(&zone::find("Pacific Standard Time").unwrap());
    // Off by default.
    clock_prefs(Prefs::default());
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().snap.clock.holidays, None);
    press(&mut f.shell, Key::Escape);
    // On: the time zone's country's (the US), each day named with its
    // holiday, a year's worth of months.
    clock_prefs(Prefs { holidays: true, ..Prefs::default() });
    assert!(logo(&mut f.shell, 'd', true));
    assert_eq!(f.shell.quick.as_ref().unwrap().snap.clock.holidays.as_deref(), Some("US"));
    let mut marked = 0;
    for _ in 0..12 {
        let quick = f.shell.quick.as_ref().unwrap();
        for item in quick.items() {
            let quick::Id::Clock(super::clock::Part::Day(days)) = item.id else { continue };
            let holiday = holidays::on("US", Date::from_days(days));
            if let Some(name) = &holiday {
                assert!(item.name.ends_with(&format!(", {name}")), "{}", item.name);
                marked += 1;
            } else {
                assert_eq!(item.name.matches(", ").count(), 1, "{}", item.name);
            }
        }
        press(&mut f.shell, Key::PageDown);
    }
    assert!(marked >= 11, "{marked}");
    clock_prefs(Prefs::default());
    zone::save(&zone::utc());
}

#[test]
fn the_clock_shows_other_clocks_and_its_calendar_works_by_keys_wheel_and_shift_click() {
    use crate::win32::clock::{calendar::Date, zone};
    let mut f = fixture("clock-panel");
    zone::save(&zone::utc());
    clock_prefs(Prefs { week_numbers: true, clocks: vec![OtherClock { name: "Tokyo".into(), zone: "Tokyo Standard Time".into() }], ..Prefs::default() });
    // The tip: the date, then the other clock, a line each; spoken with
    // commas.
    let tip = f.shell.tray_tip(tray::TrayIcon::Clock);
    let lines: Vec<&str> = tip.lines().collect();
    assert_eq!(lines.len(), 2, "{tip}");
    assert!(lines[1].starts_with("Tokyo: ") && lines[1].ends_with(", 9 hours ahead"), "{tip}");
    f.shell.tray_focus = Some(tray::TrayIcon::Clock);
    assert!(f.shell.spoken().unwrap().contains(", Tokyo: "));
    f.shell.tray_focus = None;
    // Hovering the clock shows the tip in two lines.
    let mut surface = Surface::new(1024, 700, 24);
    let clock = f.shell.clock_rect();
    f.shell.pointer_move(clock.left + 10, clock.top + 5);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // Win+Alt+D: today, with the keyboard.
    assert!(logo(&mut f.shell, 'd', true));
    let today = Date::of_system(&crate::win32::clock::local_now());
    assert!(f.shell.spoken().unwrap().ends_with(", today"), "{:?}", f.shell.spoken());
    let quick = f.shell.quick.as_ref().unwrap();
    assert!(quick.items().iter().any(|i| i.id == quick::Id::Clock(super::clock::Part::Other(0)) && i.state.ends_with("9 hours ahead")));
    assert_eq!(quick.items().iter().filter(|i| matches!(i.id, quick::Id::Clock(super::clock::Part::Week(_)))).count(), 6, "week numbers");
    press(&mut f.shell, Key::Right);
    assert!(f.shell.spoken().unwrap().ends_with(", tomorrow"), "{:?}", f.shell.spoken());
    // Page Down: the month after; the wheel up: back.
    press(&mut f.shell, Key::PageDown);
    let title = |shell: &Shell| shell.quick.as_ref().unwrap().calendar.shown;
    assert_eq!(title(&f.shell), today.add_days(1).add_months(1).first_of_month());
    let r = f.shell.quick.as_ref().unwrap().rect;
    assert!(f.shell.wheel(r.left + 30, r.bottom - 120, 1));
    assert_eq!(title(&f.shell), today.add_days(1).first_of_month());
    // Shift+click: a range from the day chosen.
    let target = today.add_days(1).first_of_month();
    let cell = quick_item(&f.shell, quick::Id::Clock(super::clock::Part::Day(target.days())));
    f.shell.set_modifiers(Mods { shift: true, ..Mods::default() });
    click(&mut f.shell, center(cell));
    f.shell.set_modifiers(Mods::default());
    assert!(f.shell.quick.as_ref().unwrap().calendar.range().is_some());
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // The link: Date and time settings, the panel closed.
    let link = quick_item(&f.shell, quick::Id::Link(settings::Section::DateTime));
    click(&mut f.shell, center(link));
    assert!(f.shell.quick.is_none());
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::DateTime));
    clock_prefs(Prefs::default());
}

// ── Programs' notification-area icons (#556) ──────────────────────────────

fn program_icon(tip: &str, own_tip: bool) -> TrayItem {
    TrayItem { icon: None, tip: tip.into(), own_tip, ..TrayItem::default() }
}

#[test]
fn the_keyboard_on_a_programs_icon_is_its_key_select_and_context_menu() {
    let mut f = fixture("tray-program-keys");
    f.shell.set_tray(vec![program_icon("Player", false), program_icon("Chat", false)]);
    let second = center(f.shell.tray_icon_rect(1));
    // NIM_SETFOCUS (or Win+B and the arrows): the keyboard on the icon.
    assert!(f.shell.focus_program_icon(1));
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Chat, notification area icon"));
    // Enter: its program's NIN_KEYSELECT, at the icon; the keyboard goes
    // to the program (its menu).
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::KeySelect, second)]);
    assert_eq!(f.shell.tray_focus, None);
    // Space too; the menu key and Shift+F10: WM_CONTEXTMENU.
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::Char(' '));
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::Apps);
    f.shell.focus_program_icon(0);
    f.shell.key(Key::F10, Mods { shift: true, ..Mods::default() });
    let first = center(f.shell.tray_icon_rect(0));
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::KeySelect, first), (0, TrayEvent::ContextKey, first), (0, TrayEvent::ContextKey, first)]);
    // F10 alone is not the menu key.
    f.shell.focus_program_icon(0);
    press(&mut f.shell, Key::F10);
    assert!(f.shell.take_tray_events().is_empty());
    // Win+B reaches the programs' icons with the arrows.
    press(&mut f.shell, Key::Escape);
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::End);
    press(&mut f.shell, Key::Left);
    press(&mut f.shell, Key::Left);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Program(1)));
    // An icon that went: no focus on it.
    f.shell.set_tray(vec![program_icon("Player", false)]);
    assert_eq!(f.shell.tray_focus, None);
    assert!(!f.shell.focus_program_icon(1));
}

#[test]
fn the_pointer_over_a_programs_icon_moves_and_opens_its_own_popup() {
    let mut f = fixture("tray-program-hover");
    f.shell.set_tray(vec![program_icon("Shell's tip", false), program_icon("Own tip", true)]);
    let (a, b) = (center(f.shell.tray_icon_rect(0)), center(f.shell.tray_icon_rect(1)));
    // Over the first: WM_MOUSEMOVE only (the shell shows its tip).
    f.shell.pointer_move(a.0, a.1);
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::Move, a)]);
    // Onto the one that draws its own: NIN_POPUPOPEN, then the move.
    f.shell.pointer_move(b.0, b.1);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupOpen, b), (1, TrayEvent::Move, b)]);
    // ... and no tip of the shell's over it.
    // (Sampled below the tip's text line: the box's own colour.)
    let tray = f.shell.tray_rect();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_ne!(surface.get(b.0, tray.top - 10), Some(theme::raised()), "no tooltip");
    // Off it: NIN_POPUPCLOSE.
    f.shell.pointer_move(300, 300);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupClose, (300, 300))]);
    // Over the first again: its tip is the shell's.
    f.shell.pointer_move(a.0, a.1);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "tooltip");
    // Clicked, its tip goes (the program's menu shows instead) until the
    // pointer leaves the icon.
    f.shell.pointer_down(a.0, a.1, Button::Right, false, &[]);
    f.shell.pointer_up(a.0, a.1, Button::Right, false);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_ne!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "no tooltip after the click");
    f.shell.pointer_move(300, 300);
    f.shell.pointer_move(a.0, a.1);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(a.0, tray.top - 10), Some(theme::raised()), "back once the pointer came again");
}

#[test]
fn a_programs_notice_shows_and_says_how_it_ended() {
    use std::time::Duration;
    let mut f = fixture("tray-notice");
    let now = crate::shell::now();
    let balloon = |token: u64, title: &str, text: &str| notifications::balloon_notice("CHAT.EXE", token, title, text, 0, None);
    f.shell.show_notice(balloon(1, "Download done", "file.zip is ready"), None);
    // Shown at the next tick, painted above the taskbar.
    assert!(f.shell.tick_notice(now));
    assert_eq!(f.shell.take_notice_events(), [(1, notice::Event::Shown)]);
    let id = f.shell.notices().banners[0].notice.id;
    let rect = f.shell.banner_rect(id).unwrap();
    assert_eq!(rect.bottom, 700 - TASKBAR_HEIGHT - 8);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    assert_eq!(surface.get(rect.left + 30, rect.bottom - 4), Some(theme::surface()));
    // A click on it: clicked.
    let outcome = f.shell.pointer_down(rect.left + 100, rect.top + 40, Button::Left, false, &[]);
    assert_eq!(outcome, PointerOutcome::Handled);
    assert_eq!(f.shell.take_notice_events(), [(1, notice::Event::Clicked)]);
    assert!(f.shell.notices().banners.is_empty());
    // Its time up: timed out; the right button dismisses one the same way.
    f.shell.show_notice(balloon(2, "", "Text only"), None);
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(notice::DEFAULT_SECONDS - 1)));
    assert!(f.shell.tick_notice(now + Duration::from_secs(notice::DEFAULT_SECONDS)));
    assert_eq!(f.shell.take_notice_events(), [(2, notice::Event::Shown), (2, notice::Event::TimedOut)]);
    f.shell.show_notice(balloon(3, "", "Right"), None);
    f.shell.tick_notice(now);
    f.shell.pointer_down(rect.left + 100, rect.top + 30, Button::Right, false, &[]);
    assert_eq!(f.shell.take_notice_events(), [(3, notice::Event::Shown), (3, notice::Event::Closed)]);
    // A newer one of its icon replaces it on the screen; taken back, it is
    // hidden.
    f.shell.show_notice(balloon(4, "", "Four"), None);
    f.shell.show_notice(balloon(5, "", "Five"), Some(4));
    assert!(f.shell.hide_notice(5));
    assert_eq!(f.shell.take_notice_events(), [(4, notice::Event::Hidden), (5, notice::Event::Hidden), (5, notice::Event::Forgotten)]);
    // Those that timed out and the replaced one are in the list to read.
    let titles: Vec<String> = f.shell.notices().list.iter().map(|n| n.lines().0.to_owned()).collect();
    assert_eq!(titles, ["Four", "Right", "Text only"]);
}

#[test]
fn the_program_icons_slots_say_where_each_icon_is_and_a_new_one_goes_beside_the_clock() {
    let mut f = fixture("tray-program-slots");
    for count in 0..4 {
        let slots = f.shell.program_icon_slots();
        // Where the taskbar shows each of `count` icons.
        let shown = f.shell.program_icon_rects();
        assert_eq!(shown, (0..count).map(|i| slots.rect(i, count)).collect::<Vec<_>>(), "{count} icons");
        // One more: last, where the slots said it would be (#564).
        f.shell.set_tray((0..=count).map(|i| program_icon(&format!("{i}"), false)).collect());
        assert_eq!(f.shell.program_icon_rects().last(), Some(&slots.rect(count, count + 1)), "the icon after {count}");
        assert_eq!(f.shell.program_icon_slots(), slots, "the last slot stays beside the clock");
        // The clock, then the bell (#499), right of the last slot.
        let bell = f.shell.bell_rect().expect("the bell");
        assert!(slots.rect(count, count + 1).right <= f.shell.clock_rect().left && f.shell.clock_rect().right <= bell.left, "{count} icons");
    }
}

/// The tests of the bridge publish where the icons are (one list for
/// the process): one at a time.
static TRAY_PLACED: ::std::sync::Mutex<()> = ::std::sync::Mutex::new(());

#[test]
fn the_bridge_gathers_programs_icons_and_routes_what_the_user_does_back() {
    use crate::win32::notifyicon::{self, Balloon, TrayIcon, TrayInput};
    use tray_bridge::{Bridge, Delivery, Owner};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-bridge");
    let mut player = crate::win32::GuiState::default();
    player.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "Player".into(), ..TrayIcon::default() });
    player.tray.push(TrayIcon { hwnd: 0x100, id: 2, tip: "Hidden".into(), hidden: true, ..TrayIcon::default() });
    let mut chat = crate::win32::GuiState::default();
    chat.tray.push(TrayIcon { hwnd: 0x200, id: 7, callback: 0x8002, version: 4, tip: "Chat".into(), guid: Some([9; 16]), ..TrayIcon::default() });
    chat.tray_requests.balloons.push(Balloon { hwnd: 0x200, id: 7, title: "New message".into(), text: "Hi".into(), flags: 0 });
    chat.tray_requests.focus = Some((0x200, 7));
    let mut bridge = Bridge::default();
    let programs = vec![(10, 0), (20, 3)];
    assert!(bridge.stale(&programs));
    bridge.begin(programs.clone());
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.stale(&programs));
    // Shown: both, not the hidden one; the chat's own tip; its balloon a
    // notice; the keyboard on its icon (NIM_SETFOCUS).
    assert_eq!(f.shell.tray.iter().map(|t| (t.tip.as_str(), t.own_tip)).collect::<Vec<_>>(), [("Player", false), ("Chat", true)]);
    let chat_owner = Owner { program: 20, pid: 0x2000, hwnd: 0x200, id: 7 };
    assert_eq!(bridge.owner(1), Some(chat_owner));
    let waiting = |shell: &Shell| shell.notices().waiting.back().map(|(n, ..)| (n.app.name.clone(), n.text.clone()));
    assert_eq!(waiting(&f.shell), Some(("CHAT".to_string(), "Hi".to_string())));
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Program(1)));
    assert!(chat.take_tray_requests() == notifyicon::Requests::default(), "taken");
    // Where they are, for Shell_NotifyIconGetRect (by GUID too).
    let rect = f.shell.tray_icon_rect(1);
    assert_eq!(notifyicon::placed(0x2000, 0x200, 7, None), Some(rect));
    assert_eq!(notifyicon::placed(0x2000, 0, 0, Some([9; 16])), Some(rect));
    // A right click on the player's icon: for its program, by the user.
    let at = center(f.shell.tray_icon_rect(0));
    let up = bridge.click(0, TrayEvent::Up(Button::Right), at).unwrap();
    assert_eq!(up, Delivery { owner: Owner { program: 10, pid: 0x1000, hwnd: 0x100, id: 1 }, input: TrayInput::Mouse(0x205), at, user: true, keyboard: false });
    assert!(bridge.click(5, TrayEvent::Up(Button::Left), at).is_none());
    // Enter on the chat's icon, and the notice shown then clicked.
    press(&mut f.shell, Key::Enter);
    f.shell.tick_notice(crate::shell::now());
    let rect = f.shell.banner_rect(f.shell.notices().banners[0].notice.id).unwrap();
    f.shell.pointer_down(rect.left + 100, rect.top + 40, Button::Left, false, &[]);
    let delivered: Vec<(TrayInput, bool, bool)> = bridge.take(&mut f.shell).into_iter().map(|d| (d.input, d.user, d.keyboard)).collect();
    assert_eq!(delivered, [(TrayInput::KeySelect, true, true), (TrayInput::BalloonShow, false, false), (TrayInput::BalloonClick, true, false)]);
    // The player (version 0) gets WM_RBUTTONUP.
    for d in [up] {
        assert!(player.tray_input(d.owner.hwnd, d.owner.id, d.input, d.at));
    }
    assert_eq!(player.queue.iter().map(|m| m.lparam).collect::<Vec<_>>(), [0x205]);
    // A balloon taken back hides its notice; a program that ended takes
    // its icons and notice with it.
    chat.tray_requests.balloons.push(Balloon { hwnd: 0x200, id: 7, text: "Again".into(), ..Balloon::default() });
    bridge.begin(vec![(10, 0), (20, 4)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert_eq!(waiting(&f.shell).map(|(_, t)| t), Some("Again".to_string()));
    let _ = f.shell.take_notice_events();
    bridge.begin(vec![(10, 0)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.finish(&mut f.shell);
    assert_eq!(f.shell.tray.len(), 1);
    assert!(f.shell.notices().waiting.is_empty() && f.shell.notices().banners.is_empty());
    assert_eq!(f.shell.notices().list[0].text, "Again", "kept to read");
    let hidden: Vec<(Owner, TrayInput)> = bridge.take(&mut f.shell).into_iter().map(|d| (d.owner, d.input)).collect();
    assert_eq!(hidden, [(chat_owner, TrayInput::BalloonHide)]);
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn the_bridge_shows_a_programs_toasts_and_hands_what_the_user_does_back() {
    // #584: a WinRT toast is a notice from its AppUserModelID (named by
    // its program); its buttons, a click, the user closing it and its
    // time running out go back as Activated and Dismissed; one of the same
    // tag replaces it silently; Hide and the history take it back.
    use crate::win32::notifyicon;
    use crate::win32::toasts::{self, Activation, Event, Request, Toast};
    use tray_bridge::{Bridge, ToastDelivery};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-toasts");
    let mut chat = crate::win32::GuiState::default();
    let action = |label: &str, arguments: &str, activation| toasts::Action { label: label.into(), arguments: arguments.into(), activation };
    let toast = Toast {
        key: 0x40,
        app_id: "Chat.App".into(),
        title: "New message".into(),
        lines: vec!["Hi".into(), "there".into()],
        launch: "open".into(),
        actions: vec![action("Reply", "reply", Activation::Foreground), action("Web", "https://example.com/", Activation::Protocol)],
        tag: "m1".into(),
        ..Toast::default()
    };
    let mut bridge = Bridge::default();
    let step = |bridge: &mut Bridge, shell: &mut Shell, chat: &mut crate::win32::GuiState| {
        bridge.begin(vec![(20, chat.tray_generation())]);
        bridge.add(20, "CHAT.EXE", chat, 0x2000, "");
        bridge.finish(shell);
        shell.tick_notice(crate::shell::now());
    };
    chat.toast_request(Request::Show(toast.clone()));
    step(&mut bridge, &mut f.shell, &mut chat);
    let card = f.shell.notices().banners[0].notice.clone();
    assert_eq!((card.app.id.as_str(), card.app.name.as_str(), card.title.as_str(), card.text.as_str()), ("Chat.App", "CHAT", "New message", "Hi\nthere"));
    assert_eq!(card.choices.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["Reply", "Web"]);
    // Showing is not heard.
    assert!(bridge.take(&mut f.shell).is_empty() && bridge.take_toast_events().is_empty());
    // Its first button: Activated with the button's arguments.
    let reply = f.shell.banner_parts().into_iter().find(|i| i.id == banner::Id::Choice(card.id, 0)).unwrap().rect;
    let (x, y) = center(reply);
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    assert!(bridge.take(&mut f.shell).is_empty(), "no icon input");
    let activated = ToastDelivery { program: 20, pid: 0x2000, event: Event::Activated(0x40, "reply".into()) };
    assert_eq!(bridge.take_toast_events(), [activated]);
    assert_eq!(f.shell.notices().count(), 0, "used: out of the list");
    // Another, clicked: its launch arguments. One of its tag after it
    // replaces it, silently.
    chat.toast_request(Request::Show(Toast { key: 0x41, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    chat.toast_request(Request::Show(Toast { key: 0x42, title: "Newer".into(), ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().list.iter().map(|n| n.title.as_str()).collect::<Vec<_>>(), ["Newer"]);
    bridge.take(&mut f.shell);
    assert!(bridge.take_toast_events().is_empty(), "nothing heard of the replaced one");
    let id = f.shell.notices().banners[0].notice.id;
    let (x, y) = center(f.shell.banner_rect(id).unwrap());
    f.shell.pointer_down(x, y, Button::Left, false, &[]);
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Activated(0x42, "open".into()) }]);
    // Closed by the user (the right button): UserCanceled; its time up:
    // TimedOut.
    chat.toast_request(Request::Show(Toast { key: 0x43, tag: String::new(), ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    let id = f.shell.notices().banners[0].notice.id;
    let (x, y) = center(f.shell.banner_rect(id).unwrap());
    f.shell.pointer_down(x, y, Button::Right, false, &[]);
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Dismissed(0x43, toasts::USER_CANCELED) }]);
    chat.toast_request(Request::Show(Toast { key: 0x44, tag: String::new(), long: true, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    let now = crate::shell::now();
    f.shell.tick_notice(now);
    assert!(!f.shell.tick_notice(now + Duration::from_secs(toasts::LONG_SECONDS - 1)), "long: 25 seconds");
    f.shell.tick_notice(now + Duration::from_secs(toasts::LONG_SECONDS));
    bridge.take(&mut f.shell);
    assert_eq!(bridge.take_toast_events(), [ToastDelivery { program: 20, pid: 0x2000, event: Event::Dismissed(0x44, toasts::TIMED_OUT) }]);
    // Both are in the list; Hide takes one back, the history the other
    // (nothing heard: the program heard its Hide itself).
    assert_eq!(f.shell.notices().count(), 2);
    chat.toast_request(Request::Hide(0x43));
    chat.toast_request(Request::Remove { app_id: "Chat.App".into(), tag: None, group: None });
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().count(), 0);
    bridge.take(&mut f.shell);
    assert!(bridge.take_toast_events().is_empty());
    // SuppressPopup: into the list, no card.
    chat.toast_request(Request::Show(Toast { key: 0x45, suppress_popup: true, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert!(f.shell.notices().banners.is_empty() && f.shell.notices().waiting.is_empty());
    assert_eq!(f.shell.notices().count(), 1);
    // An ExpirationTime ahead (#1016): there until then, then gone from
    // the list, its program told nothing (measured, exp1016.cpp).
    let soon = crate::win32::clock::now_us() + 3_600_000_000;
    chat.toast_request(Request::Show(Toast { key: 0x46, tag: "exp".into(), suppress_popup: true, expires_us: soon, ..toast.clone() }));
    step(&mut bridge, &mut f.shell, &mut chat);
    assert_eq!(f.shell.notices().count(), 2);
    assert!(!f.shell.expire_notices(soon - 1));
    assert_eq!(f.shell.notices().count(), 2);
    assert!(f.shell.expire_notices(soon));
    assert_eq!(f.shell.notices().count(), 1);
    // The clock past it as the notices tick (the step's own tick may
    // already take it).
    chat.toast_request(Request::Show(Toast { key: 0x47, tag: "past".into(), suppress_popup: true, expires_us: 1, ..toast }));
    step(&mut bridge, &mut f.shell, &mut chat);
    f.shell.tick_notice(now + Duration::from_secs(60));
    assert_eq!(f.shell.notices().count(), 1);
    bridge.take(&mut f.shell);
    // (A card's timing out is heard as on Windows, which the probe saw
    // too; the expiry itself is not.)
    let heard = bridge.take_toast_events();
    assert!(heard.iter().all(|d| matches!(d.event, Event::Dismissed(_, toasts::TIMED_OUT))), "{heard:?}");
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn a_programs_toast_shows_its_pictures_from_its_files() {
    // #1015: the app logo is the card's icon (a circle when asked), the
    // hero (else the inline picture) is under the text; a picture that
    // is not there leaves the toast as it is, without it (Windows shows
    // such a toast too: pic1015.cpp).
    use crate::win32::notifyicon;
    use crate::win32::toasts::{Request, Toast};
    use tray_bridge::Bridge;
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-toast-pictures");
    picture_file(&f, "Pics/logo.png", 64, 64, 0x2040C0);
    picture_file(&f, "Pics/hero.bmp", 400, 200, 0x80FF00);
    picture_file(&f, "Pics/inline.png", 30, 20, 0x0000FF);
    let mut chat = crate::win32::GuiState::default();
    let mut bridge = Bridge::default();
    let mut show = |shell: &mut Shell, toast: Toast| {
        chat.toast_request(Request::Show(toast));
        bridge.begin(vec![(20, chat.tray_generation())]);
        bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
        bridge.finish(shell);
        shell.notices().list.first().cloned().unwrap()
    };
    let toast = Toast { key: 1, app_id: "Chat.App".into(), title: "Hi".into(), logo: "file:///C:/Pics/logo.png".into(), hero: "C:\\Pics\\hero.bmp".into(), inline: "file:///C:/Pics/inline.png".into(), ..Toast::default() };
    let n = show(&mut f.shell, toast.clone());
    let icon = n.icon.expect("the logo");
    assert_eq!((icon.width, icon.height, icon.pixels[0]), (48, 48, Some(0x2040C0)));
    let picture = n.picture.expect("the hero");
    assert_eq!((picture.width, picture.height, picture.pixels[0]), (300, 150, Some(0x80FF00)), "the hero, twice as wide as tall");
    // Round; no hero there: the inline picture.
    let n = show(&mut f.shell, Toast { key: 2, logo_circle: true, hero: "file:///C:/Pics/gone.png".into(), ..toast.clone() });
    assert_eq!(n.icon.unwrap().pixels[0], None, "a circle's corner");
    assert_eq!(n.picture.map(|p| (p.width, p.height, p.pixels[0])), Some((30, 20, Some(0x0000FF))));
    // Nothing a program without a package can use: none, the toast shown.
    let n = show(&mut f.shell, Toast { key: 3, logo: "ms-appx:///logo.png".into(), hero: "https://example.com/a.png".into(), inline: "Pics/inline.png".into(), ..toast });
    assert_eq!((n.title.as_str(), n.icon.is_none(), n.picture.is_none()), ("Hi", true, true));
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn the_bridge_keeps_a_busy_programs_icons_and_what_is_for_them_until_it_gives_its_lock_up() {
    use crate::win32::notifyicon::{self, TrayIcon, TrayInput};
    use tray_bridge::{Bridge, Delivery, Owner};
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("tray-bridge-busy");
    let mut player = crate::win32::GuiState::default();
    player.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "Player".into(), ..TrayIcon::default() });
    let mut chat = crate::win32::GuiState::default();
    chat.tray.push(TrayIcon { hwnd: 0x200, id: 7, callback: 0x8002, tip: "Chat".into(), guid: Some([9; 16]), ..TrayIcon::default() });
    let mut bridge = Bridge::default();
    bridge.begin(vec![(10, 0), (20, 0)]);
    assert!(!bridge.announce(10, false));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    // The chat changed its icons while its lock is busy, and someone came
    // to the desktop (TaskbarCreated due): its icons stay as they were,
    // the player hears it now, the chat later.
    let programs = vec![(10, 0), (20, 1)];
    assert!(bridge.stale(&programs));
    assert_eq!(bridge.waiting_on(&programs), None, "the chat's change is news");
    bridge.begin(programs.clone());
    assert!(bridge.announce(10, true));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.busy(20, 0x2000, true);
    bridge.finish(&mut f.shell);
    assert_eq!(f.shell.tray.iter().map(|t| t.tip.as_str()).collect::<Vec<_>>(), ["Player", "Chat"]);
    let chat_owner = Owner { program: 20, pid: 0x2000, hwnd: 0x200, id: 7 };
    assert_eq!(bridge.owner(1), Some(chat_owner));
    assert_eq!(notifyicon::placed(0x2000, 0, 0, Some([9; 16])), Some(f.shell.tray_icon_rect(1)), "its GUID kept");
    // Stale while the chat is busy, but only for it: gathered again once
    // it gives its lock up; and then it hears TaskbarCreated.
    assert!(bridge.stale(&programs));
    assert_eq!(bridge.waiting_on(&programs), Some(vec![20]));
    assert_eq!(bridge.waiting_on(&[(10, 1), (20, 1)]), None, "the player's change is news");
    bridge.begin(programs.clone());
    assert!(!bridge.announce(10, false));
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    assert!(bridge.announce(20, false), "owed from before");
    bridge.add(20, "CHAT.EXE", &mut chat, 0x2000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.stale(&programs));
    assert!(!bridge.announce(20, false), "told once");
    // Input for its icon while busy waits, in order; a move after a move
    // replaces it; the keyboard went to it already.
    let at = (1, 2);
    let d = |input, keyboard| Delivery { owner: chat_owner, input, at, user: true, keyboard };
    assert!(!bridge.owes(20));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    bridge.owe(d(TrayInput::KeySelect, true));
    bridge.owe(d(TrayInput::Mouse(0x200), false));
    assert!(bridge.owes(20) && !bridge.owes(10));
    let owed: Vec<(TrayInput, bool)> = bridge.take_owed().into_iter().map(|d| (d.input, d.keyboard)).collect();
    assert_eq!(owed, [(TrayInput::Mouse(0x200), false), (TrayInput::KeySelect, false), (TrayInput::Mouse(0x200), false)]);
    assert!(!bridge.owes(20));
    // A program that ended takes what waited for it.
    bridge.owe(d(TrayInput::KeySelect, false));
    bridge.begin(vec![(10, 0), (20, 2)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.busy(20, 0x2000, true);
    bridge.finish(&mut f.shell);
    bridge.begin(vec![(10, 0)]);
    bridge.add(10, "PLAYER.EXE", &mut player, 0x1000, "");
    bridge.finish(&mut f.shell);
    assert!(!bridge.owes(20));
    assert!(!bridge.stale(&[(10, 0)]), "nothing owed to a program that is gone");
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

// ── Wi-Fi and the internet check (#497) ─────────────────────────────────

/// A simulated Wi-Fi card (no cable), joining in one poll.
fn wifi_only() -> std::sync::Arc<crate::platform::wifi::Simulated> {
    use crate::platform::wifi;
    let radio = std::sync::Arc::new(wifi::Simulated::neighbourhood());
    radio.set_steps(1);
    wifi::set_test_radio(Some(radio.clone()));
    crate::platform::bluetooth::set_test_status(None);
    crate::win32::netcfg::set_test_cards(Some(Vec::new()));
    network::forget_tray();
    radio
}

fn end_wifi() {
    crate::platform::wifi::set_test_radio(None);
    no_radios();
}

/// The internet check answering `answer` at once.
fn checked(answer: crate::win32::netcfg::ncsi::Connectivity) -> crate::win32::netcfg::ncsi::Monitor {
    use crate::win32::netcfg::ncsi;
    let probe: ncsi::Probe = std::sync::Arc::new(move |_, _| answer.clone());
    ncsi::Monitor::new(
        probe,
        Box::new(|job| {
            job();
            true
        }),
    )
}

fn net_row(shell: &Shell, name: &str) -> quick::Id {
    shell.quick.as_ref().expect("open").items().into_iter().find(|i| matches!(i.id, quick::Id::Net(net_panel::Part::Row(_))) && i.name == name).unwrap_or_else(|| panic!("row {name}")).id
}

/// Time passing for the shell: `n` ticks a second apart from `start`.
fn net_ticks(shell: &mut Shell, start: Instant, n: u64) {
    for s in 0..n {
        shell.tick_net(start + Duration::from_secs(s));
    }
}

#[test]
fn wifi_is_joined_from_the_network_icon_remembered_across_a_restart_and_joined_again_by_itself() {
    use crate::platform::wifi::{self, State};
    let mut f = fixture("wifi-join");
    let radio = wifi_only();
    let icon = f.shell.tray_icon_rect_of(tray::TrayIcon::Network).expect("a Wi-Fi card: the network icon");
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    assert_eq!(f.shell.network_tip(), "Not connected: no Wi-Fi network joined");
    click(&mut f.shell, center(icon));
    assert_eq!(f.shell.quick.as_ref().unwrap().view, quick::View::Network);
    // A wrong password, then the right one, by mouse and keys.
    let cafe = net_row(&f.shell, "Cafe Guest");
    let at = center(quick_item(&f.shell, cafe));
    click(&mut f.shell, at);
    type_text(&mut f.shell, "latte123");
    press(&mut f.shell, Key::Enter);
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 3);
    f.shell.refresh_panel();
    let quick = f.shell.quick.as_ref().expect("still open");
    assert!(quick.items().iter().any(|i| i.name == "The password for Cafe Guest is not correct."));
    assert!(f.shell.wifi_profiles().is_empty(), "a refused password is not kept");
    type_text(&mut f.shell, "espresso1");
    press(&mut f.shell, Key::Enter);
    net_ticks(&mut f.shell, start, 3);
    assert!(matches!(wifi::status().state, State::Connected(ref link) if link.ssid == "Cafe Guest"));
    let kept = f.shell.wifi_profiles();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].ssid.as_str(), &kept[0].credential, kept[0].auto), ("Cafe Guest", &wifi::Credential::Password("espresso1".into()), true));
    network::forget_tray();
    assert!(matches!(f.shell.network_icon(), Some(wlan::Shown::Wifi { bars: 1, .. })));
    // The password is not in the file as typed.
    let stored = std::fs::read(disk(&f, "WINDOWS/system32/config/WLANSVC")).unwrap();
    assert!(!stored.windows(9).any(|w| w == b"espresso1"));
    // The network goes and comes back: joined again by itself.
    wifi::request(wifi::Request::Disconnect);
    let later = start + wlan::AUTO_EVERY * 2;
    net_ticks(&mut f.shell, later, 3);
    assert!(matches!(wifi::status().state, State::Connected(ref link) if link.ssid == "Cafe Guest"));
    // A restart reads it back from drive C.
    let again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    assert_eq!(again.wifi_profiles(), kept);
    // Left by hand: not joined again by itself until chosen.
    f.shell.refresh_panel();
    let disconnect = quick_item(&f.shell, quick::Id::Net(net_panel::Part::Disconnect));
    click(&mut f.shell, center(disconnect));
    net_ticks(&mut f.shell, later + wlan::AUTO_EVERY * 2, 3);
    assert_eq!(wifi::status().state, State::Disconnected);
    drop(radio);
    end_wifi();
}

/// The network's notices (#497 through #499's one notice system), the
/// newest first.
fn network_notices(shell: &Shell) -> Vec<notice::Notice> {
    shell.notices().list.iter().filter(|n| n.app.id == notice::NETWORK).cloned().collect()
}

#[test]
fn a_sign_in_page_is_announced_once_and_its_notice_opens_it() {
    use crate::platform::wifi;
    use crate::win32::netcfg::ncsi::Connectivity;
    let mut f = fixture("wifi-portal");
    let _radio = wifi_only();
    let url = "http://portal.train/login";
    f.shell.set_network_check(checked(Connectivity::SignIn { url: url.into() }));
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 3);
    assert_eq!(f.shell.connectivity(), Connectivity::SignIn { url: url.into() });
    assert_eq!(crate::win32::netcfg::ncsi::current(), Connectivity::SignIn { url: url.into() }, "programs are told too");
    network::forget_tray();
    assert!(matches!(f.shell.network_icon(), Some(wlan::Shown::Wifi { reach: wlan::Reach::SignIn, .. })));
    assert_eq!(f.shell.network_tip(), "TrainWiFi: no internet (the network needs you to sign in)");
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 1, "told");
    assert_eq!((told[0].app.name.as_str(), told[0].title.as_str()), ("Network", "Sign in to TrainWiFi"));
    assert_eq!(told[0].action, notice::Action::Open(url.into()));
    assert!(told[0].icon.is_some(), "the network's icon, as on the taskbar");
    // Once per network, not at every check.
    net_ticks(&mut f.shell, start + Duration::from_secs(60), 3);
    assert_eq!(network_notices(&f.shell).len(), 1);
    // Its card's click: the page, here without a browser to open it in.
    f.shell.tick_notice(crate::shell::now());
    let card = f.shell.banner_rect(told[0].id).expect("a card");
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    click(&mut f.shell, (card.left + 20, card.top + 20));
    assert!(f.shell.settings().is_none(), "not the Updates page");
    assert!(f.shell.dialog.as_ref().is_some_and(|d| d.lines.join(" ").contains("no program associated with 'http://portal.train/login'")));
    end_wifi();
}

#[test]
fn with_a_browser_the_sign_in_page_opens_by_itself() {
    use crate::platform::wifi;
    use crate::win32::netcfg::ncsi::Connectivity;
    use crate::win32::registry;
    let mut f = fixture("wifi-portal-browser");
    let program = "C:\\Program Files\\Mozilla Firefox\\firefox.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/Mozilla Firefox")).unwrap();
    std::fs::write(disk(&f, "Program Files/Mozilla Firefox/firefox.exe"), b"MZ").unwrap();
    let caps = "Software\\Clients\\StartMenuInternet\\Firefox-1\\Capabilities";
    registry::set_string("HKEY_LOCAL_MACHINE\\Software\\RegisteredApplications", "Firefox-1", caps.as_bytes());
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}"), "ApplicationName", b"Firefox");
    registry::set_string(&format!("HKEY_LOCAL_MACHINE\\{caps}\\URLAssociations"), "http", b"Firefox-1URL");
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\Firefox-1URL\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\http\\shell\\open\\command", "", format!("\"{program}\" -osint -url \"%1\"").as_bytes());
    let _radio = wifi_only();
    f.shell.set_network_check(checked(Connectivity::SignIn { url: "http://portal.train/".into() }));
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    let launch = f.shell.take_launch().expect("the browser opens");
    assert!(launch.path.to_ascii_lowercase().ends_with("firefox.exe"), "{}", launch.path);
    assert!(launch.arguments.contains("http://portal.train/"), "{}", launch.arguments);
    end_wifi();
}

#[test]
fn no_internet_is_told_apart_from_no_network_on_the_icon_and_in_its_tip() {
    use crate::platform::netcard::CardStatus;
    use crate::win32::netcfg::ncsi::{Connectivity, Limit};
    let mut f = fixture("no-internet");
    crate::platform::wifi::set_test_radio(None);
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card.clone()]));
    network::forget_tray();
    f.shell.set_network_check(checked(Connectivity::Local(Limit::NoWayOut)));
    net_ticks(&mut f.shell, crate::shell::now(), 1);
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Cable(wlan::Reach::NoInternet)));
    assert_eq!(f.shell.network_tip(), "Ethernet: no internet");
    // The panel says why and offers to check again.
    let at = center(f.shell.tray_icon_rect_of(tray::TrayIcon::Network).unwrap());
    click(&mut f.shell, at);
    let quick = f.shell.quick.as_ref().unwrap();
    assert!(quick.items().iter().any(|i| i.id == quick::Id::Net(net_panel::Part::CheckAgain)));
    // The cable out: no network, a different icon and words.
    crate::win32::netcfg::set_test_cards(Some(vec![CardStatus { link: false, address: None, ..card }]));
    network::forget_tray();
    net_ticks(&mut f.shell, crate::shell::now(), 1);
    assert_eq!(f.shell.connectivity(), Connectivity::NoNetwork);
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Disconnected));
    assert_eq!(f.shell.network_tip(), "Not connected: no cable");
    no_radios();
}

#[test]
fn a_metered_connection_holds_back_update_checks_for_wifi_and_for_the_cable() {
    use crate::platform::netcard::CardStatus;
    use crate::platform::wifi;
    let mut f = fixture("metered");
    let _radio = wifi_only();
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "TrainWiFi".into(), security: wifi::Security::Open, credential: Some(wifi::Credential::None), hidden: false, auto: false });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    assert!(!f.shell.on_metered());
    let told = crate::win32::netcfg::status::metered;
    assert!(!told(), "programs are told it is not (#574)");
    f.shell.net_ask(net_panel::Ask::Metered { network: Some(("TrainWiFi".into(), wifi::Security::Open)), on: true });
    assert!(f.shell.on_metered() && f.shell.updates.metered);
    assert!(told(), "programs are told (NLM's cost, the connectivity hint)");
    // A hotspot that says it is metered is, unasked.
    f.shell.net_ask(net_panel::Ask::Join { attempt: wlan::next_attempt(), ssid: "Pixel hotspot".into(), security: wifi::Security::Wpa3Personal, credential: Some(wifi::Credential::Password("hotspot123".into())), hidden: false, auto: true });
    net_ticks(&mut f.shell, crate::shell::now(), 3);
    assert!(f.shell.on_metered());
    // A cable in use instead: its own setting, off by default.
    wifi::request(wifi::Request::Power(false));
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    assert!(!f.shell.on_metered());
    f.shell.net_ask(net_panel::Ask::Metered { network: None, on: true });
    assert!(f.shell.cable_metered() && f.shell.on_metered() && told());
    f.shell.net_ask(net_panel::Ask::Metered { network: None, on: false });
    assert!(!told());
    end_wifi();
}

#[test]
fn airplane_mode_turns_wifi_off_and_back_on_as_it_was() {
    use crate::platform::wifi;
    let mut f = fixture("wifi-airplane");
    let _radio = wifi_only();
    f.shell.panel_outcome(quick::Outcome::Airplane(true));
    assert!(!wifi::status().powered);
    network::forget_tray();
    assert_eq!(f.shell.network_icon(), Some(wlan::Shown::Airplane));
    f.shell.panel_outcome(quick::Outcome::Airplane(false));
    assert!(wifi::status().powered, "it was on before");
    // Off before: stays off.
    wifi::request(wifi::Request::Power(false));
    f.shell.panel_outcome(quick::Outcome::Airplane(true));
    f.shell.panel_outcome(quick::Outcome::Airplane(false));
    assert!(!wifi::status().powered);
    end_wifi();
}

#[test]
fn a_sign_in_page_found_on_the_logon_screen_is_told_after_logging_on() {
    // Seen in the VM: the check ran (and found the portal) while the
    // first-account screen was up, and nothing was told after logging on.
    use crate::win32::netcfg::ncsi::Connectivity;
    use crate::platform::netcard::CardStatus;
    let mut f = fixture("portal-logon");
    with_accounts(&mut f);
    crate::platform::wifi::set_test_radio(None);
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    network::forget_tray();
    f.shell.set_network_check(checked(Connectivity::SignIn { url: "http://portal.hotel.test/login".into() }));
    let start = crate::shell::now();
    net_ticks(&mut f.shell, start, 2);
    assert!(network_notices(&f.shell).is_empty(), "not over the logon screen");
    assert_eq!(f.shell.network_icon(), None);
    create_first(&mut f, "tester", "pass1234");
    assert!(f.shell.login.is_none());
    net_ticks(&mut f.shell, start + Duration::from_secs(5), 1);
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 1, "told now");
    assert_eq!((told[0].title.as_str(), &told[0].action), ("Sign in to the network", &notice::Action::Open("http://portal.hotel.test/login".into())));
    let cable = icons::network(wlan::Shown::Cable(wlan::Reach::SignIn), crate::platform::wifi::status().present);
    assert_eq!(told[0].icon.as_ref().map(|i| &i.pixels), Some(&cable.pixels), "the cable's icon, as on the taskbar");
    // The cable out and in again: told again.
    let card = CardStatus { driver: "virtio-net".into(), link: true, address: Some((std::net::Ipv4Addr::new(10, 0, 2, 15), 24)), ..CardStatus::default() };
    crate::win32::netcfg::set_test_cards(Some(vec![CardStatus { link: false, address: None, ..card.clone() }]));
    net_ticks(&mut f.shell, start + Duration::from_secs(10), 1);
    assert_eq!(network_notices(&f.shell).len(), 1);
    crate::win32::netcfg::set_test_cards(Some(vec![card]));
    net_ticks(&mut f.shell, start + Duration::from_secs(20), 1);
    let told = network_notices(&f.shell);
    assert_eq!(told.len(), 2, "told again");
    assert_eq!(told[0].title, "Sign in to the network");
    end_accounts();
    no_radios();
}

// ── Notices (#499) ───────────────────────────────────────────────────────

fn program_notice(name: &str, title: &str) -> notice::Notice {
    notice::Notice::new(notice::App::program(name), title, "Some text")
}

fn banner_titles(shell: &Shell) -> Vec<String> {
    shell.notices().banners.iter().map(|b| b.notice.title.clone()).collect()
}

#[test]
fn a_burst_of_notices_stacks_three_cards_the_rest_wait_and_each_plays_its_sound() {
    let mut f = fixture("notice-burst");
    let now = crate::shell::now();
    for i in 1..=5 {
        f.shell.post_notice(program_notice("TRAYW.EXE", &format!("N{i}")));
    }
    assert!(f.shell.tick_notice(now));
    assert_eq!(banner_titles(&f.shell), ["N1", "N2", "N3"]);
    assert_eq!(f.shell.notify.sounds, 3);
    assert_eq!(f.shell.notices().count(), 5);
    // Stacked above the taskbar, the newest at the bottom, a gap between.
    let rects: Vec<Rect> = f.shell.notices().banners.iter().map(|b| f.shell.banner_rect(b.notice.id).unwrap()).collect();
    assert_eq!(rects[2].bottom, 700 - TASKBAR_HEIGHT - 8);
    assert!(rects[0].bottom < rects[1].top && rects[1].bottom < rects[2].top);
    // The screen reader hears each as it comes.
    assert_eq!(f.shell.notices_spoken()[0], "Notification from TRAYW: N1. Some text");
    // The pointer on the top card keeps it; the others go.
    f.shell.pointer_move(rects[0].left + 20, rects[0].top + 20);
    assert!(f.shell.tick_notice(now + Duration::from_secs(5)));
    assert_eq!(banner_titles(&f.shell), ["N1", "N4", "N5"]);
    // × on it closes it; it stays in the list.
    let close = f.shell.banner_parts().into_iter().find(|i| i.id == banner::Id::Close(f.shell.notices().banners[0].notice.id)).unwrap().rect;
    click(&mut f.shell, center(close));
    assert_eq!(banner_titles(&f.shell), ["N4", "N5"]);
    assert_eq!(f.shell.notices().count(), 5);
    // Painted at 100 % and at 150 %.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    let desktop = format!("{}\\Control Panel\\Desktop", Token::legacy().hkcu().join("\\"));
    crate::win32::registry::set(&desktop, "LogPixels", 4, &144u32.to_le_bytes());
    let id = f.shell.notices().banners[1].notice.id;
    let big = f.shell.banner_rect(id).unwrap();
    assert_eq!((big.width(), big.bottom, big.right), (panel::Scale(150).px(banner::WIDTH), 700 - TASKBAR_HEIGHT - 12, 1024 - 12));
    f.shell.paint(&mut surface, Layer::Top, &[]);
    crate::win32::registry::delete_value(&desktop, "LogPixels");
}

#[test]
fn do_not_disturb_holds_notices_in_the_list_silently_but_lets_priority_and_alarms_through() {
    let mut f = fixture("notice-dnd");
    let now = crate::shell::now();
    f.shell.set_dnd(true);
    assert!(f.shell.notice_prefs().dnd, "kept");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Held"));
    f.shell.tick_notice(now);
    assert!(f.shell.notices().banners.is_empty());
    assert_eq!((f.shell.notices().count(), f.shell.notify.sounds), (1, 0));
    // An alarm, and a sender the user gave priority, come through.
    f.shell.post_notice(program_notice("CLOCK.EXE", "Alarm").urgent());
    let app = notice::App::program("CHAT.EXE");
    f.shell.set_app_prefs(&app, &notice::AppPrefs { priority: true, ..notice::AppPrefs::default() });
    f.shell.post_notice(program_notice("CHAT.EXE", "From the boss"));
    f.shell.tick_notice(now);
    assert_eq!(banner_titles(&f.shell), ["Alarm", "From the boss"]);
    // Cards waiting when it comes on go no further, but those it lets
    // through.
    f.shell.set_dnd(false);
    for title in ["One", "Two", "Three"] {
        f.shell.post_notice(program_notice("TRAYW.EXE", title));
    }
    f.shell.post_notice(program_notice("CHAT.EXE", "Boss again"));
    f.shell.set_dnd(true);
    f.shell.tick_notice(now);
    assert_eq!(banner_titles(&f.shell), ["Alarm", "From the boss", "Boss again"]);
    assert!(f.shell.notices().waiting.is_empty());
    assert_eq!(f.shell.notices().count(), 7, "the others in the list");
    // The bell says it, in words.
    assert!(f.shell.bell_tip().contains("Do not disturb: On"), "{}", f.shell.bell_tip());
    // Off: notices come again.
    f.shell.set_dnd(false);
    f.shell.post_notice(program_notice("TRAYW.EXE", "Free"));
    f.shell.tick_notice(now + Duration::from_secs(60));
    assert_eq!(banner_titles(&f.shell), ["Free"]);
}

#[test]
fn do_not_disturb_comes_on_by_itself_at_set_hours_and_while_a_program_is_full_screen() {
    let mut f = fixture("notice-dnd-auto");
    let now = crate::shell::now();
    // A program full screen: held.
    f.shell.set_full_screen(true);
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::FullScreen));
    f.shell.post_notice(program_notice("TRAYW.EXE", "During the film"));
    f.shell.tick_notice(now);
    assert!(f.shell.notices().banners.is_empty());
    // Turned off by the user while the film goes on: off until it ends.
    f.shell.set_dnd(false);
    assert_eq!(f.shell.quiet_now(), None);
    f.shell.set_full_screen(false);
    f.shell.tick_notice(now);
    f.shell.set_full_screen(true);
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::FullScreen), "the next film holds them again");
    // The rule can be turned off.
    let prefs = notice::Prefs { full_screen: false, ..f.shell.notice_prefs() };
    f.shell.set_notice_prefs(&prefs);
    assert_eq!(f.shell.quiet_now(), None);
    // Set hours round now.
    let t = crate::win32::clock::local_now();
    let minute = t.hour * 60 + t.minute;
    let hours = notice::Hours { from: (minute + 1440 - 60) % 1440, to: (minute + 60) % 1440 };
    f.shell.set_notice_prefs(&notice::Prefs { scheduled: true, hours, ..prefs });
    assert_eq!(f.shell.quiet_now(), Some(notice::Quiet::Hours { until: hours.to }));
}

#[test]
fn the_bell_opens_the_centre_by_mouse_and_win_n_and_the_keyboard_uses_and_clears() {
    let mut f = fixture("notice-centre");
    let now = crate::shell::now();
    f.shell.post_notice(program_notice("TRAYW.EXE", "Download done").token(9).action(notice::Action::Program));
    f.shell.post_notice(notice::Notice::new(notice::App::bluetooth(), "Keyboard connected", "").glyph(icons::Builtin::Keyboard).action(notice::Action::Settings(settings::Section::Bluetooth)));
    f.shell.tick_notice(now);
    f.shell.take_notice_events();
    // The bell: right of the clock, inside the notification area.
    let bell = f.shell.bell_rect().expect("the bell");
    let tray = f.shell.tray_rect();
    assert_eq!((bell.right, bell.top, bell.bottom), (tray.right, tray.top, tray.bottom));
    assert_eq!(f.shell.clock_rect().right, bell.left);
    assert_eq!(f.shell.bell_tip(), "2 new notifications");
    // A click opens the centre; the cards go into it.
    click(&mut f.shell, center(bell));
    let centre = f.shell.centre().expect("open").rect;
    assert!(f.shell.notices().banners.is_empty());
    // Seen: the bell counts none as new, though both stay in the list.
    assert_eq!((f.shell.bell_tip().as_str(), f.shell.notices().count()), ("No new notifications", 2));
    assert_eq!(centre.bottom, 700 - TASKBAR_HEIGHT - 8);
    assert!(centre.right <= 1024 - 8);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &[]);
    // Clicking the program's notice: its program hears it, it leaves.
    let row = f.shell.centre_items().into_iter().find(|i| matches!(i.id, centre::Id::Notice(_)) && i.name.starts_with("Keyboard")).unwrap().rect;
    click(&mut f.shell, (row.left + 6, row.top + 6));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Bluetooth), "its page opened");
    assert!(f.shell.centre().is_none());
    // Win+N: open, the keyboard in it (the desktop sends the keys to the
    // shell, not to the program in front).
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    assert!(logo(&mut f.shell, 'n', false));
    assert!(f.shell.centre().is_some());
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Clear all, link"));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.spoken().as_deref(), Some("Download done. Some text, button, Now"));
    press(&mut f.shell, Key::Enter);
    // (Its card went into the centre when it opened: timed out, then
    // clicked there.)
    assert_eq!(f.shell.take_notice_events(), [(9, notice::Event::TimedOut), (9, notice::Event::Clicked)]);
    assert_eq!(f.shell.notices().count(), 0);
    // Esc closes; Win+N again closes too.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.centre().is_none());
    logo(&mut f.shell, 'n', false);
    logo(&mut f.shell, 'n', false);
    assert!(f.shell.centre().is_none());
    // Delete clears; Clear all clears the rest.
    f.shell.post_notice(program_notice("A.EXE", "One"));
    f.shell.post_notice(program_notice("B.EXE", "Two"));
    f.shell.post_notice(program_notice("B.EXE", "Three"));
    logo(&mut f.shell, 'n', false);
    for _ in 0..3 {
        press(&mut f.shell, Key::Tab);
    }
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.notices().count(), 2);
    let clear_all = f.shell.centre_items().into_iter().find(|i| i.id == centre::Id::ClearAll).unwrap().rect;
    click(&mut f.shell, center(clear_all));
    assert_eq!(f.shell.notices().count(), 0);
    // A click elsewhere closes it; one panel at a time.
    click(&mut f.shell, (300, 300));
    assert!(f.shell.centre().is_none());
    logo(&mut f.shell, 'n', false);
    logo(&mut f.shell, 'a', false);
    assert!(f.shell.centre().is_none() && f.shell.quick.is_some());
}

#[test]
fn win_shift_v_moves_the_keyboard_to_the_cards_without_taking_it_before() {
    let mut f = fixture("notice-keys");
    let now = crate::shell::now();
    f.shell.post_notice(program_notice("TRAYW.EXE", "First").choice("Open", notice::Action::Settings(settings::Section::Sound)));
    f.shell.tick_notice(now);
    // A card never takes the keyboard: keys go where they went (to the
    // program in front).
    f.shell.focus_program();
    assert!(!f.shell.notify.has_keyboard() && !f.shell.wants_keyboard());
    assert!(f.shell.key(Key::Char('v'), Mods { logo: true, shift: true, ..Mods::default() }));
    assert!(f.shell.notify.has_keyboard() && f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("TRAYW: First. Some text, button, notification"));
    // Held while the keyboard is on it.
    assert!(!f.shell.tick_notice(now + Duration::from_secs(60)));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Tab);
    assert_eq!(f.shell.spoken().as_deref(), Some("Open, button"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Sound));
    assert!(!f.shell.notify.has_keyboard(), "no cards left");
    // Esc gives the keyboard back; the card goes in its time.
    f.shell.post_notice(program_notice("TRAYW.EXE", "Second"));
    f.shell.tick_notice(now);
    f.shell.key(Key::Char('V'), Mods { logo: true, shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.notify.has_keyboard());
    assert!(f.shell.tick_notice(now + Duration::from_secs(60)));
    // Delete closes the card it is on.
    f.shell.post_notice(program_notice("TRAYW.EXE", "Third"));
    f.shell.tick_notice(now);
    f.shell.key(Key::Char('v'), Mods { logo: true, shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Delete);
    assert!(f.shell.notices().banners.is_empty());
}

#[test]
fn the_list_survives_a_restart_and_each_user_has_their_own_choices() {
    let mut f = fixture("notice-keep");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Kept"));
    f.shell.post_notice(updates::Toast::new("Updates are ready", "OTW 0.9.0.").notice());
    f.shell.tick_notice(crate::shell::now());
    // Another shell on the same drive (a restart): the list is back.
    let volume = f.shell.volume.clone();
    let mut again = Shell::new(volume, Vec::new());
    again.set_screen(1024, 700);
    again.tick_notice(crate::shell::now());
    let titles: Vec<String> = again.notices().list.iter().map(|n| n.title.clone()).collect();
    assert_eq!(titles, ["Updates are ready", "Kept"]);
    assert_eq!(again.notices().list[0].action, notice::Action::Settings(settings::Section::Updates));
    assert!(again.notices().banners.is_empty(), "no cards again for what came before");
    // Kept where Windows keeps them.
    let hkcu = Token::legacy().hkcu().join("\\");
    again.set_app_prefs(&notice::App::program("TRAYW.EXE"), &notice::AppPrefs { enabled: false, ..notice::AppPrefs::default() });
    let key = format!("{hkcu}\\{}\\trayw.exe", notifications::APPS_KEY);
    assert_eq!(crate::win32::registry::query(&key, "Enabled").map(|(_, d)| d), Some(0u32.to_le_bytes().to_vec()));
    again.set_notice_prefs(&notice::Prefs { seconds: 30, on: true, ..notice::Prefs::default() });
    let duration = format!("{hkcu}\\{}", notifications::ACCESSIBILITY_KEY);
    assert_eq!(crate::win32::registry::query(&duration, "MessageDuration").map(|(_, d)| d), Some(30u32.to_le_bytes().to_vec()));
    // Turned off: its notices come no more.
    assert_eq!(again.post_notice(program_notice("TRAYW.EXE", "Not shown")), 0);
    // "Show notifications for" makes cards stay longer.
    let now = crate::shell::now();
    again.post_notice(program_notice("OTHER.EXE", "Long"));
    again.tick_notice(now);
    assert!(!again.tick_notice(now + Duration::from_secs(29)));
    assert!(again.tick_notice(now + Duration::from_secs(30)));
}

#[test]
fn the_notifications_page_lists_the_senders_and_changes_their_choices() {
    let mut f = fixture("notice-settings");
    f.shell.post_notice(program_notice("TRAYW.EXE", "Hi"));
    // The bell's right button opens the page.
    let bell = f.shell.bell_rect().unwrap();
    right_click(&mut f.shell, center(bell));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Notifications));
    let page = f.shell.settings().unwrap().notifications.as_ref().expect("the page");
    let names: Vec<&str> = page.apps.iter().map(|(a, _)| a.name.as_str()).collect();
    assert_eq!(names, ["OTW updates", "Bluetooth", "Network", "Screenshots", "TRAYW"]);
    // TRAYW's cards off: its notices go to the list only.
    let chip = page.items().into_iter().find(|i| i.id == notify_page::Id::AppBanners(4)).unwrap().rect;
    click(&mut f.shell, center(chip));
    assert!(!f.shell.app_prefs("trayw.exe").banners);
    f.shell.post_notice(program_notice("TRAYW.EXE", "Quiet"));
    f.shell.tick_notice(crate::shell::now());
    assert!(!banner_titles(&f.shell).contains(&"Quiet".to_string()));
    // Do not disturb from the page shows on the bell's tip.
    let dnd = f.shell.settings().unwrap().notifications.as_ref().unwrap().items().into_iter().find(|i| i.id == notify_page::Id::Dnd).unwrap().rect;
    click(&mut f.shell, center(dnd));
    assert!(f.shell.notice_prefs().dnd);
    f.shell.tick_notice(crate::shell::now());
    assert!(f.shell.bell_tip().contains("Do not disturb"));
    // ms-settings:notifications names the page.
    assert_eq!(settings::section_of_page("notifications").0, Some(settings::Section::Notifications));
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Foreground, &[]);
    f.shell.paint(&mut surface, Layer::Top, &[]);
}

// ── The overflow: programs' icons behind ^ (#500) ─────────────────────────

/// A program's icon its executable and `uID` tell apart (as TRAYW.EXE's
/// copies, one id each).
fn trayw_icon(id: u32, own_tip: bool) -> TrayItem {
    TrayItem { tip: format!("OTW tray test {id}"), own_tip, exe: "C:\\TRAYW.EXE".into(), id, ..TrayItem::default() }
}

/// The user's kept choice for TRAYW.EXE's icon `id`: IsPromoted, if kept.
fn promoted_kept(shell: &Shell, id: u32) -> Option<u32> {
    let who = notify_settings::Identity::new("C:\\TRAYW.EXE", id, None).unwrap();
    let key = format!("{}\\{}\\{}", shell.user_key(), notify_settings::KEY, who.key_name());
    let (_, data) = crate::win32::registry::query(&key, "IsPromoted")?;
    Some(u32::from_le_bytes(data[..4].try_into().unwrap()))
}

fn paint_top(shell: &Shell) -> Surface {
    let mut surface = Surface::new(1024, 700, 24);
    shell.paint(&mut surface, Layer::Top, &[]);
    surface
}

#[test]
fn new_programs_icons_go_behind_the_chevron_and_work_there_as_on_the_taskbar() {
    let mut f = fixture("overflow-grid");
    let width = f.shell.tray_rect().width();
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, true), trayw_icon(3, false)]);
    // Behind ^, which shows first in the notification area; the taskbar
    // gives them no slot; each kept, not promoted.
    let chevron = f.shell.chevron_rect().expect("^ shows");
    assert_eq!(f.shell.tray_icons().first(), Some(&(tray::TrayIcon::Chevron, chevron)));
    assert_eq!(f.shell.tray_rect().width(), width + TRAY_SLOT, "one slot, for ^");
    assert_eq!(f.shell.bar_count(), 0);
    assert_eq!((1..=3).map(|id| promoted_kept(&f.shell, id)).collect::<Vec<_>>(), [Some(0); 3]);
    // Where they are (Shell_NotifyIconGetRect): at ^ while it is closed.
    assert_eq!(f.shell.program_icon_rects(), vec![chevron; 3]);
    let _ = f.shell.take_program_icons_moved();
    // ^'s tip; a click opens the grid above it, the icons in a row.
    f.shell.pointer_move(center(chevron).0, center(chevron).1);
    assert_eq!(f.shell.hover_target(), Some(overflow::HOVER));
    click(&mut f.shell, center(chevron));
    let (grid, cells) = f.shell.overflow_grid().expect("open");
    assert!(grid.bottom < f.shell.screen.1 - TASKBAR_HEIGHT);
    assert_eq!(cells.len(), 3);
    assert_eq!(f.shell.program_icon_rects(), cells.iter().map(|c| c.1).collect::<Vec<_>>(), "at their cells while open");
    assert!(f.shell.take_program_icons_moved(), "published again");
    assert!(f.shell.wants_keyboard());
    // ^'s tip is not over its own grid.
    let tray_top = f.shell.tray_rect().top;
    assert_ne!(paint_top(&f.shell).get(center(chevron).0, tray_top - 10), Some(theme::raised()));
    // A click, a double click, a right click on one: for its program, as
    // on the taskbar; the right button's menu closes the grid.
    let first = center(cells[0].1);
    assert_eq!(f.shell.pointer_down(first.0, first.1, Button::Left, false, &[]), PointerOutcome::Tray(0, TrayEvent::Down(Button::Left)));
    assert_eq!(f.shell.pointer_up(first.0, first.1, Button::Left, false), PointerOutcome::Tray(0, TrayEvent::Up(Button::Left)));
    assert_eq!(f.shell.pointer_down(first.0, first.1, Button::Left, false, &[]), PointerOutcome::Tray(0, TrayEvent::DoubleClick(Button::Left)));
    assert_eq!(f.shell.pointer_up(first.0, first.1, Button::Left, false), PointerOutcome::Tray(0, TrayEvent::Up(Button::Left)));
    assert!(f.shell.overflow_open(), "a left click keeps it open");
    let third = center(cells[2].1);
    assert_eq!(f.shell.pointer_down(third.0, third.1, Button::Right, false, &[]), PointerOutcome::Tray(2, TrayEvent::Down(Button::Right)));
    assert_eq!(f.shell.pointer_up(third.0, third.1, Button::Right, false), PointerOutcome::Tray(2, TrayEvent::Up(Button::Right)));
    assert!(!f.shell.overflow_open(), "its program's menu comes instead");
    // Hovering: the program hears the move (and the popup, for the one
    // drawing its own tip); the shell's tip shows above the cell.
    click(&mut f.shell, center(chevron));
    let _ = f.shell.take_tray_events();
    let (_, cells) = f.shell.overflow_grid().unwrap();
    let (a, b) = (center(cells[0].1), center(cells[1].1));
    f.shell.pointer_move(a.0, a.1);
    assert_eq!(f.shell.take_tray_events(), [(0, TrayEvent::Move, a)]);
    assert_eq!(paint_top(&f.shell).get(a.0, cells[0].1.top - 10), Some(theme::raised()), "its tip above it");
    f.shell.pointer_move(b.0, b.1);
    assert_eq!(f.shell.take_tray_events(), [(1, TrayEvent::PopupOpen, b), (1, TrayEvent::Move, b)]);
    // A click anywhere else closes it; so does ^ again.
    click(&mut f.shell, (300, 300));
    assert!(!f.shell.overflow_open());
    click(&mut f.shell, center(chevron));
    click(&mut f.shell, center(chevron));
    assert!(!f.shell.overflow_open());
    // A program's menu coming up closes it too.
    click(&mut f.shell, center(chevron));
    assert!(f.shell.program_menu_shown());
    assert!(!f.shell.overflow_open());
    // An icon nothing tells apart (no executable) shows on the taskbar.
    f.shell.set_tray(vec![program_icon("Anonymous", false), trayw_icon(1, false)]);
    assert!(f.shell.on_bar(0) && !f.shell.on_bar(1));
    assert_eq!(f.shell.tray_icons().iter().filter(|(i, _)| matches!(i, tray::TrayIcon::Program(_))).count(), 1);
    // None hidden: no ^.
    f.shell.set_tray(vec![program_icon("Anonymous", false)]);
    assert!(f.shell.chevron_rect().is_none());
}

#[test]
fn dragging_an_icon_out_of_the_grid_keeps_it_on_the_taskbar_and_onto_the_chevron_hides_it_across_restarts() {
    let mut f = fixture("overflow-drag");
    let icons = vec![trayw_icon(1, false), trayw_icon(2, false)];
    f.shell.set_tray(icons.clone());
    let chevron = f.shell.chevron_rect().unwrap();
    click(&mut f.shell, center(chevron));
    let (_, cells) = f.shell.overflow_grid().unwrap();
    let from = center(cells[1].1);
    // Pressed, moved a little: still a click (its program hears it).
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    f.shell.pointer_move(from.0 + 3, from.1);
    assert_eq!(f.shell.pointer_up(from.0 + 3, from.1, Button::Left, false), PointerOutcome::Tray(1, TrayEvent::Up(Button::Left)));
    // Dragged onto the taskbar: no button up for the program; kept on the
    // taskbar, the grid closed, ^ still there for the other.
    f.shell.pointer_down(from.0, from.1, Button::Left, false, &[]);
    assert!(f.shell.pointer_move(from.0 + 10, from.1 - 10));
    assert!(f.shell.pointer_move(chevron.right + 40, 690));
    assert_eq!(f.shell.pointer_up(chevron.right + 40, 690, Button::Left, false), PointerOutcome::Handled);
    assert!(!f.shell.overflow_open());
    assert!(f.shell.on_bar(1) && !f.shell.on_bar(0));
    assert_eq!(promoted_kept(&f.shell, 2), Some(1));
    assert_eq!(f.shell.hover_target(), None, "no tip left from where the drag began");
    let on_bar = f.shell.tray_icon_rect(1);
    assert!(on_bar.top > 700 - TASKBAR_HEIGHT && on_bar.left > f.shell.chevron_rect().unwrap().right);
    assert_eq!(f.shell.tray_icon_at(center(on_bar).0, center(on_bar).1), Some(tray::TrayIcon::Program(1)));
    // A restart (a new shell, the programs adding their icons again):
    // the choice kept.
    let mut again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    again.set_screen(1024, 700);
    again.set_tray(icons.clone());
    assert!(again.on_bar(1) && !again.on_bar(0));
    // Dragged from the taskbar: the grid opens to drop it into; dropped on
    // ^, hidden again and the grid closes.
    let at = center(again.tray_icon_rect(1));
    again.pointer_down(at.0, at.1, Button::Left, false, &[]);
    assert!(again.pointer_move(at.0 - 8, at.1 - 8));
    assert!(again.overflow_open(), "opened for the drag");
    let chevron = center(again.chevron_rect().unwrap());
    again.pointer_move(chevron.0, chevron.1);
    again.pointer_up(chevron.0, chevron.1, Button::Left, false);
    assert!(!again.on_bar(1) && !again.overflow_open());
    assert_eq!(promoted_kept(&again, 2), Some(0));
    // Esc puts a dragged icon back where it was; dropped elsewhere it
    // stays too.
    let chevron = again.chevron_rect().unwrap();
    click(&mut again, center(chevron));
    let (_, cells) = again.overflow_grid().unwrap();
    let from = center(cells[0].1);
    again.pointer_down(from.0, from.1, Button::Left, false, &[]);
    again.pointer_move(from.0, from.1 - 30);
    press(&mut again, Key::Escape);
    again.pointer_up(chevron.right + 40, 690, Button::Left, false);
    assert!(!again.on_bar(0));
    again.pointer_down(from.0, from.1, Button::Left, false, &[]);
    again.pointer_move(300, 300);
    again.pointer_up(300, 300, Button::Left, false);
    assert!(!again.on_bar(0), "dropped on the desktop: back behind ^");
}

#[test]
fn settings_taskbar_lists_every_program_that_showed_an_icon_and_its_switch_moves_it() {
    let mut f = fixture("overflow-settings");
    assert_eq!(settings::section_of_page("taskbar"), (Some(settings::Section::Taskbar), false));
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, false)]);
    // ^'s right button opens the page.
    let chevron = f.shell.chevron_rect().unwrap();
    right_click(&mut f.shell, center(chevron));
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar));
    let page = |f: &Fixture| f.shell.settings().unwrap().taskbar.as_ref().expect("shown").rows.clone();
    assert_eq!(page(&f).iter().map(|r| (r.name.as_str(), r.promoted)).collect::<Vec<_>>(), [("TRAYW.EXE, icon 1", false), ("TRAYW.EXE, icon 2", false)]);
    assert!(page(&f)[0].detail.starts_with("OTW tray test 1"));
    // Its switch: on the taskbar at once.
    let switch = f.shell.settings().unwrap().taskbar.as_ref().unwrap().switch_rect(1).unwrap();
    click(&mut f.shell, center(switch));
    assert!(f.shell.on_bar(1) && !f.shell.on_bar(0));
    assert!(page(&f)[1].promoted);
    // The programs exited: their icons go, nothing is left on the taskbar,
    // and the page still lists them (they showed one once).
    f.shell.set_tray(Vec::new());
    assert!(f.shell.chevron_rect().is_none());
    assert_eq!(page(&f).len(), 2);
    // The keyboard: Shift+Tab back to the first row's switch, Space
    // shows it.
    f.shell.focus_settings();
    f.shell.key(Key::Tab, Mods { shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Char(' '));
    assert_eq!(promoted_kept(&f.shell, 1), Some(1));
    // "Always show all icons on the taskbar": no ^, every icon shows; off
    // again, the choices are as they were.
    let mut icons = vec![trayw_icon(1, false), trayw_icon(2, false), trayw_icon(3, false)];
    f.shell.set_tray(icons.clone());
    assert!(!f.shell.on_bar(2));
    let all = f.shell.settings().unwrap().taskbar.as_ref().unwrap().show_all_rect();
    click(&mut f.shell, center(all));
    assert!(f.shell.chevron_rect().is_none() && (0..3).all(|i| f.shell.on_bar(i)));
    let explorer = format!("{}\\{}", f.shell.user_key(), notify_settings::EXPLORER);
    assert_eq!(crate::win32::registry::query(&explorer, "EnableAutoTray").map(|(_, d)| d), Some(vec![0, 0, 0, 0]));
    click(&mut f.shell, center(all));
    icons.pop();
    f.shell.set_tray(icons);
    assert!(f.shell.on_bar(0) && f.shell.on_bar(1));
    assert!(f.shell.chevron_rect().is_none(), "nothing hidden");
}

#[test]
fn the_keyboard_reaches_the_chevron_and_every_hidden_icon() {
    let mut f = fixture("overflow-keys");
    f.shell.set_tray((1..=5).map(|id| trayw_icon(id, false)).collect());
    // Win+B: on ^ first.
    logo(&mut f.shell, 'b', false);
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Chevron));
    assert_eq!(f.shell.spoken().as_deref(), Some("Show hidden icons, button, collapsed"));
    // Enter: the grid (three wide), the keyboard on its first icon.
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.overflow_open());
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 1, notification area icon"));
    // The arrows move in the grid; the focused one's ring and tip show.
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Down);
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 5, notification area icon"));
    let (tip, cell) = f.shell.overflow_focused().expect("its ring shows");
    assert_eq!(tip, "OTW tray test 5");
    assert_eq!(paint_top(&f.shell).get(cell.left - 2, cell.top + 4), Some(theme::ring()));
    // Enter: its NIN_KEYSELECT, at its cell; the grid closes and the
    // keyboard is its program's.
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_tray_events(), [(4, TrayEvent::KeySelect, center(cell))]);
    assert!(!f.shell.overflow_open() && f.shell.tray_focus.is_none());
    // The menu key: WM_CONTEXTMENU; Esc goes back to ^.
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::Char(' '));
    press(&mut f.shell, Key::Apps);
    let first = f.shell.take_tray_events();
    assert_eq!(first.iter().map(|e| (e.0, e.1)).collect::<Vec<_>>(), [(0, TrayEvent::ContextKey)]);
    logo(&mut f.shell, 'b', false);
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.overflow_open());
    assert_eq!(f.shell.tray_focus, Some(tray::TrayIcon::Chevron));
    // NIM_SETFOCUS on a hidden icon: the grid, the keyboard on it.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.focus_program_icon(2));
    assert_eq!(f.shell.spoken().as_deref(), Some("OTW tray test 3, notification area icon"));
    // Shift+F10 on ^: the page where icons are chosen.
    press(&mut f.shell, Key::Escape);
    f.shell.key(Key::F10, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.shell.settings().map(|w| w.section), Some(settings::Section::Taskbar));
}

#[test]
fn a_hidden_icon_calling_attention_lights_the_chevron_once_and_the_first_run_hint_shows_once() {
    use std::time::Duration;
    let mut f = fixture("overflow-attention");
    f.shell.set_tray(vec![program_icon("On the taskbar", false), trayw_icon(1, false)]);
    // The first icon behind ^: the hint above it, said once for the user.
    let hint = f.shell.hint_rect().expect("the hint shows");
    assert!(hint.bottom < 700 - TASKBAR_HEIGHT);
    assert_eq!(paint_top(&f.shell).get(hint.left + 20, hint.bottom - 3), Some(theme::raised()));
    let shown = f.shell.overflow.hint.unwrap();
    assert!(!f.shell.tick_overflow(shown + overflow::HINT - Duration::from_millis(1)));
    assert!(f.shell.tick_overflow(shown + overflow::HINT));
    assert!(f.shell.hint_rect().is_none());
    let mut again = Shell::new(Some(Volume::Host(f.root.join("C"))), Vec::new());
    again.set_screen(1024, 700);
    again.set_tray(vec![trayw_icon(1, false)]);
    assert!(again.hint_rect().is_none(), "once per user");
    // A program's notice up there (its balloon at start, most likely):
    // the hint waits until it goes, then shows its full time.
    let now = crate::shell::now();
    f.shell.overflow.hint = Some(now);
    f.shell.show_notice(super::notifications::balloon_notice("TRAYW.EXE", 9, "TRAYW", "The icon is in the notification area", 0, None), None);
    f.shell.tick_notices_now();
    assert!(f.shell.hint_rect().is_none(), "not under the notice");
    let later = now + overflow::HINT + Duration::from_secs(5);
    assert!(!f.shell.tick_overflow(later));
    assert!(f.shell.hide_notice(9));
    assert!(f.shell.hint_rect().is_some());
    assert!(!f.shell.tick_overflow(later + overflow::HINT - Duration::from_millis(1)), "its time from when the notice went");
    // A click dismisses it at once.
    f.shell.overflow.hint = Some(crate::shell::now());
    click(&mut f.shell, (300, 300));
    assert!(f.shell.hint_rect().is_none());
    // A balloon from the hidden icon: ^ lights up once, for a moment.
    f.shell.program_icon_attention(0);
    assert!(f.shell.overflow.flash.is_none(), "not for an icon on the taskbar");
    f.shell.program_icon_attention(1);
    let lit = f.shell.overflow.flash.expect("lit");
    let chevron = f.shell.chevron_rect().unwrap();
    assert_eq!(paint_top(&f.shell).get(chevron.left - 2, chevron.top + 8), Some(theme::taskbar_flash()));
    f.shell.program_icon_attention(1);
    assert_eq!(f.shell.overflow.flash, Some(lit), "not again while lit");
    assert!(f.shell.tick_overflow(lit + overflow::FLASH));
    assert!(f.shell.overflow.flash.is_none());
    assert_ne!(paint_top(&f.shell).get(chevron.left - 2, chevron.top + 8), Some(theme::taskbar_flash()));
}

#[test]
fn the_grid_of_hidden_icons_and_the_notification_centre_are_never_open_together() {
    let mut f = fixture("overflow-centre");
    f.shell.set_tray(vec![trayw_icon(1, false)]);
    f.shell.open_centre(false);
    assert!(f.shell.notify.centre.is_some());
    let chevron = center(f.shell.chevron_rect().unwrap());
    click(&mut f.shell, chevron);
    assert!(f.shell.overflow_open() && f.shell.notify.centre.is_none(), "^ closes the centre");
    f.shell.open_centre(false);
    assert!(f.shell.notify.centre.is_some() && !f.shell.overflow_open(), "the bell closes the grid");
}

#[test]
fn the_slots_published_for_new_icons_start_after_the_chevron_and_carry_the_kept_choices() {
    use crate::win32::notifyicon::{normal_path, Kept};
    let mut f = fixture("overflow-slots");
    // Two new icons: both behind ^, none on the taskbar; a new one would
    // be at ^ (#599).
    f.shell.set_tray(vec![trayw_icon(1, false), trayw_icon(2, false)]);
    let slots = f.shell.program_icon_slots();
    assert!(!slots.show_all && slots.kept.is_empty());
    assert_eq!(Some(slots.chevron(0)), f.shell.chevron_rect());
    assert!(!slots.on_bar("C:\\TRAYW.EXE", 3, None));
    // The second kept on the taskbar: its slot is the last, ^ a slot
    // further left, and a new copy's icon 2 goes on the taskbar too.
    let key = f.shell.overflow.keys[1].clone().unwrap();
    f.shell.promote_key(&key, true);
    let slots = f.shell.program_icon_slots();
    assert_eq!(slots.rect(0, 1), f.shell.tray_icon_rect(1));
    assert_eq!(Some(slots.chevron(1)), f.shell.chevron_rect());
    assert_eq!(slots.kept, [Kept { exe: normal_path("C:\\TRAYW.EXE"), id: 2, guid: None }]);
    assert!(slots.on_bar("c:\\trayw.exe", 2, None) && !slots.on_bar("C:\\TRAYW.EXE", 1, None));
    assert!(!slots.grid_open);
    // "Always show all icons on the taskbar": every new icon shows.
    f.shell.set_show_all_icons(true);
    let slots = f.shell.program_icon_slots();
    assert!(slots.show_all && slots.on_bar("C:\\OTHER.EXE", 1, None));
    assert_eq!(f.shell.program_icon_rects(), [slots.rect(0, 2), slots.rect(1, 2)]);
}

#[test]
fn the_bridge_keeps_each_programs_choice_by_its_executable_and_publishes_where_hidden_icons_are() {
    use crate::win32::notifyicon::{self, Balloon, TrayIcon};
    use tray_bridge::Bridge;
    let _placed = TRAY_PLACED.lock().unwrap_or_else(::std::sync::PoisonError::into_inner);
    let mut f = fixture("overflow-bridge");
    let mut first = crate::win32::GuiState::default();
    first.tray.push(TrayIcon { hwnd: 0x100, id: 1, callback: 0x8001, tip: "First".into(), ..TrayIcon::default() });
    let mut second = crate::win32::GuiState::default();
    second.tray.push(TrayIcon { hwnd: 0x200, id: 2, callback: 0x8001, tip: "Second".into(), ..TrayIcon::default() });
    let mut bridge = Bridge::default();
    bridge.begin(vec![(10, 0), (20, 0)]);
    bridge.add(10, "TRAYW.EXE", &mut first, 0x1000, "C:\\TRAYW.EXE");
    bridge.add(20, "TRAYW.EXE", &mut second, 0x2000, "C:\\TRAYW.EXE");
    bridge.finish(&mut f.shell);
    // Told apart by their program and uID: both behind ^, which is where
    // Shell_NotifyIconGetRect says they are.
    assert_eq!(f.shell.tray.iter().map(|t| (t.exe.as_str(), t.id)).collect::<Vec<_>>(), [("C:\\TRAYW.EXE", 1), ("C:\\TRAYW.EXE", 2)]);
    let chevron = f.shell.chevron_rect().unwrap();
    assert_eq!(notifyicon::placed(0x1000, 0x100, 1, None), Some(chevron));
    // The grid opens: published again at the next step, at their cells.
    click(&mut f.shell, center(chevron));
    let _ = bridge.take(&mut f.shell);
    let (_, cells) = f.shell.overflow_grid().unwrap();
    assert_eq!(notifyicon::placed(0x2000, 0x200, 2, None), Some(cells[1].1));
    // The second shown on the taskbar: there, and the first's choice
    // stays its own.
    f.shell.close_overflow();
    let key = f.shell.overflow.keys[1].clone().unwrap();
    f.shell.promote_key(&key, true);
    let _ = bridge.take(&mut f.shell);
    assert_eq!(notifyicon::placed(0x2000, 0x200, 2, None), Some(f.shell.tray_icon_rect(1)));
    assert!(f.shell.tray_icon_rect(1).left > chevron.left);
    assert_eq!(notifyicon::placed(0x1000, 0x100, 1, None), f.shell.chevron_rect());
    // A balloon from the hidden one lights ^ up.
    first.tray_requests.balloons.push(Balloon { hwnd: 0x100, id: 1, title: "Hi".into(), text: "There".into(), flags: 0 });
    bridge.begin(vec![(10, 1), (20, 0)]);
    bridge.add(10, "TRAYW.EXE", &mut first, 0x1000, "C:\\TRAYW.EXE");
    bridge.add(20, "TRAYW.EXE", &mut second, 0x2000, "C:\\TRAYW.EXE");
    bridge.finish(&mut f.shell);
    assert!(f.shell.overflow.flash.is_some());
    notifyicon::publish(Vec::new(), None, 0, &[]);
}

#[test]
fn programs_icons_keep_their_order_as_their_windows_come_to_the_front() {
    use tray_bridge::{steady_order, Owner};
    let icon = |program: u64, id: u32| Owner { program, pid: program as u32, hwnd: 0x10, id };
    let (a, b, c) = (icon(1, 1), icon(2, 1), icon(3, 1));
    // B's window came to the front: the desktop gathers A, C, B; the
    // taskbar keeps A, B, C.
    let now = [a, c, b];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, b, c]);
    // A new program's icon goes last; a second icon of A after A's.
    let (d, a2) = (icon(4, 1), icon(1, 2));
    let now = [d, b, a, a2, c];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, a2, b, c, d]);
    // One gone: the others stay in order.
    let now = [c, a];
    assert_eq!(steady_order(&[a, b, c], &now).iter().map(|&i| now[i]).collect::<Vec<_>>(), [a, c]);
}

// ── Screenshots (#504) ───────────────────────────────────────────────────

/// A 1024x700 screen, each pixel a colour of its own, with a program's
/// window in use at (100,100) 300x200 and one behind it.
fn screen_shot() -> capture::Frozen {
    let (w, h) = (1024, 700);
    let mut image = Surface::new(w, h, 32);
    for y in 0..h {
        for x in 0..w {
            image.pixels[(y * w + x) as usize] = ((x & 0xFF) as u32) << 16 | ((y & 0xFF) as u32) << 8 | ((x >> 8) << 4 | (y >> 8)) as u32;
        }
    }
    capture::Frozen {
        image,
        pointer: (500, 400),
        shape: cursor::Shape::Arrow,
        windows: vec![
            capture::Target { rect: Rect::sized(600, 300, 200, 100), title: "A tooltip".into() },
            capture::Target { rect: Rect::sized(100, 100, 300, 200), title: "Untitled - Notepad".into() },
            capture::Target { rect: Rect::sized(50, 50, 600, 500), title: "Behind".into() },
        ],
        active: Some(1),
        monitors: vec![Rect::sized(0, 0, w, h)],
    }
}

/// The screenshots saved, by name.
fn screenshots_saved(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(disk(f, "My Documents/Screenshots"))
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn saved_picture(f: &Fixture, name: &str) -> Surface {
    capture::from_png(&std::fs::read(disk(f, &format!("My Documents/Screenshots/{name}"))).unwrap()).expect("a PNG")
}

/// The part of the screen shot at `rect`, as the picture should be.
fn expected(frozen: &capture::Frozen, rect: Rect) -> Vec<u32> {
    let mut out = Vec::new();
    for y in rect.top..rect.bottom {
        for x in rect.left..rect.right {
            out.push(frozen.image.pixels[(y * frozen.image.width + x) as usize]);
        }
    }
    out
}

/// Two paints are the same picture; where they are not, says where: the
/// box of the pixels that differ and the first of them (#909), which a
/// dump of two million pixels does not.
fn assert_same_picture(got: &Surface, want: &Surface) {
    assert_eq!((got.width, got.height), (want.width, want.height));
    let w = got.width as usize;
    let differing: Vec<usize> = (0..got.pixels.len()).filter(|&i| got.pixels[i] != want.pixels[i]).collect();
    let Some(&first) = differing.first() else { return };
    let (xs, ys) = (differing.iter().map(|i| i % w), differing.iter().map(|i| i / w));
    panic!(
        "{} pixels differ, in x {}..={} y {}..={}; the first at ({}, {}): {:#010x} against {:#010x}",
        differing.len(),
        xs.clone().min().unwrap(),
        xs.max().unwrap(),
        ys.clone().min().unwrap(),
        ys.max().unwrap(),
        first % w,
        first / w,
        got.pixels[first],
        want.pixels[first]
    );
}

/// #909: the taskbar's clock is painted from the time, so two paints of
/// the shell either side of a minute's change are not the same picture.
/// A test's own clock stands still (`fixture`), and the two are.
#[test]
fn the_tests_clock_stands_still_between_two_paints_of_the_shell() {
    let f = fixture("still-clock");
    let now = crate::win32::clock::now_us();
    let first = paint_top(&f.shell);
    std::thread::sleep(std::time::Duration::from_millis(2));
    assert_eq!(crate::win32::clock::now_us(), now);
    assert_same_picture(&paint_top(&f.shell), &first);
    // A minute on, the clock reads otherwise, and nothing else does.
    crate::win32::clock::set_now_us(now + 60_000_000);
    let later = paint_top(&f.shell);
    let clock = f.shell.clock_rect();
    let differ: Vec<(i32, i32)> = (0..later.height).flat_map(|y| (0..later.width).map(move |x| (x, y))).filter(|&(x, y)| later.get(x, y) != first.get(x, y)).collect();
    assert!(!differ.is_empty(), "the minute shows");
    assert!(differ.iter().all(|&(x, y)| clock.contains(x, y)), "only the clock changed: {clock:?}, {:?}", differ.first());
    crate::win32::clock::set_now_us(now);
    assert_same_picture(&paint_top(&f.shell), &first);
}

/// #1055: the tray's speaker and the quick settings' volume slider are
/// painted from the master volume, and the tests of one process share the
/// system's mixer: another test turning it down and muting it between two
/// paints changed the night light test's frame. A shell test's mixer is
/// its own: what another thread does to the system's does not reach it.
#[test]
fn a_shell_tests_mixer_is_its_own_and_another_tests_volume_does_not_show() {
    let mut f = fixture("own-mixer");
    let speaker = f.shell.speaker_icon_rect().expect("the speaker");
    click(&mut f.shell, center(speaker));
    assert!(f.shell.quick.is_some(), "the slider shows");
    let first = paint_top(&f.shell);
    let master = || crate::audio::mixer::with(|m| (m.volume, m.muted));
    // Another test (thread) turns the system's mixer down and mutes it,
    // as the sound tests do; then puts it back.
    let elsewhere = |volume, muted| {
        std::thread::spawn(move || {
            let _sound = crate::win32::audio::TEST_MIXER.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            crate::audio::mixer::with(|m| {
                let was = (m.volume, m.muted);
                m.set_master(volume, muted);
                was
            })
        })
        .join()
        .unwrap()
    };
    let was = elsewhere(0.1, true);
    assert_eq!(master(), (1.0, false), "the test's own");
    assert_same_picture(&paint_top(&f.shell), &first);
    elsewhere(was.0, was.1);
    // Its own changes do show.
    crate::audio::mixer::with(|m| m.set_master(0.1, true));
    let quiet = paint_top(&f.shell);
    assert_ne!(quiet.pixels, first.pixels);
    assert!(frame_difference(&f.shell, &first, &quiet).contains("Speaker"), "{}", frame_difference(&f.shell, &first, &quiet));
}

#[test]
fn print_screen_freezes_the_screen_a_drag_takes_a_region_and_it_is_copied_saved_and_noticed() {
    // Its two paints have the tray's speaker, drawn from the mixer: a
    // sound test muting the system's between the two changed 22 or 34
    // pixels of the speaker (its waves, x 856..=862 y 680..=691) and
    // nothing else (#909). The test's own mixer (`fixture`) keeps still.
    let mut f = fixture("shot-region");
    // A program is in use.
    f.shell.focus_program();
    let mut plain = Surface::new(1024, 700, 32);
    f.shell.paint(&mut plain, Layer::Top, &[]);
    // Print Screen: the desktop is asked for the screen; nothing else yet.
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    assert!(f.shell.wants_screen() && !f.shell.capturing());
    // The screen is composed as it was: nothing of the capture is drawn
    // while it is taken. Then the overlay comes up over it, with the
    // keyboard and the pointer.
    let mut taken = Surface::new(1024, 700, 32);
    f.shell.paint(&mut taken, Layer::Top, &[]);
    assert_same_picture(&taken, &plain);
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    assert!(f.shell.capturing() && f.shell.wants_keyboard());
    // The program in use stays in use: it has the keyboard again after.
    assert!(!f.shell.has_focus());
    assert_eq!(f.shell.cursor(700, 600, true), Some(cursor::Shape::Cross));
    assert_eq!(f.shell.capture_spoken().unwrap(), "Screen capture, region. Drag to select an area, or press an arrow key for one to move with the keys. Tab for the toolbar, Escape cancels.");
    // A drag: the region, its pixels exact.
    f.shell.pointer_down(120, 150, Button::Left, true, &[]);
    assert!(f.shell.pointer_move(319, 249));
    f.shell.pointer_up(319, 249, Button::Left, true);
    assert!(!f.shell.capturing());
    let names = screenshots_saved(&f);
    assert_eq!(names.len(), 1);
    assert!(names[0].starts_with("Screenshot ") && names[0].ends_with(".png"), "{names:?}");
    let picture = saved_picture(&f, &names[0]);
    let rect = Rect::new(120, 150, 320, 250);
    assert_eq!((picture.width, picture.height), (200, 100));
    assert_eq!(picture.pixels, expected(&frozen, rect));
    // On the clipboard: CF_DIB (programs get CF_BITMAP from it) and PNG.
    let (dib, png) = super::clipboard().with(|c| {
        let find = |f: crate::win32::clipboard::ClipFormat| c.entries.iter().find(|(k, _)| *k == f).map(|(_, d)| d.clone());
        (find(crate::win32::clipboard::ClipFormat::Standard(crate::win32::clipboard::CF_DIB)), find(crate::win32::clipboard::ClipFormat::Named("PNG".into())))
    });
    if let (Some(dib), Some(png)) = (dib, png) {
        // (Another test may have used the clipboard since.)
        if dib.len() == 40 + 200 * 100 * 3 {
            assert_eq!(crate::win32::clipboard::dib_to_surface(&dib).unwrap().pixels, picture.pixels);
            assert_eq!(capture::from_png(&png).unwrap().pixels, picture.pixels);
        }
    }
    // The notice: its thumbnail, open on a click, Copy and Save as.
    let listed = &f.shell.notices().list[0];
    assert_eq!(listed.app, notice::App::screenshots());
    assert_eq!(listed.title, "Screenshot copied and saved");
    assert_eq!(listed.text, format!("My Documents\\Screenshots\\{} (200 \u{d7} 100). Click to open it.", names[0]));
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    assert_eq!(listed.action, notice::Action::OpenFile(guest.clone()));
    assert_eq!(listed.choices.iter().map(|c| (c.label.as_str(), c.action.clone())).collect::<Vec<_>>(), [("Edit", notice::Action::Edit(guest.clone())), ("Copy", notice::Action::CopyPicture(guest.clone())), ("Copy path", notice::Action::CopyPath(guest.clone())), ("Save as...", notice::Action::SaveAs(guest))]);
    let thumb = listed.picture.as_ref().expect("a thumbnail");
    assert_eq!((thumb.width, thumb.height), (200, 100), "a small picture as it is");
    assert!(!listed.sound);
    // The region is offered next time.
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().selection, Some(rect));
    assert!(f.shell.key(Key::Escape, Mods::default()));
    assert!(!f.shell.capturing());
    assert_eq!(screenshots_saved(&f).len(), 1, "Esc: nothing taken");
}

#[test]
fn alt_print_screen_takes_the_window_in_use_and_win_print_screen_every_screen_at_once() {
    let mut f = fixture("shot-keys");
    f.shell.focus_program();
    f.shell.key(Key::PrintScreen, Mods { alt: true, ..Mods::default() });
    // At once: the keyboard stays with the program.
    assert!(!f.shell.wants_keyboard());
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    assert!(!f.shell.capturing(), "no overlay");
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&frozen, Rect::sized(100, 100, 300, 200)));
    assert!(f.shell.notices().list[0].text.contains("(300 \u{d7} 200)"));
    // Win+Print Screen: the whole screen.
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    assert_eq!(names.len(), 2, "a second name, not the first written over: {names:?}");
    let whole = names.iter().map(|n| saved_picture(&f, n)).find(|p| p.width == 1024).expect("the whole screen");
    assert_eq!(whole.pixels, frozen.image.pixels);
    // With the shell's own window in use (Settings), Alt+Print Screen takes it.
    f.shell.open_settings(settings::Section::Display);
    f.shell.focus_settings();
    let settings_rect = f.shell.settings.as_ref().unwrap().rect;
    f.shell.key(Key::PrintScreen, Mods { alt: true, ..Mods::default() });
    f.shell.screen_taken(frozen);
    assert!(f.shell.notices().list[0].text.contains(&format!("({} \u{d7} {})", settings_rect.width(), settings_rect.height())));
}

#[test]
fn win_shift_s_opens_the_overlay_the_keyboard_alone_takes_a_window_and_the_choices_are_kept() {
    let mut f = fixture("shot-keyboard");
    f.shell.focus_program();
    let win_shift = Mods { logo: true, shift: true, ..Mods::default() };
    assert!(!f.shell.wants_keyboard());
    assert!(f.shell.key(Key::Char('S'), win_shift));
    // The keyboard is the overlay's from the key on, before the screen is
    // taken: the desktop, asking right after it, tells the program that
    // had it that Shift came up. (In a VM it asked before, Paint kept
    // Shift down, and its next Ctrl+V pasted nothing.)
    assert!(f.shell.wants_keyboard() && !f.shell.capturing());
    f.shell.screen_taken(screen_shot());
    assert!(f.shell.capturing());
    // W: window mode; the window in front first, the arrows go on.
    press(&mut f.shell, Key::Char('w'));
    let spoken = f.shell.capture_spoken().unwrap();
    assert!(spoken.starts_with("Screen capture, window. "), "{spoken}");
    let session = f.shell.capture_session().unwrap();
    // (The pointer at (500,400) is over the window behind.)
    assert_eq!(session.window, Some(2));
    press(&mut f.shell, Key::Up);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.capturing());
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&screen_shot(), Rect::sized(100, 100, 300, 200)));
    // Window mode is what the overlay opens in next time, from the
    // registry.
    assert_eq!(f.shell.capture_options().mode, capture::Mode::Window);
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().options.mode, capture::Mode::Window);
    // Programs' keys are not taken by the overlay's letters elsewhere:
    // Esc closes it, and a W after goes nowhere near it.
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.capturing() && !f.shell.wants_screen());
}

#[test]
fn a_delay_counts_down_without_the_keyboard_and_takes_the_screen_again_when_the_time_is_up() {
    let mut f = fixture("shot-delay");
    f.shell.key(Key::PrintScreen, Mods::default());
    f.shell.screen_taken(screen_shot());
    // D: three seconds; a drag picks the region.
    press(&mut f.shell, Key::Char('d'));
    f.shell.pointer_down(10, 400, Button::Left, true, &[]);
    f.shell.pointer_up(59, 449, Button::Left, true);
    assert!(!f.shell.capturing() && screenshots_saved(&f).is_empty(), "not yet");
    assert_eq!(f.shell.capture_countdown(), Some(3));
    // The programs have the keyboard meanwhile (a menu can be opened).
    f.shell.focus_program();
    assert!(!f.shell.wants_keyboard());
    let now = crate::shell::now();
    f.shell.capture_tick(now + Duration::from_millis(1100));
    assert_eq!(f.shell.capture_countdown(), Some(2));
    // The countdown is drawn, and never in the picture: the screen is
    // taken once it is gone.
    let mut with = Surface::new(1024, 700, 32);
    f.shell.paint(&mut with, Layer::Top, &[]);
    assert!(f.shell.capture_tick(now + Duration::from_secs(4)));
    assert!(f.shell.wants_screen() && f.shell.capture_countdown().is_none());
    let mut without = Surface::new(1024, 700, 32);
    f.shell.paint(&mut without, Layer::Top, &[]);
    assert_ne!(with.pixels, without.pixels);
    // The screen now (a menu opened): that is what is saved.
    let mut later = screen_shot();
    for p in &mut later.image.pixels {
        *p ^= 0x00FF_00FF;
    }
    f.shell.screen_taken(later.clone());
    let names = screenshots_saved(&f);
    assert_eq!(saved_picture(&f, &names[0]).pixels, expected(&later, Rect::new(10, 400, 60, 450)));
    // A countdown is called off by Print Screen, or a click on it.
    f.shell.start_capture(screenshots::After::AllScreens, 5);
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    assert!(f.shell.capture_countdown().is_none() && !f.shell.wants_screen());
    f.shell.start_capture(screenshots::After::AllScreens, 5);
    let (pill, _) = capture::countdown(Rect::sized(0, 0, 1024, 700), 5, panel::Scale::NORMAL);
    click(&mut f.shell, center(pill));
    assert!(f.shell.capture_countdown().is_none());
    assert_eq!(screenshots_saved(&f).len(), 1);
}

#[test]
fn the_notice_opens_copies_and_saves_the_screenshot_as_png_or_bmp() {
    let mut f = fixture("shot-notice");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    // Its card shows the thumbnail.
    assert!(f.shell.tick_notice(crate::shell::now()));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).unwrap();
    assert!(card.height() > 100, "the card has room for the picture: {card:?}");
    // Save as: a path to type; .bmp saves a bitmap.
    let save = f.shell.banner_parts().into_iter().find(|i| i.name == "Save as...").unwrap().rect;
    click(&mut f.shell, center(save));
    assert_eq!(f.shell.dialog_title(), Some("Save screenshot as"));
    let DialogKind::SaveAs { edit, .. } = &f.shell.dialog.as_ref().unwrap().kind else { panic!("the save dialog") };
    assert_eq!(edit.text, guest);
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    let bmp = std::fs::read(disk(&f, "My Documents/shot.bmp")).unwrap();
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(crate::win32::clipboard::dib_to_surface(&bmp[14..]).unwrap().pixels, frozen.image.pixels);
    // A name without .png gets it; a file there already is not written
    // over: the dialog stays and says so.
    f.shell.screenshot_action(notice::Action::SaveAs(guest.clone()));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\copy");
    press(&mut f.shell, Key::Enter);
    assert_eq!(capture::from_png(&std::fs::read(disk(&f, "My Documents/copy.png")).unwrap()).unwrap().pixels, frozen.image.pixels);
    f.shell.screenshot_action(notice::Action::SaveAs(guest.clone()));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\copy.png");
    press(&mut f.shell, Key::Enter);
    let dialog = f.shell.dialog.as_ref().expect("still asking");
    assert!(dialog.lines.join(" ").contains("'copy.png' already exists"), "{:?}", dialog.lines);
    press(&mut f.shell, Key::Escape);
    // Copy path: its path, as text, one click.
    f.shell.screenshot_action(notice::Action::CopyPath(guest.clone()));
    assert_eq!(launcher::clipboard_text().as_deref(), Some(guest.as_str()));
    // Open: nothing else opens .png files here, so the shell's picture
    // viewer (#616); its O opens the folder with it chosen.
    f.shell.screenshot_action(notice::Action::OpenFile(guest.clone()));
    let viewer = f.shell.viewer().expect("the picture viewer");
    assert_eq!(viewer.path(), guest);
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, frozen.image.pixels);
    press(&mut f.shell, Key::Char('o'));
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents\\Screenshots"));
    let explorer = f.shell.explorer.as_ref().unwrap();
    assert_eq!(explorer.entries[explorer.selected.unwrap()].name, names[0]);
    f.shell.close_viewer();
    // A file gone: said so.
    std::fs::remove_file(disk(&f, &format!("My Documents/Screenshots/{}", names[0]))).unwrap();
    f.shell.screenshot_action(notice::Action::CopyPicture(guest));
    assert_eq!(f.shell.dialog_title(), Some("Screenshots"));
}

#[test]
fn a_standard_user_saves_screenshots_in_their_pictures_and_save_as_where_they_may_not_says_so_and_stays() {
    // (In a VM a standard user's Save as to C:\ said "Access is denied" in a
    // message: the dialog was gone and the name typed with it.)
    let mut f = fixture("shot-standard");
    with_accounts(&mut f);
    create_first(&mut f, "Alice", "secret");
    add_account("Bob", "pw", AccountType::Standard);
    log_on_as(&mut f, 1, "pw");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    let dir = disk(&f, "Users/Bob/Pictures/Screenshots");
    let names: Vec<String> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names.len(), 1, "in Bob's own Pictures");
    let guest = format!("C:\\Users\\Bob\\Pictures\\Screenshots\\{}", names[0]);
    f.shell.screenshot_action(notice::Action::SaveAs(guest));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    let dialog = f.shell.dialog.as_ref().expect("the dialog stays");
    assert!(matches!(dialog.kind, DialogKind::SaveAs { .. }));
    assert!(dialog.lines.join(" ").contains("administrator's permission to save in C:\\"), "{:?}", dialog.lines);
    assert!(!disk(&f, "shot.bmp").exists());
    // Another folder, his own: saved.
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\Users\\Bob\\Documents\\shot.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    assert_eq!(&std::fs::read(disk(&f, "Users/Bob/Documents/shot.bmp")).unwrap()[..2], b"BM");
    end_accounts();
}

#[test]
fn the_quick_settings_screenshot_tile_closes_the_panel_and_opens_the_overlay_over_the_screen_without_it() {
    let mut f = fixture("shot-tile");
    let speaker = f.shell.tray_icon_rect_of(tray::TrayIcon::Speaker).expect("the speaker");
    click(&mut f.shell, center(speaker));
    let panel = f.shell.quick.as_ref().unwrap().rect;
    let mut before = Surface::new(1024, 700, 32);
    f.shell.paint(&mut before, Layer::Top, &[]);
    let tile = quick_item(&f.shell, quick::Id::Tile(quick::Tile::Screenshot));
    click(&mut f.shell, center(tile));
    // The panel is gone before the screen is taken: it is not in it.
    assert!(f.shell.quick.is_none());
    assert!(f.shell.wants_screen());
    let mut screen = Surface::new(1024, 700, 32);
    f.shell.paint(&mut screen, Layer::Top, &[]);
    let inside = |s: &Surface| (panel.top..panel.bottom).flat_map(|y| (panel.left..panel.right).map(move |x| (x, y))).map(|(x, y)| s.pixels[(y * 1024 + x) as usize]).collect::<Vec<_>>();
    assert_ne!(inside(&before), inside(&screen), "the panel was drawn there, and is no longer");
    let mut plain = Surface::new(1024, 700, 32);
    fixture("shot-tile-plain").shell.paint(&mut plain, Layer::Top, &[]);
    // (Above the taskbar the speaker's tooltip, from the click that opened
    // the panel, may show: not the panel's.)
    let differ: Vec<(i32, i32)> = (panel.top..panel.bottom - 24).flat_map(|y| (panel.left..panel.right).map(move |x| (x, y))).filter(|&(x, y)| screen.pixels[(y * 1024 + x) as usize] != plain.pixels[(y * 1024 + x) as usize]).collect();
    assert!(differ.is_empty(), "nothing of it on the screen taken: {} differ, first {:?} last {:?} in {panel:?}", differ.len(), differ.first(), differ.last());
    f.shell.screen_taken(screen_shot());
    assert!(f.shell.capturing());
}

#[test]
fn the_launchers_take_a_screenshot_starts_the_overlay_or_the_full_screen() {
    let mut f = fixture("shot-launcher");
    f.shell.launcher_do(launcher::model::Do::Screenshot(capture::Mode::Window, 0));
    assert!(f.shell.wants_screen());
    f.shell.screen_taken(screen_shot());
    assert_eq!(f.shell.capture_session().unwrap().options.mode, capture::Mode::Window);
    press(&mut f.shell, Key::Escape);
    f.shell.launcher_do(launcher::model::Do::Screenshot(capture::Mode::Screen, 5));
    assert_eq!(f.shell.capture_countdown(), Some(5));
    assert!(f.shell.capture_tick(crate::shell::now() + Duration::from_secs(6)));
    f.shell.screen_taken(screen_shot());
    assert!(!f.shell.capturing());
    assert_eq!(screenshots_saved(&f).len(), 1);
}

#[test]
fn no_screenshot_over_the_log_on_or_locked_screen() {
    let mut f = fixture("shot-secure");
    f.shell.security_options();
    assert!(f.shell.secure_shown());
    f.shell.key(Key::PrintScreen, Mods::default());
    assert!(!f.shell.wants_screen());
}

// ── Markup (#615); a screenshot's notice after a restart (#617) ─────────

/// The clipboard's "PNG", as a picture, when it has one.
fn clipboard_png() -> Option<Surface> {
    use crate::win32::clipboard::ClipFormat;
    super::clipboard().with(|c| c.entries.iter().find(|(k, _)| *k == ClipFormat::Named("PNG".into())).map(|(_, d)| d.clone())).and_then(|png| capture::from_png(&png))
}

/// Whether the clipboard still holds the markup's picture as it put it
/// there (another test may have used it since): then its PNG is `picture`.
fn clipboard_follows(f: &Fixture, guest: &str, picture: &Surface) {
    let Some((path, sequence)) = f.shell.screenshots.copied.clone() else { panic!("copied") };
    assert_eq!(path, guest);
    if sequence == capture::clipboard_sequence(&super::clipboard()) {
        if let Some(png) = clipboard_png() {
            if sequence == capture::clipboard_sequence(&super::clipboard()) {
                assert_eq!(png.pixels, picture.pixels);
            }
        }
    }
}

#[test]
fn the_notices_edit_opens_the_markup_whose_blur_goes_over_the_file_its_thumbnail_and_the_clipboard() {
    let mut f = fixture("markup-notice");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    // The card's buttons: Edit first.
    assert!(f.shell.tick_notice(crate::shell::now()));
    let id = f.shell.notices().banners[0].notice.id;
    let card = f.shell.banner_rect(id).unwrap();
    let labels: Vec<String> = f.shell.banner_parts().into_iter().filter(|i| i.rect.height() < card.height() && i.name != "Dismiss").map(|i| i.name).collect();
    assert_eq!(labels, ["Edit", "Copy", "Copy path", "Save as..."]);
    let edit = f.shell.banner_parts().into_iter().find(|i| i.name == "Edit").unwrap().rect;
    click(&mut f.shell, center(edit));
    // (Used, the notice goes, as with its other buttons.)
    assert!(f.shell.notices().list.is_empty());
    let editor = f.shell.markup().expect("the markup window");
    assert_eq!(editor.path, guest);
    assert_eq!(editor.doc.picture().pixels, frozen.image.pixels);
    assert!(f.shell.wants_keyboard() && f.shell.has_focus());
    assert!(editor.rect.left >= 0 && editor.rect.right <= 1024 && editor.rect.bottom <= 700 - TASKBAR_HEIGHT, "{:?}", editor.rect);
    // A blur from the keyboard alone: B, an arrow key makes one in the
    // middle, Enter keeps it.
    press(&mut f.shell, Key::Char('b'));
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Enter);
    let spoken = f.shell.markup_spoken().unwrap();
    assert!(spoken.starts_with(&format!("Markup, {}, 1024 by 700 pixels, 1 change, not saved. Blur, pixelate.", names[0])), "{spoken}");
    let edited = f.shell.markup().unwrap().doc.picture().clone();
    let blurred = Rect::sized(256, 175, 512, 350);
    assert_ne!(edited.pixels[(300 * 1024 + 300) as usize], frozen.image.pixels[(300 * 1024 + 300) as usize]);
    // The clipboard held the screenshot: once the picture stays still it
    // holds the blurred one (never the clear one).
    assert_ne!(f.shell.screenshots.copied_version, f.shell.markup().unwrap().doc.version());
    f.shell.capture_tick(crate::shell::now() + Duration::from_secs(1));
    assert_eq!(f.shell.screenshots.copied_version, f.shell.markup().unwrap().doc.version());
    clipboard_follows(&f, &guest, &edited);
    // Ctrl+S: over the file; its pixels under the blur are gone.
    f.shell.key(Key::Char('s'), Mods { ctrl: true, ..Mods::default() });
    let saved = saved_picture(&f, &names[0]);
    assert_eq!(saved.pixels, edited.pixels);
    for y in 0..700 {
        for x in 0..1024 {
            let at = (y * 1024 + x) as usize;
            if !blurred.contains(x, y) {
                assert_eq!(saved.pixels[at], frozen.image.pixels[at], "outside the blur at {x}, {y}");
            } else {
                // A block of 87 pixels (a quarter of its height).
                let corner = (((y - 175) / 87 * 87 + 175) * 1024 + (x - 256) / 87 * 87 + 256) as usize;
                assert_eq!(saved.pixels[at], saved.pixels[corner], "one colour a block at {x}, {y}");
            }
        }
    }
    assert!(!f.shell.markup().unwrap().doc.dirty());
    // Copy, Ctrl+C: CF_DIB and PNG of it.
    f.shell.key(Key::Char('c'), Mods { ctrl: true, ..Mods::default() });
    clipboard_follows(&f, &guest, &edited);
    // Saved: Esc closes at once, and the keyboard is no longer its.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.markup().is_none() && !f.shell.markup_focused());
}

#[test]
fn the_overlays_then_edit_opens_the_markup_a_mouse_line_and_closing_with_changes_asks() {
    let mut f = fixture("markup-overlay");
    f.shell.focus_program();
    f.shell.key(Key::PrintScreen, Mods::default());
    let frozen = screen_shot();
    f.shell.screen_taken(frozen.clone());
    // E: then edit, kept for next time.
    press(&mut f.shell, Key::Char('e'));
    f.shell.pointer_down(120, 150, Button::Left, true, &[]);
    f.shell.pointer_move(319, 249);
    f.shell.pointer_up(319, 249, Button::Left, true);
    assert!(!f.shell.capturing());
    assert!(f.shell.capture_options().edit);
    let names = screenshots_saved(&f);
    let region = expected(&frozen, Rect::new(120, 150, 320, 250));
    let editor = f.shell.markup().expect("the markup window, at once");
    assert_eq!(editor.doc.picture().pixels, region);
    // In front of the program in use, with the keyboard.
    assert!(f.shell.has_focus() && f.shell.markup_focused());
    // A line by the mouse on the picture; Shift held makes it straight.
    let (x0, y0) = editor.to_screen((20, 20));
    let (x1, y1) = editor.to_screen((150, 80));
    f.shell.pointer_move(x0, y0);
    assert_eq!(f.shell.cursor(x0, y0, true), Some(cursor::Shape::Cross));
    f.shell.pointer_down(x0, y0, Button::Left, true, &[]);
    f.shell.pointer_move(x0 + 30, y0 + 40);
    assert!(f.shell.modifiers(Mods { shift: true, ..Mods::default() }), "Shift while drawing: redrawn");
    f.shell.pointer_move(x1, y1);
    f.shell.pointer_up(x1, y1, Button::Left, true);
    f.shell.modifiers(Mods::default());
    let editor = f.shell.markup().unwrap();
    assert!(matches!(editor.doc.last(), Some(markup::Mark::Stroke { points, .. }) if points == &vec![(20, 20), (150, 80)]), "{:?}", editor.doc.last());
    // A click on a program's window: the keyboard is the program's again;
    // a click on the window: its again.
    f.shell.pointer_down(1000, 10, Button::Left, true, &[]);
    f.shell.pointer_up(1000, 10, Button::Left, true);
    f.shell.focus_program();
    assert!(!f.shell.markup_focused() && !f.shell.key(Key::Char('h'), Mods::default()));
    let caption = f.shell.markup().unwrap().caption_rect();
    click(&mut f.shell, (caption.left + 40, caption.top + 5));
    assert!(f.shell.markup_focused());
    // Dragged by its caption, it moves.
    let rect = f.shell.markup().unwrap().rect;
    f.shell.pointer_down(caption.left + 40, caption.top + 5, Button::Left, false, &[]);
    f.shell.pointer_move(caption.left + 10, caption.top + 25);
    f.shell.pointer_up(caption.left + 10, caption.top + 25, Button::Left, false);
    assert_eq!(f.shell.markup().unwrap().rect, rect.offset(-30, 20));
    // Esc with a change: asked; N closes it, the file as it was taken.
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.markup().unwrap().asking);
    press(&mut f.shell, Key::Char('n'));
    assert!(f.shell.markup().is_none());
    assert_eq!(saved_picture(&f, &names[0]).pixels, region);
}

#[test]
fn the_markups_save_as_writes_the_edited_picture_and_edits_that_file_from_then_on() {
    let mut f = fixture("markup-save-as");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    let names = screenshots_saved(&f);
    let guest = format!("C:\\My Documents\\Screenshots\\{}", names[0]);
    f.shell.screenshot_action(notice::Action::Edit(guest.clone()));
    // A crop from the keyboard, then Ctrl+Shift+S.
    press(&mut f.shell, Key::Char('c'));
    f.shell.key(Key::Left, Mods { shift: true, ctrl: true, ..Mods::default() });
    f.shell.key(Key::Char('S'), Mods { shift: true, ctrl: true, ..Mods::default() });
    assert_eq!(f.shell.dialog_title(), Some("Save screenshot as"));
    ctrl(&mut f.shell, 'a');
    type_text(&mut f.shell, "C:\\My Documents\\edited.bmp");
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.dialog.is_none());
    let bmp = std::fs::read(disk(&f, "My Documents/edited.bmp")).unwrap();
    let back = capture::from_file(&bmp).unwrap();
    assert_eq!((back.width, back.height), (1014, 700));
    assert_eq!(back.pixels, f.shell.markup().unwrap().doc.picture().pixels);
    // The screenshot itself is as taken; the window edits the copy now.
    assert_eq!(saved_picture(&f, &names[0]).width, 1024);
    let editor = f.shell.markup().unwrap();
    assert_eq!((editor.path.as_str(), editor.doc.dirty()), ("C:\\My Documents\\edited.bmp", false));
    // Opening another picture while it has changes: it stays, and says so.
    press(&mut f.shell, Key::Char('p'));
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Right);
    press(&mut f.shell, Key::Enter);
    f.shell.screenshot_action(notice::Action::Edit(guest));
    let editor = f.shell.markup().unwrap();
    assert_eq!(editor.path, "C:\\My Documents\\edited.bmp");
    assert!(editor.message.as_deref().is_some_and(|m| m.starts_with("Save or close edited.bmp first")));
    // Ctrl+S writes a bitmap over the bitmap.
    ctrl(&mut f.shell, 's');
    let bmp = std::fs::read(disk(&f, "My Documents/edited.bmp")).unwrap();
    assert_eq!(&bmp[..2], b"BM");
    assert_eq!(capture::from_file(&bmp).unwrap().pixels, f.shell.markup().unwrap().doc.picture().pixels);
}

#[test]
fn a_screenshots_notice_keeps_its_buttons_and_gets_its_thumbnail_back_after_a_restart() {
    let mut f = fixture("notice-shot-restart");
    f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() });
    f.shell.screen_taken(screen_shot());
    f.shell.tick_notice(crate::shell::now());
    let before = f.shell.notices().list[0].clone();
    assert!(before.picture.is_some());
    // A restart: the list comes back with the buttons, without pictures.
    let mut again = Shell::new(f.shell.volume.clone(), Vec::new());
    again.set_screen(1024, 700);
    again.tick_notice(crate::shell::now());
    let back = again.notices().list[0].clone();
    assert_eq!((back.title.as_str(), &back.choices, &back.action), (before.title.as_str(), &before.choices, &before.action));
    assert!(back.picture.is_none());
    // Made again from its file, once.
    assert!(again.capture_tick(crate::shell::now()));
    assert_eq!(again.notices().list[0].picture, before.picture);
    assert!(!again.capture_tick(crate::shell::now()));
    // Its buttons work as before: Edit opens it. Saved with a blur, the
    // notice shows it as it is now.
    let edit = back.choices.iter().find(|c| c.label == "Edit").unwrap().action.clone();
    again.screenshot_action(edit);
    assert!(again.markup().is_some());
    press(&mut again, Key::Char('b'));
    press(&mut again, Key::Down);
    ctrl(&mut again, 's');
    let thumbnail = capture::thumbnail(again.markup().unwrap().doc.picture(), (300, 120));
    assert_ne!(Some(&thumbnail), before.picture.as_ref());
    assert_eq!(again.notices().list[0].picture.as_ref(), Some(&thumbnail));
    // The file gone: no picture, and no trying again and again.
    let names = screenshots_saved(&f);
    std::fs::remove_file(disk(&f, &format!("My Documents/Screenshots/{}", names[0]))).unwrap();
    let mut third = Shell::new(f.shell.volume.clone(), Vec::new());
    third.set_screen(1024, 700);
    third.tick_notice(crate::shell::now());
    assert!(!third.capture_tick(crate::shell::now()));
    assert!(third.notices().list[0].picture.is_none());
    assert_eq!(third.notices().list[0].choices.len(), 4);
}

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

/// Whether the text drawn at `(x, y)` (13 pixels) is `text` drawn as
/// Unicode: drawn again over its background, nothing changes, and it is
/// not what the ANSI code page made of it ('?' for each character it
/// lacks) drawn there.
fn shows_as_unicode(surface: &Surface, x: i32, y: i32, text: &str, colour: crate::win32::gfx::Rgb) -> bool {
    shows_as_unicode_in(surface, x, y, text, colour, false)
}

/// `shows_as_unicode`, regular or bold.
fn shows_as_unicode_in(surface: &Surface, x: i32, y: i32, text: &str, colour: crate::win32::gfx::Rgb, bold: bool) -> bool {
    let strip = Rect::new(x, y, x + glyphs::width_sized(text, bold, 13), y + 13);
    let background = surface.get(strip.right + 1, strip.top).unwrap();
    let pixels = |s: &Surface| (strip.top..strip.bottom).flat_map(|y| (strip.left..strip.right).map(move |x| (x, y))).map(|(x, y)| s.get(x, y)).collect::<Vec<_>>();
    let redrawn = |text: &str| {
        let mut again = surface.clone();
        let clip = Region::from_rect(again.bounds());
        let mut p = Painter { surface: &mut again, clip, ox: 0, oy: 0, mirror: None };
        p.fill(strip, background);
        p.utext(x, y, text, colour, bold);
        pixels(&again)
    };
    let ansi = crate::win32::unicode::ansi_to_string(&crate::win32::unicode::string_to_ansi(text));
    pixels(surface) == redrawn(text) && pixels(surface) != redrawn(&ansi)
}

#[test]
fn a_windows_polish_title_shows_in_its_taskbar_button() {
    // #686: the taskbar drew a title through the ANSI code page.
    let f = fixture("polish-task");
    let label = "\u{17B}\u{F3}\u{142}w \u{105}\u{119}.txt";
    let mut surface = Surface::new(1024, 700, 24);
    // (A program's window, not the one in use: the shell has the keyboard.)
    let tasks = [Task { label: label.into(), active: true, flashing: false, program: "NOTEPAD.EXE".into(), window: (0, 0), minimized: false, ..Default::default() }];
    for layer in [Layer::Background, Layer::Foreground, Layer::Top] {
        f.shell.paint(&mut surface, layer, &tasks);
    }
    let rect = f.shell.task_rects(1)[0];
    assert!(shows_as_unicode(&surface, rect.left + 29, rect.top + (rect.height() - 13) / 2, label, theme::text_dim()));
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

// ── Alt+Tab's switcher (#841) ────────────────────────────────────────────

fn switcher_task(label: &str, hwnd: u32, active: bool) -> Task {
    Task { label: label.into(), active, flashing: false, program: "NOTEPAD.EXE".into(), window: (7, hwnd), minimized: false, ..Default::default() }
}

#[test]
fn alt_tab_switches_between_the_taskbars_windows() {
    // What the bare-metal desktop does (`Desktop::draw`, `key_event`): it
    // lists the windows each frame, and gives the shell Alt+Tab's keys.
    let mut f = fixture("switcher");
    f.shell.focus_program();
    // Two programs' windows, the second in front; a third minimized
    // (still listed: its taskbar button is there).
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Minimized", 0x30, false)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.switcher_allowed() && !f.shell.switcher_open());
    assert_eq!(f.shell.switcher_spoken(), None);
    // Alt+Tab: the switcher shows, the window used before picked.
    assert!(f.shell.switcher_tab(false));
    assert!(f.shell.switcher_open());
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 2 of 3"));
    // Let go at once: that window (the desktop brings it to the front).
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x10)));
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.switcher_commit(), None);
    // It is in front now; Alt+Tab, Tab: on to the minimized one.
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Minimized", 0x30, false), switcher_task("Notes", 0x10, true)];
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Prompt, 2 of 3"));
    assert!(f.shell.switcher_tab(false));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Minimized, 3 of 3"));
    // Shift+Tab and the arrows move; Esc gives up: nothing to switch to.
    assert!(f.shell.switcher_tab(true));
    assert!(f.shell.switcher_key(Key::Right) && f.shell.switcher_key(Key::Home) && !f.shell.switcher_key(Key::Home));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 1 of 3"));
    assert!(f.shell.switcher_cancel());
    assert_eq!(f.shell.switcher_commit(), None);
    f.shell.switcher_tab(false);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x30)), "the minimized window: the desktop brings it back");
    // The window in use is minimized (nothing is in use then): it goes
    // behind the others, so Alt+Tab picks the one used before it, not
    // the one just put away.
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Notes", 0x10, true), switcher_task("Minimized", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    let mut put_away = tasks.clone();
    put_away[2] = Task { active: false, minimized: true, ..put_away[2].clone() };
    f.shell.focus_desktop();
    f.shell.observe_tasks(&put_away);
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 1 of 3"));
    f.shell.switcher_tab(true);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Minimized, 3 of 3"));
    f.shell.switcher_cancel();
    f.shell.focus_program();

    // The shell's folder window is one of them: picked, it comes to the
    // front here (brought back if minimized), not through the desktop.
    f.shell.explore(parse_path(setup::WINDOWS));
    let tasks = [switcher_task("Prompt", 0x20, true)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.foreground_explorer());
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), Some((7, 0x20)));
    assert!(!f.shell.foreground_explorer(), "the program has the keyboard");
    f.shell.observe_tasks(&tasks);
    f.shell.explorer.as_mut().unwrap().minimized = true;
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_commit(), None);
    assert!(f.shell.foreground_explorer() && !f.shell.explorer.as_ref().unwrap().minimized);

    // No windows at all: nothing shows.
    let mut none = fixture("switcher-none");
    none.shell.observe_tasks(&[]);
    assert!(!none.shell.switcher_tab(false));
    assert!(!none.shell.switcher_open());
    // Not on the log-on screen.
    none.shell.login = Some(login::Login::setup());
    assert!(!none.shell.switcher_allowed());
}

#[test]
fn the_switcher_shows_each_window_with_its_icon_and_title_and_marks_the_one_picked() {
    const NOTES: &str = "Zapiski \u{17C}";
    let mut f = fixture("switcher-paint");
    f.shell.focus_program();
    let tasks = [switcher_task(NOTES, 0x10, true), switcher_task("\u{17B}\u{F3}\u{142}w - Prompt", 0x20, true), switcher_task("Minimized", 0x30, false)];
    f.shell.observe_tasks(&tasks);
    let paint = |shell: &Shell| {
        let mut surface = Surface::new(1024, 700, 24);
        shell.paint(&mut surface, Layer::Top, &tasks);
        surface
    };
    let without = paint(&f.shell);
    f.shell.switcher_tab(false);
    // (Drawn a moment after Alt+Tab, #854: not yet.)
    assert!(!f.shell.switcher_drawn());
    let not_yet = paint(&f.shell);
    assert!((0..700 - TASKBAR_HEIGHT).all(|y| (0..1024).all(|x| not_yet.get(x, y) == without.get(x, y))));
    f.shell.switcher.reveal();
    let shown = paint(&f.shell);
    // In the middle of the screen, above the taskbar; the rest as before.
    let s = panel::Scale::NORMAL;
    let rect = switcher::rect(3, (1024, 700), TASKBAR_HEIGHT, s);
    assert_eq!(rect.left + rect.right, 1024);
    // (Above the taskbar: its clock may tick between two paints.)
    for y in 0..700 - TASKBAR_HEIGHT {
        for x in 0..1024 {
            let same = without.get(x, y) == shown.get(x, y);
            assert!(same || rect.contains(x, y), "changed outside the switcher at {x},{y}");
        }
    }
    assert_eq!(shown.get(rect.left + 20, rect.top + 4), Some(theme::surface()));
    // Most recently used first: Prompt (in use), Notes (picked), then
    // the minimized one. The picked cell is filled and has its bar; its
    // title is bold and white, the others' dim; each has its icon.
    let cell = |index| switcher::cell(rect, index, 3, s).inflate(-3, -3);
    let title_at = |index: usize, label: &str, bold: bool| {
        let c = cell(index);
        (c.left + (c.width() - glyphs::width_sized(label, bold, 13)) / 2, c.top + 10 + 32 + 8)
    };
    assert_eq!(shown.get(cell(1).left + 6, cell(1).top + 6), Some(theme::selection()));
    assert_eq!(shown.get(cell(0).left + 6, cell(0).top + 6), Some(theme::surface()));
    let mid = cell(1).left + cell(1).width() / 2;
    assert_eq!(shown.get(mid, cell(1).bottom - 3), Some(theme::on_accent()), "the bar under the picked one");
    let (x, y) = title_at(1, NOTES, true);
    assert!(shows_as_unicode_in(&shown, x, y, NOTES, theme::on_accent(), true));
    let polish = "\u{17B}\u{F3}\u{142}w - Prompt";
    let (x, y) = title_at(0, polish, false);
    assert!(shows_as_unicode(&shown, x, y, polish, theme::text_secondary()));
    let icon_changed = |index: usize| {
        let c = cell(index);
        let (left, top) = (c.left + (c.width() - 32) / 2, c.top + 10);
        (top..top + 32).any(|y| (left..left + 32).any(|x| shown.get(x, y) != Some(if index == 1 { theme::selection() } else { theme::surface() })))
    };
    assert!(icon_changed(0) && icon_changed(1) && icon_changed(2));
    // Tab: the next cell is the picked one, and the line under the cells
    // has its whole title.
    f.shell.switcher_tab(false);
    let next = paint(&f.shell);
    assert_eq!(next.get(cell(2).left + 6, cell(2).top + 6), Some(theme::selection()));
    assert_eq!(next.get(cell(1).left + 6, cell(1).top + 6), Some(theme::surface()));
    // Let go: gone.
    f.shell.switcher_commit();
    let gone = paint(&f.shell);
    assert!((rect.top..rect.bottom).all(|y| (rect.left..rect.right).all(|x| gone.get(x, y) == without.get(x, y))));
}

/// #854: a click on a window's cell switches to it; one on the switcher
/// but on no window does nothing; one anywhere else puts the switcher
/// away and is whoever's it lands on.
#[test]
fn a_click_on_a_switcher_cell_switches_to_its_window() {
    let mut f = fixture("switcher-click");
    f.shell.focus_program();
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    // Shown: Third (in use), Notes (picked), Prompt.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    assert_eq!((layout.columns, layout.rect), (3, switcher::rect(3, (1024, 700), TASKBAR_HEIGHT, panel::Scale::NORMAL)));
    let middle = |index: usize| {
        let c = layout.cell(index).unwrap();
        (c.left + c.width() / 2, c.top + c.height() / 2)
    };
    // On the frame, beside the cells: nothing, and it stays.
    assert_eq!(f.shell.switcher_click(layout.rect.left + 2, layout.rect.top + 2, true), switcher::Click::Inside);
    assert!(f.shell.switcher_open());
    // The right button on a cell: nothing either.
    let (x, y) = middle(2);
    assert_eq!(f.shell.switcher_click(x, y, false), switcher::Click::Inside);
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Notes, 2 of 3"));
    // The left one: that window, and the switcher goes. Its release is
    // the shell's, not the window's under it.
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x20))));
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.pointer_up(x, y, Button::Left, true), PointerOutcome::Handled);
    // The window in use's own cell: it stays the one in use.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let (x, y) = middle(0);
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x30))));
    f.shell.pointer_up(x, y, Button::Left, true);
    // Off the switcher: it goes, nothing is switched to, and the press
    // goes on to what is there.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    assert_eq!(f.shell.switcher_click(layout.rect.left - 5, layout.rect.top, true), switcher::Click::Outside);
    assert!(!f.shell.switcher_open());
    assert_eq!(f.shell.switcher_commit(), None);
    // Not drawn yet (a moment after Alt+Tab): a press where a cell will
    // be is not the switcher's.
    f.shell.switcher_tab(false);
    assert!(f.shell.switcher_open() && !f.shell.switcher_drawn());
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Outside);
    assert!(!f.shell.switcher_open());
    // The shell's folder window's cell: it comes to the front here.
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.focus_program();
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    let folder = f.shell.switcher.shown().iter().position(|i| i.entry == switcher::Entry::Explorer).unwrap();
    let c = layout.cell(folder).unwrap();
    assert_eq!(f.shell.switcher_click(c.left + 4, c.top + 4, true), switcher::Click::Window(None));
    assert!(f.shell.foreground_explorer());
}

/// #854: Ctrl+Alt+Tab's switcher is drawn at once; Alt+Esc goes to the
/// next window with no switcher; the wheel goes on through the windows
/// of one that is drawn.
#[test]
fn the_switcher_stays_cycles_and_follows_the_wheel() {
    let mut f = fixture("switcher-more");
    f.shell.focus_program();
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    // Ctrl+Alt+Tab.
    assert!(f.shell.switcher_tab(false));
    assert!(!f.shell.switcher_drawn());
    assert!(f.shell.switcher_stay() && f.shell.switcher_drawn());
    assert!(!f.shell.switcher_stay(), "drawn already");
    // The wheel towards the user: the next window; away: back.
    assert!(f.shell.wheel(10, 10, -1));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Prompt, 3 of 3"));
    assert!(f.shell.wheel(10, 10, 2));
    assert_eq!(f.shell.switcher_spoken().as_deref(), Some("Third, 1 of 3"));
    assert!(f.shell.switcher_cancel());
    assert!(!f.shell.switcher_cancel());
    // Alt+Tab let go at once and put away: the screen never changed.
    f.shell.switcher_tab(false);
    assert!(!f.shell.switcher_cancel());
    // Alt+Esc: the window used before, no switcher; Alt+Shift+Esc: the
    // one used longest ago.
    assert_eq!(f.shell.switcher_cycle(false), (true, Some((7, 0x10))));
    assert!(!f.shell.switcher_open());
    let tasks = [switcher_task("Prompt", 0x20, true), switcher_task("Third", 0x30, true), switcher_task("Notes", 0x10, true)];
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_cycle(true), (true, Some((7, 0x30))));
    // The folder window is one of them: it comes to the front here.
    f.shell.explore(parse_path(setup::WINDOWS));
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.foreground_explorer());
    assert_eq!(f.shell.switcher_cycle(false), (true, Some((7, 0x30))));
    assert!(!f.shell.foreground_explorer());
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_cycle(true), (true, None));
    assert!(f.shell.foreground_explorer());
    // Nothing to go to.
    let mut none = fixture("switcher-more-none");
    none.shell.observe_tasks(&[]);
    assert_eq!(none.shell.switcher_cycle(false), (false, None));
    assert!(!none.shell.switcher_open());
}

/// #870: a window shows by its own icon (the one it set with WM_SETICON,
/// or its class's), on its taskbar button and in the switcher, with and
/// without pictures; one with none by its program's file's, read from
/// where the program is (Notepad++'s, in its folder under Program Files,
/// showed the icon every program without one has).
#[test]
fn a_window_shows_by_its_own_icon_or_its_programs_wherever_that_is() {
    let mut f = fixture("switcher-icons");
    f.shell.focus_program();
    // A program outside the system folder whose file has an icon (blue).
    std::fs::create_dir_all(disk(&f, "Program Files/Editor")).unwrap();
    std::fs::write(disk(&f, "Program Files/Editor/editor.exe"), crate::kernel::resources::testing::image_with(true, &icons::tests::icon_resources(1, 1, 0x0000FF))).unwrap();
    let solid = |size: i32, color: u32| Bitmap { width: size, height: size, pixels: vec![Some(color); (size * size) as usize] };
    let tasks = [
        // Its own icon: red small, green large.
        Task { icon: Some((solid(16, 0xFF0000), solid(32, 0x00FF00))), path: "C:\\Program Files\\Editor\\editor.exe".into(), program: "editor.exe".into(), ..switcher_task("Own", 0x10, false) },
        // None of its own: its file's, by its whole path.
        Task { path: "C:\\Program Files\\Editor\\editor.exe".into(), program: "editor.exe".into(), ..switcher_task("File", 0x20, false) },
        // A file that is not there: the icon every program has.
        Task { path: "C:\\Gone\\gone.exe".into(), program: "gone.exe".into(), ..switcher_task("Gone", 0x30, true) },
    ];
    let generic = icons::builtin(Builtin::Program);
    assert_eq!(f.shell.window_icon(tasks[0].icon.as_ref(), "editor.exe", &tasks[0].path, 16).pixels[0], Some(0xFF0000));
    assert_eq!(f.shell.window_icon(tasks[0].icon.as_ref(), "editor.exe", &tasks[0].path, 32).pixels[0], Some(0x00FF00));
    assert_eq!(f.shell.window_icon(None, "editor.exe", &tasks[1].path, 16).pixels[0], Some(0x0000FF));
    assert_eq!(f.shell.window_icon(None, "editor.exe", &tasks[1].path, 32).pixels[0], Some(0x0000FF));
    assert_eq!(f.shell.window_icon(None, "gone.exe", &tasks[2].path, 16), generic);
    assert_eq!(f.shell.window_icon(None, "", "", 16), generic);
    // A program in the system folder is found by its name, as before.
    assert_eq!(f.shell.window_icon(None, "NOTEPAD.EXE", "", 16), f.shell.icon_for(&parse_path("\\WINDOWS\\NOTEPAD.EXE"), false, 16, 0).0);

    // The taskbar's buttons: red, then blue.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let rects = f.shell.task_rects(3);
    let has = |surface: &Surface, r: Rect, color: u32| (r.top..r.bottom).any(|y| (r.left..r.right).any(|x| surface.get(x, y) == Some(color)));
    assert!(has(&surface, rects[0], 0xFF0000) && !has(&surface, rects[0], 0x0000FF));
    assert!(has(&surface, rects[1], 0x0000FF) && !has(&surface, rects[1], 0xFF0000));
    assert!(!has(&surface, rects[2], 0x0000FF) && !has(&surface, rects[2], 0xFF0000));

    // The switcher without pictures: each cell its large icon.
    f.shell.observe_tasks(&tasks);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    // (Shown: Gone, in use, first; then Own and File.)
    let cell = |index: usize| layout.cell(index).unwrap();
    assert!(has(&surface, cell(1), 0x00FF00) && !has(&surface, cell(1), 0xFF0000), "Own: its large icon");
    assert!(has(&surface, cell(2), 0x0000FF), "File: its program's");
    assert!(!has(&surface, cell(0), 0x0000FF) && !has(&surface, cell(0), 0x00FF00));
    f.shell.switcher_cancel();

    // With pictures: the small icon beside the title, and the large one
    // in the room of a window there is no picture of.
    f.shell.set_switcher_pictured(true);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let room = f.shell.switcher_picture_room().unwrap();
    f.shell.set_switcher_pictures(vec![((7, 0x10), switcher::Picture { width: 4, height: 4, pixels: vec![0x123456; 16] })]);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    let cell = |index: usize| layout.cell(index).unwrap().inflate(-3, -3);
    let line = |index: usize| Rect::sized(cell(index).left, cell(index).top + 5 + room.1 + 8, cell(index).width(), 16);
    let above = |index: usize| Rect::new(cell(index).left, cell(index).top, cell(index).right, line(index).top);
    assert!(has(&surface, line(1), 0xFF0000) && !has(&surface, above(1), 0x00FF00), "Own: its picture, and its small icon on the line");
    assert!(has(&surface, above(1), 0x123456));
    assert!(has(&surface, line(2), 0x0000FF) && has(&surface, above(2), 0x0000FF), "File: no picture, its program's icon twice");
}

/// #870: the folder window is the shell's own, so the desktop has no
/// surface to make its picture of: the shell draws one, also while the
/// window is minimized; and a program's minimized window keeps the
/// picture it had.
#[test]
fn the_switcher_shows_the_folder_window_and_a_minimized_window_as_they_looked() {
    let mut f = fixture("switcher-own-pictures");
    f.shell.set_switcher_pictured(true);
    f.shell.explore(parse_path(setup::WINDOWS));
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, false)];
    f.shell.observe_tasks(&tasks);
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), None, "not showing: none made");
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let room = f.shell.switcher_picture_room().unwrap();
    let green = switcher::Picture::of(&vec![0x00C000; 320 * 180], 320, 180, room).unwrap();
    let red = switcher::Picture::of(&vec![0xC00000; 320 * 180], 320, 180, room).unwrap();
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone()), ((7, 0x20), red.clone())]);
    // The folder window as the shell paints it, scaled to fit the room.
    let rect = f.shell.explorer.as_ref().unwrap().rect;
    let mut whole = Surface::new(1024, 700, 24);
    f.shell.paint(&mut whole, Layer::Foreground, &tasks);
    let expected = switcher::Picture::sampled(rect.width(), rect.height(), room, |x, y| whole.get(rect.left + x, rect.top + y).unwrap()).unwrap();
    let picture = f.shell.switcher.picture(switcher::Entry::Explorer).cloned().expect("the folder window's picture");
    assert_eq!(picture, expected);
    assert!(picture.width == room.0 || picture.height == room.1);
    let colors: std::collections::HashSet<u32> = picture.pixels.iter().copied().collect();
    assert!(colors.len() > 8, "a window with a caption, a list and icons, not a blank: {}", colors.len());
    // It shows in its cell.
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    let at = f.shell.switcher.shown().iter().position(|i| i.entry == switcher::Entry::Explorer).unwrap();
    let cell = layout.cell(at).unwrap().inflate(-3, -3);
    let (left, top) = (cell.left + (cell.width() - room.0) / 2 + (room.0 - picture.width) / 2, cell.top + 5 + (room.1 - picture.height) / 2);
    assert!((0..picture.height).all(|y| (0..picture.width).all(|x| surface.get(left + x, top + y) == Some(picture.pixels[(y * picture.width + x) as usize]))));

    // Prompt is minimized while the switcher shows: the desktop draws
    // only Notes now; Prompt keeps its picture, and is not asked for.
    let mut put_away = tasks.clone();
    put_away[1].minimized = true;
    f.shell.observe_tasks(&put_away);
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone())]);
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x20)), Some(&red));
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), Some(&picture), "made once");
    f.shell.switcher_cancel();

    // Shown again with Prompt minimized all along: the desktop is asked
    // for what it last showed, and gives it from its surface.
    f.shell.switcher_tab(false);
    assert_eq!(f.shell.switcher_pictures_wanted(), [(7, 0x20)]);
    f.shell.set_switcher_pictures(vec![((7, 0x10), green.clone()), ((7, 0x20), red.clone())]);
    assert!(f.shell.switcher_pictures_wanted().is_empty());
    f.shell.set_switcher_pictures(vec![((7, 0x10), green)]);
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x20)), Some(&red));
    f.shell.switcher_cancel();

    // The folder window minimized: as it would look.
    f.shell.explorer.as_mut().unwrap().minimized = true;
    f.shell.observe_tasks(&put_away);
    f.shell.switcher_tab(false);
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer).map(|p| (p.width, p.height)), Some((picture.width, picture.height)));
    f.shell.switcher_cancel();
    // Without pictures (the hosted runner) none is made.
    f.shell.set_switcher_pictured(false);
    f.shell.switcher_tab(false);
    f.shell.set_switcher_pictures(Vec::new());
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Explorer), None);
}

/// #854: where the desktop gives the windows' pictures each cell shows
/// its window as it looks (one it has no picture of: its icon), and with
/// more windows than fit a bar says which rows show.
#[test]
fn the_switcher_shows_the_windows_pictures_and_scrolls() {
    let mut f = fixture("switcher-pictures");
    f.shell.focus_program();
    f.shell.set_switcher_pictured(true);
    let tasks = [switcher_task("Notes", 0x10, true), switcher_task("Prompt", 0x20, true), switcher_task("Trzeci \u{17C}", 0x30, true)];
    f.shell.observe_tasks(&tasks);
    assert_eq!(f.shell.switcher_picture_room(), None, "not showing: no pictures wanted");
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let s = panel::Scale::NORMAL;
    let room = f.shell.switcher_picture_room().unwrap();
    assert_eq!(room, switcher::picture_room(s));
    // Notes' window: 320 by 180, green; Prompt's: 100 by 200, red.
    let green = switcher::Picture::of(&vec![0x00C000; 320 * 180], 320, 180, room).unwrap();
    let red = switcher::Picture::of(&vec![0xC00000; 100 * 200], 100, 200, room).unwrap();
    assert_eq!(((green.width, green.height), (red.width, red.height)), ((160, 90), (45, 90)));
    f.shell.set_switcher_pictures(vec![((7, 0x10), green), ((7, 0x20), red)]);
    let mut surface = Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, Layer::Top, &tasks);
    let layout = f.shell.switcher_layout();
    assert_eq!(layout, switcher::layout(3, 0, true, (1024, 700), TASKBAR_HEIGHT, s));
    // Shown: Third (in use, no picture given), Notes (picked), Prompt.
    let inner = |index: usize| layout.cell(index).unwrap().inflate(-3, -3);
    let middle = |index: usize| (inner(index).left + inner(index).width() / 2, inner(index).top + 5 + room.1 / 2);
    let (x, y) = middle(1);
    assert_eq!(surface.get(x, y), Some(0x00C000), "Notes' picture");
    assert_eq!(surface.get(x - 79, y - 44), Some(0x00C000));
    assert_eq!(surface.get(x - 81, y), Some(theme::border()), "its outline");
    assert_eq!(surface.get(inner(1).left + 1, y), Some(theme::selection()), "the picked cell");
    let (x, y) = middle(2);
    assert_eq!(surface.get(x, y), Some(0xC00000), "Prompt's, narrower, in the middle of its room");
    assert_eq!(surface.get(x - 40, y), Some(theme::surface()));
    // Third has no picture: its icon in the middle of the room, and each
    // cell its small icon and title on a line under it.
    let (x, y) = middle(0);
    assert!((y - 16..y + 16).any(|y| (x - 16..x + 16).any(|x| surface.get(x, y) != Some(theme::surface()))));
    assert_eq!(surface.get(x - 70, y - 40), Some(theme::surface()), "no picture");
    let line = inner(0).top + 5 + room.1 + 8;
    let left = inner(0).left + (inner(0).width() - room.0) / 2;
    assert!(shows_as_unicode(&surface, left + 22, line + 1, "Trzeci \u{17C}", theme::text_secondary()));
    assert!((line..line + 16).any(|y| (left..left + 16).any(|x| surface.get(x, y) != Some(theme::surface()))), "its small icon");
    // A click on a picture switches to its window.
    let (x, y) = middle(2);
    assert_eq!(f.shell.switcher_click(x, y, true), switcher::Click::Window(Some((7, 0x20))));
    f.shell.pointer_up(x, y, Button::Left, true);
    // Put away: the pictures are not kept.
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    assert_eq!(f.shell.switcher.picture(switcher::Entry::Window(7, 0x10)), None);
    f.shell.switcher_cancel();

    // Thirty windows: five to a row and four rows of the six show; End
    // scrolls to the last rows, and the bar says so.
    let many: Vec<Task> = (0..30).map(|i| switcher_task(&format!("Window {i}"), 0x100 + i, true)).collect();
    f.shell.observe_tasks(&many);
    f.shell.switcher_tab(false);
    f.shell.switcher.reveal();
    let layout = f.shell.switcher_layout();
    assert_eq!((layout.columns, layout.rows, layout.total_rows, layout.first_row), (5, 4, 6, 0));
    assert!(layout.rect.top >= 0 && layout.rect.bottom <= 700 - TASKBAR_HEIGHT);
    let mut top = Surface::new(1024, 700, 24);
    f.shell.paint(&mut top, Layer::Top, &many);
    let (track, part) = layout.scroll_bar(s).unwrap();
    assert_eq!((top.get(track.left + 1, track.top + 1), top.get(track.left + 1, track.bottom - 2)), (Some(theme::text_secondary()), Some(theme::border())));
    assert!(f.shell.switcher_key(Key::End));
    let layout = f.shell.switcher_layout();
    assert_eq!(layout.first_row, 2);
    let mut end = Surface::new(1024, 700, 24);
    f.shell.paint(&mut end, Layer::Top, &many);
    assert_eq!((end.get(track.left + 1, track.top + 1), end.get(track.left + 1, track.bottom - 2)), (Some(theme::border()), Some(theme::text_secondary())));
    // The last window is in the last row shown, picked; a click on the
    // first cell shown is on the eleventh window.
    let last = layout.cell(29).unwrap().inflate(-3, -3);
    assert_eq!(end.get(last.left + 1, last.top + 8), Some(theme::selection()));
    assert_eq!(layout.cell(9), None);
    let first = layout.cell(10).unwrap();
    assert_eq!(first.top, layout.rect.top + 12);
    let shown: Vec<(u32, u32)> = f.shell.switcher.shown().iter().filter_map(|i| if let switcher::Entry::Window(pid, hwnd) = i.entry { Some((pid, hwnd)) } else { None }).collect();
    assert_eq!(f.shell.switcher_click(first.left + 4, first.top + 4, true), switcher::Click::Window(Some(shown[10])));
}

/// A picture file of `colour`, `w` by `h`, written as a PNG at `path`
/// of drive C:.
fn picture_file(f: &Fixture, path: &str, w: i32, h: i32, colour: u32) -> Surface {
    let mut picture = Surface::new(w, h, 32);
    picture.pixels.fill(colour);
    let file = disk(f, path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let bytes = if path.ends_with(".bmp") { capture::bmp_file(&picture) } else { capture::png_file(&picture) };
    std::fs::write(file, bytes).unwrap();
    picture
}

#[test]
fn a_picture_opens_in_the_viewer_which_goes_through_its_folder_copies_edits_and_deletes() {
    // #616: a double click on a .png said there was no program for it.
    let mut f = fixture("viewer");
    let a = picture_file(&f, "My Documents/Pics/a.png", 40, 30, 0x112233);
    let b = picture_file(&f, "My Documents/Pics/b.png", 20, 10, 0x445566);
    std::fs::write(disk(&f, "My Documents/Pics/notes.txt"), b"x").unwrap();
    // In the folder window: a double click on it.
    f.shell.explore(parse_path("\\My Documents\\Pics"));
    let at = f.shell.explorer.as_ref().unwrap().entries.iter().position(|e| e.name == "a.png").unwrap();
    f.shell.explorer.as_mut().unwrap().selected = Some(at);
    press(&mut f.shell, Key::Enter);
    let viewer = f.shell.viewer().expect("the viewer");
    let names: Vec<&str> = viewer.files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["a.png", "b.png"]);
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    assert!(f.shell.viewer_focused() && f.shell.has_focus() && f.shell.wants_keyboard());
    assert!(f.shell.take_launch().is_none(), "no program started");
    // The keyboard: on to the next picture.
    press(&mut f.shell, Key::Right);
    assert_eq!(f.shell.viewer().unwrap().picture.as_ref().unwrap().pixels, b.pixels);
    assert!(f.shell.viewer_spoken().unwrap().starts_with("Pictures, b.png, 20 by 10 pixels"));
    // Ctrl+C: the picture on the clipboard, as a screenshot is.
    let before = capture::clipboard_sequence(&super::clipboard());
    ctrl(&mut f.shell, 'c');
    assert_ne!(capture::clipboard_sequence(&super::clipboard()), before, "put on the clipboard");
    assert_eq!(f.shell.viewer().unwrap().message.as_deref(), Some("Copied to the clipboard."));
    // E: the markup window on it, in front with the keyboard.
    press(&mut f.shell, Key::Char('e'));
    assert_eq!(f.shell.markup().unwrap().path, "C:\\My Documents\\Pics\\b.png");
    assert!(f.shell.markup_focused() && !f.shell.viewer_focused());
    f.shell.close_markup();
    // A click on the viewer gives it the keyboard back.
    let caption = f.shell.viewer().unwrap().caption_rect();
    click(&mut f.shell, (caption.left + 40, caption.top + 10));
    assert!(f.shell.viewer_focused());
    // Delete: asked as the folder window asks, then to the Recycle Bin;
    // the viewer goes on to what is left.
    press(&mut f.shell, Key::Delete);
    assert_eq!(f.shell.dialog_title(), Some("Delete File"));
    press(&mut f.shell, Key::Enter);
    assert!(!disk(&f, "My Documents/Pics/b.png").exists());
    assert_eq!(f.shell.bin_items().len(), 1);
    let viewer = f.shell.viewer().unwrap();
    assert_eq!((viewer.files.len(), viewer.name()), (1, "a.png"));
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    // The last one deleted: it closes.
    press(&mut f.shell, Key::Delete);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.viewer().is_none() && !f.shell.viewer_focused());
}

#[test]
fn a_program_registered_for_pictures_keeps_them_and_paint_keeps_bmp() {
    let mut f = fixture("viewer-assoc");
    picture_file(&f, "My Documents/a.png", 4, 4, 0);
    picture_file(&f, "My Documents/c.bmp", 4, 4, 0);
    // A fresh OTW: the viewer opens .png; Paint (in WIN.INI) has .bmp.
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some());
    f.shell.close_viewer();
    f.shell.open_path(parse_path("\\My Documents\\c.bmp"), 0);
    assert!(f.shell.viewer().is_none());
    let launch = f.shell.take_launch().expect("Paint");
    assert!(launch.path.eq_ignore_ascii_case("\\WINDOWS\\MSPAINT.EXE"), "{}", launch.path);
    // IrfanView installed, registered for .png: it opens them now.
    let program = "C:\\Program Files\\IrfanView\\i_view32.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/IrfanView")).unwrap();
    std::fs::write(disk(&f, "Program Files/IrfanView/i_view32.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png", "", b"IrfanView.png");
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\IrfanView.png\\shell\\open\\command", "", format!("\"{program}\" \"%1\"").as_bytes());
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_none());
    let launch = f.shell.take_launch().expect("IrfanView");
    assert_eq!(launch.path, "\\Program Files\\IrfanView\\i_view32.exe");
    // Its program gone (uninstalled, the class left behind): the viewer
    // again.
    std::fs::remove_file(disk(&f, "Program Files/IrfanView/i_view32.exe")).unwrap();
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some());
}

#[test]
fn a_programs_shell_execute_of_a_picture_opens_the_viewer_and_default_apps_offers_it() {
    // #1031: what a program hands ShellExecute with nothing registered
    // comes as a request for the viewer, which shows it as a double click
    // would; a program there for the kind keeps it.
    use crate::win32::explorer::{self, Request};
    let mut f = fixture("viewer-execute");
    crate::win32::prompt::attach_host();
    let a = picture_file(&f, "My Documents/a.png", 6, 4, 0x123456);
    assert!(explorer::ask(Request::Picture("C:\\My Documents\\a.png".into())));
    f.shell.poll_prompts();
    let viewer = f.shell.viewer().expect("the viewer");
    assert_eq!(viewer.path(), "C:\\My Documents\\a.png");
    assert_eq!(viewer.picture.as_ref().unwrap().pixels, a.pixels);
    assert!(f.shell.viewer_focused() && f.shell.take_launch().is_none());
    f.shell.close_viewer();
    // A file that is not there, or no picture: nothing.
    explorer::ask(Request::Picture("C:\\My Documents\\gone.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_none());
    // IrfanView installed for .png: Default apps offers it and the viewer.
    let program = "C:\\Program Files\\IrfanView\\i_view32.exe";
    std::fs::create_dir_all(disk(&f, "Program Files/IrfanView")).unwrap();
    std::fs::write(disk(&f, "Program Files/IrfanView/i_view32.exe"), b"MZ").unwrap();
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\.png", "", b"IrfanView.png");
    crate::win32::registry::set_string("HKEY_LOCAL_MACHINE\\SOFTWARE\\Classes\\IrfanView.png\\shell\\open\\command", "", format!("\"{program}\" \"%1\"").as_bytes());
    f.shell.open_settings(settings::Section::Apps);
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    // Every kind of picture is listed, the viewer among its choices.
    for ext in crate::win32::assoc::PICTURE_EXTENSIONS {
        let kind = page.kinds.iter().find(|k| k.ext == ext).unwrap_or_else(|| panic!("{ext} listed"));
        assert_eq!(kind.choices.last().map(|h| h.name.as_str()), Some("Picture viewer"), "{ext}");
    }
    // .gif: nothing else opens it, so the viewer does.
    let gif = page.kinds.iter().find(|k| k.ext == ".gif").unwrap();
    assert_eq!(gif.current.as_ref().map(|h| h.name.as_str()), Some("Picture viewer"));
    page.show_kind(".png");
    let kind = page.kinds.iter().find(|k| k.ext == ".png").unwrap();
    let names: Vec<&str> = kind.choices.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names, ["I_view32", "Picture viewer"]);
    assert_eq!(kind.current.as_ref().map(|h| h.name.as_str()), Some("I_view32"));
    // The program's request now changes nothing: IrfanView keeps .png.
    explorer::ask(Request::Picture("C:\\My Documents\\a.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_none());
    // The viewer chosen: it opens .png over IrfanView, from a double click
    // and from a program's request.
    let page = f.shell.settings.as_mut().unwrap().apps.as_mut().unwrap();
    let at = center(page.choice_rect(1));
    click(&mut f.shell, at);
    let page = f.shell.settings.as_ref().unwrap().apps.as_ref().unwrap();
    let kind = page.kinds.iter().find(|k| k.ext == ".png").unwrap();
    assert_eq!(kind.current.as_ref().map(|h| h.name.as_str()), Some("Picture viewer"));
    f.shell.open_path(parse_path("\\My Documents\\a.png"), 0);
    assert!(f.shell.viewer().is_some() && f.shell.take_launch().is_none());
    f.shell.close_viewer();
    explorer::ask(Request::Picture("C:\\My Documents\\a.png".into()));
    f.shell.poll_prompts();
    assert!(f.shell.viewer().is_some());
}

#[test]
fn the_viewer_and_the_markup_window_take_the_wheel_over_programs_and_the_one_used_last_is_in_front() {
    let mut f = fixture("viewer-front");
    picture_file(&f, "My Documents/big.png", 3000, 2000, 0x808080);
    f.shell.open_path(parse_path("\\My Documents\\big.png"), 0);
    let room = f.shell.viewer().unwrap().room();
    let (x, y) = center(room);
    assert!(f.shell.top_window_at(x, y), "the desktop gives it the wheel");
    let fit = f.shell.viewer().unwrap().percent();
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    assert!(f.shell.wheel(x, y, 1));
    f.shell.set_modifiers(Mods::default());
    assert_eq!(f.shell.viewer().unwrap().percent(), crate::shell::zoom::step(fit, true));
    // Edit: the markup window, in front, takes the wheel and the keys.
    press(&mut f.shell, Key::Char('e'));
    let markup = f.shell.markup().unwrap().rect;
    assert!(markup.contains(x, y));
    f.shell.set_modifiers(Mods { ctrl: true, ..Mods::default() });
    f.shell.wheel(x, y, 1);
    f.shell.set_modifiers(Mods::default());
    assert_ne!(f.shell.markup().unwrap().zoom, crate::shell::zoom::Zoom::Fit);
    // Both are shown to Alt+Print Screen's window picking, front first.
    let own = f.shell.own_windows();
    assert!(own[0].title.ends_with("- Markup") && own[1].title == "big.png - Pictures", "{:?}", own.iter().map(|t| &t.title).collect::<Vec<_>>());
}
