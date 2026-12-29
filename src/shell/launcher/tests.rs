//! The launcher in the shell, driven by keys on a temporary drive C: set
//! up like a fresh install: what each kind of result does when picked.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::volume::Volume;
use super::super::{setup, Button, Key, Mods, Shell};
use super::model::{Do, Hotkey, Kind};

struct Fixture {
    shell: Shell,
    root: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture(tag: &str) -> Fixture {
    let root = crate::win32::crt::TestDir::new(&format!("launcher-{tag}")).kept();
    let source = root.join("source");
    std::fs::create_dir_all(&source).unwrap();
    for name in ["NOTEPAD.EXE", "MSPAINT.EXE"] {
        std::fs::write(source.join(name), b"MZ").unwrap();
    }
    let volume = Volume::Host(root.join("C"));
    setup::install(&volume, Some(&source)).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.join("C")));
    let mut shell = Shell::new(Some(volume), Vec::new());
    shell.set_screen(1024, 700);
    Fixture { shell, root }
}

fn alt() -> Mods {
    Mods { alt: true, ..Mods::default() }
}

fn ctrl() -> Mods {
    Mods { ctrl: true, ..Mods::default() }
}

fn press(shell: &mut Shell, key: Key) -> bool {
    shell.key(key, Mods::default())
}

fn type_text(shell: &mut Shell, text: &str) {
    for ch in text.chars() {
        shell.key(Key::Char(ch), Mods::default());
    }
}

/// Open the launcher and type `text`.
fn search(shell: &mut Shell, text: &str) {
    if !shell.launcher_open() {
        assert!(shell.key(Key::Char(' '), alt()));
    }
    let l = shell.launcher.open.as_mut().unwrap();
    l.set_query("");
    type_text(shell, text);
}

fn first(shell: &Shell) -> (Kind, String) {
    let entry = shell.launcher().unwrap().selected_entry().expect("a result");
    (entry.kind, entry.title.clone())
}

fn selected_title(shell: &Shell) -> String {
    shell.launcher().unwrap().selected_entry().unwrap().title.clone()
}

fn titles(shell: &Shell) -> Vec<String> {
    let l = shell.launcher().unwrap();
    l.listing.items().iter().map(|&row| l.listing.at(row).unwrap().entry.title.clone()).collect()
}

#[test]
fn alt_space_opens_and_closes_it_and_alt_shift_space_does_not() {
    let mut f = fixture("open");
    assert!(f.shell.is_launcher_key(Key::Char(' '), alt()));
    assert!(f.shell.key(Key::Char(' '), alt()));
    assert!(f.shell.launcher_open());
    assert!(f.shell.wants_keyboard());
    assert_eq!(f.shell.spoken().as_deref(), Some("Launcher, type to search"));
    // The shortcut again closes it; so does Esc.
    f.shell.key(Key::Char(' '), alt());
    assert!(!f.shell.launcher_open());
    f.shell.key(Key::Char(' '), alt());
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.launcher_open());
    // Alt+Shift+Space is the window menu's.
    let alt_shift = Mods { alt: true, shift: true, ..Mods::default() };
    assert!(!f.shell.is_launcher_key(Key::Char(' '), alt_shift));
    // A click outside closes it, and is not passed on.
    f.shell.key(Key::Char(' '), alt());
    let outcome = f.shell.pointer_down(5, 5, Button::Left, true, &[]);
    assert_eq!(outcome, super::super::PointerOutcome::Handled);
    assert!(!f.shell.launcher_open());
    // It opens over an open Start menu, which closes.
    press(&mut f.shell, Key::Logo);
    assert!(f.shell.menu_open());
    f.shell.key(Key::Char(' '), alt());
    assert!(f.shell.launcher_open() && !f.shell.menu_open());
}

#[test]
fn a_program_by_a_few_letters_then_enter_starts_it() {
    let mut f = fixture("program");
    search(&mut f.shell, "ntpd");
    assert_eq!(first(&f.shell), (Kind::Program, "Notepad".to_string()));
    assert_eq!(f.shell.spoken().as_deref().map(|s| s.starts_with("Notepad, program, 1 of")), Some(true));
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.launcher_open());
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\NOTEPAD.EXE");
    // Ctrl+1 runs the first result too.
    search(&mut f.shell, "paint");
    f.shell.key(Key::Char('1'), ctrl());
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\MSPAINT.EXE");
}

#[test]
fn a_sum_and_a_conversion_are_answered_first_and_enter_copies() {
    let mut f = fixture("calc");
    search(&mut f.shell, "12*7+3");
    assert_eq!(first(&f.shell), (Kind::Answer, "87".to_string()));
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.launcher_open());
    assert_eq!(super::clipboard_text().as_deref(), Some("87"));
    search(&mut f.shell, "5 km in miles");
    assert_eq!(first(&f.shell), (Kind::Answer, "3.107 mi".to_string()));
    // The web search is the last row.
    assert_eq!(titles(&f.shell).last().unwrap(), "Search the web for \"5 km in miles\"");
}

#[test]
fn a_settings_page_by_its_words() {
    let mut f = fixture("settings");
    search(&mut f.shell, "time zone");
    assert_eq!(first(&f.shell), (Kind::Setting, "Date and time".to_string()));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.settings.as_ref().map(|w| w.section), Some(super::super::settings::Section::DateTime));
}

#[test]
fn default_apps_opens_on_its_tab() {
    // #592: it opened Apps on Installed apps.
    let mut f = fixture("default-apps");
    search(&mut f.shell, "default apps");
    assert_eq!(first(&f.shell), (Kind::Setting, "Default apps".to_string()));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.apps_page().map(|p| p.tab), Some(super::super::apps::Tab::Defaults));
}

#[test]
fn shut_down_asks_first_and_esc_keeps_it_running() {
    let mut f = fixture("shutdown");
    search(&mut f.shell, "shut down");
    assert_eq!(first(&f.shell), (Kind::Command, "Shut down".to_string()));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.launcher().unwrap().question.is_some());
    assert!(!f.shell.quit);
    press(&mut f.shell, Key::Escape);
    assert!(f.shell.launcher_open() && !f.shell.quit);
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.quit);
    assert!(!f.shell.launcher_open());
}

#[test]
fn the_action_panel_opens_a_programs_file_location() {
    let mut f = fixture("actions");
    search(&mut f.shell, "notepad");
    press(&mut f.shell, Key::Tab);
    let l = f.shell.launcher().unwrap();
    assert_eq!(l.panel, Some(0));
    let labels: Vec<String> = l.selected_entry().unwrap().actions.iter().map(|a| a.label.clone()).collect();
    assert_eq!(&labels[..4], ["Open", "Open file location", "Open as administrator", "Copy path"]);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.launcher_open());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\WINDOWS\\Start Menu\\Programs\\Accessories"));
    // Ctrl+Shift+C copies the path.
    search(&mut f.shell, "notepad");
    f.shell.key(Key::Char('C'), Mods { ctrl: true, shift: true, ..Mods::default() });
    assert_eq!(super::clipboard_text().as_deref(), Some("C:\\WINDOWS\\Start Menu\\Programs\\Accessories\\Notepad.lnk"));
}

#[test]
fn a_file_in_the_users_folders_is_found_and_opened() {
    let mut f = fixture("files");
    let docs = f.root.join("C").join("My Documents");
    std::fs::create_dir_all(docs.join("Trips")).unwrap();
    std::fs::write(docs.join("Trips").join("Packing list.txt"), b"socks").unwrap();
    search(&mut f.shell, "packing");
    let names = titles(&f.shell);
    assert!(names.contains(&"Packing list.txt".to_string()), "{names:?}");
    let l = f.shell.launcher().unwrap();
    let row = l.listing.items().into_iter().find(|&r| l.listing.at(r).unwrap().entry.title == "Packing list.txt").unwrap();
    let shown = l.listing.at(row).unwrap();
    assert_eq!(shown.entry.kind, Kind::File);
    assert_eq!(shown.entry.subtitle, "C:\\My Documents\\Trips");
    assert!(l.listing.rows.contains(&super::rank::Row::Header("Files and folders".into())));
    // Picked: it opens with its program (Notepad, for text).
    f.shell.launcher.open.as_mut().unwrap().selected = Some(row);
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(launch.path, "\\WINDOWS\\NOTEPAD.EXE");
    assert!(launch.arguments.contains("Packing list.txt"), "{}", launch.arguments);
}

#[test]
fn polish_and_accented_file_names_are_found_without_case_or_accents() {
    // #690: "żółw" (typed, or pasted) did not find "Żółw ąę.txt".
    let mut f = fixture("unicode-files");
    let docs = f.root.join("C").join("My Documents");
    for name in ["Żółw ąę.txt", "Straße.txt", "ÉCOLE.doc"] {
        std::fs::write(docs.join(name), b"x").unwrap();
    }
    let found = |shell: &mut Shell, query: &str| {
        search(shell, query);
        let l = shell.launcher().unwrap();
        let shown = l.listing.items().into_iter().map(|r| l.listing.at(r).unwrap()).find(|s| s.entry.kind == Kind::File).unwrap_or_else(|| panic!("{query}: no file"));
        (shown.entry.title.clone(), shown.positions.clone())
    };
    assert_eq!(found(&mut f.shell, "żółw"), ("Żółw ąę.txt".to_string(), vec![0, 2, 4, 6]));
    assert_eq!(found(&mut f.shell, "zolw"), ("Żółw ąę.txt".to_string(), vec![0, 2, 4, 6]));
    assert_eq!(found(&mut f.shell, "strasse").0, "Straße.txt");
    assert_eq!(found(&mut f.shell, "école").0, "ÉCOLE.doc");
    // Pasted into the box: kept whole, not cut to Latin-1.
    super::copy_text("żółw");
    search(&mut f.shell, "");
    f.shell.key(Key::Char('v'), ctrl());
    assert_eq!(f.shell.launcher().unwrap().query(), "żółw");
    assert!(titles(&f.shell).contains(&"Żółw ąę.txt".to_string()), "{:?}", titles(&f.shell));
}

#[test]
fn what_was_picked_comes_first_next_time_and_is_kept() {
    let mut f = fixture("learn");
    search(&mut f.shell, "pa");
    assert_eq!(first(&f.shell).1, "Paint");
    // Pick the second result for "pa" (whatever it is) a few times.
    let second = titles(&f.shell)[1].clone();
    for _ in 0..2 {
        search(&mut f.shell, "pa");
        while selected_title(&f.shell) != second {
            press(&mut f.shell, Key::Down);
        }
        press(&mut f.shell, Key::Enter);
        f.shell.take_launch();
        f.shell.close_launcher();
    }
    search(&mut f.shell, "pa");
    assert_eq!(first(&f.shell).1, second);
    // Kept in the user's profile: a new shell (a new session) knows it.
    f.shell.close_launcher();
    let volume = f.shell.volume().cloned();
    let mut again = Shell::new(volume, Vec::new());
    again.set_screen(1024, 700);
    search(&mut again, "pa");
    assert_eq!(first(&again).1, second);
    // With nothing typed, it is under Recent.
    search(&mut again, "");
    assert_eq!(first(&again).1, second);
    // And "Clear launcher history" forgets it.
    search(&mut again, "clear launcher history");
    press(&mut again, Key::Enter);
    press(&mut again, Key::Enter);
    search(&mut again, "pa");
    assert_eq!(first(&again).1, "Paint");
}

#[test]
fn the_shortcut_can_be_moved_and_alt_space_goes_back_to_the_window_menu() {
    let mut f = fixture("hotkey");
    search(&mut f.shell, "launcher shortcut");
    assert_eq!(first(&f.shell).1, "Launcher shortcut");
    // Enter: the first other choice, Ctrl+Space.
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.launcher_hotkey(), Hotkey::CTRL_SPACE);
    assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().accessory, "Ctrl+Space");
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.is_launcher_key(Key::Char(' '), alt()));
    assert!(f.shell.is_launcher_key(Key::Char(' '), ctrl()));
    // In the folder window, Alt+Space is its window menu again.
    f.shell.execute(super::super::popup::Command::Explore(Vec::new()), super::super::Place::Desktop);
    f.shell.key(Key::Char(' '), alt());
    assert!(!f.shell.launcher_open());
    assert!(f.shell.menu_open(), "the window menu");
    press(&mut f.shell, Key::Escape);
    f.shell.key(Key::Char(' '), ctrl());
    assert!(f.shell.launcher_open());
}

#[test]
fn alt_shift_space_opens_the_folder_windows_menu_while_the_launcher_holds_alt_space() {
    let mut f = fixture("window-menu");
    f.shell.execute(super::super::popup::Command::Explore(Vec::new()), super::super::Place::Desktop);
    f.shell.key(Key::Char(' '), Mods { alt: true, shift: true, ..Mods::default() });
    assert!(f.shell.menu_open());
    assert!(!f.shell.launcher_open());
}

#[test]
fn quicklinks_are_added_and_then_take_a_query() {
    let mut f = fixture("quicklinks");
    search(&mut f.shell, "quicklink gh https://github.com/bkielbasa/otw/issues/{query}");
    assert_eq!(first(&f.shell), (Kind::Command, "Add the quicklink \"gh\"".to_string()));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.launcher_open(), "stays open on the new quicklink");
    search(&mut f.shell, "gh 494");
    let entry = f.shell.launcher().unwrap().selected_entry().unwrap().clone();
    assert_eq!(entry.title, "gh 494");
    assert_eq!(entry.actions[0].act, Do::Url("https://github.com/bkielbasa/otw/issues/494".into()));
}

#[test]
fn greater_than_runs_a_command_in_the_command_prompt() {
    let mut f = fixture("cmd");
    let system = f.root.join("C").join("WINDOWS").join("SYSTEM");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(system.join("CMD.EXE"), b"MZ").unwrap();
    search(&mut f.shell, "> echo hi");
    assert_eq!(titles(&f.shell), ["Run \"echo hi\""]);
    press(&mut f.shell, Key::Enter);
    let launch = f.shell.take_launch().unwrap();
    assert_eq!(launch.path, "\\WINDOWS\\SYSTEM\\CMD.EXE");
    assert_eq!(launch.arguments, "/k echo hi");
}

#[test]
fn it_is_painted_over_everything() {
    let mut f = fixture("paint");
    search(&mut f.shell, "note");
    let mut surface = crate::win32::gfx::Surface::new(1024, 700, 24);
    f.shell.paint(&mut surface, super::super::Layer::Top, &[]);
    let r = f.shell.launcher().unwrap().rect();
    assert_eq!(surface.get(r.right - 30, r.top + 6), Some(crate::win32::theme::surface()));
}

#[test]
fn the_keys_a_program_gets_when_the_shortcut_takes_the_keyboard() {
    // Alt+Space: the mask key down and up, then Alt up.
    assert_eq!(super::keys_for_program(alt()), vec![(0xE8, true), (0xE8, false), (0x12, false)]);
    assert_eq!(super::keys_for_program(Mods { ctrl: true, alt: true, ..Mods::default() }), vec![(0xE8, true), (0xE8, false), (0x12, false), (0x11, false)]);
    // A shortcut of the shell's (Print Screen, Win+Shift+S): the modifiers
    // come up for the program only when the shell keeps the keyboard. (In
    // a VM, after Win+Shift+S Paint still had Shift down: its Ctrl+V was
    // Ctrl+Shift+V and pasted nothing. After Alt+Print Screen, which leaves
    // the keyboard to it, Alt alone had opened its menu bar.)
    let shift = Mods { shift: true, logo: true, ..Mods::default() };
    assert_eq!(super::keys_after_shortcut(shift, true, false), vec![(0xE8, true), (0xE8, false), (0x10, false)]);
    assert_eq!(super::keys_after_shortcut(alt(), false, false), vec![(0xE8, true), (0xE8, false)]);
    // A window of the shell's that takes the foreground (the Run dialog
    // after Win+R): nothing, as Windows types the program (#2077).
    let logo = Mods { logo: true, ..Mods::default() };
    assert_eq!(super::keys_after_shortcut(logo, true, true), Vec::<(u32, bool)>::new());
}

#[test]
fn do_not_disturb_from_the_launcher_is_the_notification_centres_switch() {
    // #587: the command's action turns #499's do not disturb on and off.
    let mut f = fixture("dnd");
    assert!(f.shell.quiet_now().is_none());
    f.shell.launcher_do(Do::DoNotDisturb(true));
    assert_eq!(f.shell.quiet_now(), Some(super::super::notice::Quiet::Manual));
    assert!(f.shell.notice_prefs().dnd, "kept where the Notifications page keeps it");
    f.shell.launcher_do(Do::DoNotDisturb(false));
    assert!(f.shell.quiet_now().is_none());
}

// ── The Recycle Bin (#586) ───────────────────────────────────────────────

/// Delete `name` from My Documents as the folder window does (to the bin).
fn delete_file(f: &mut Fixture, name: &str, bytes: &[u8]) {
    let path = f.root.join("C").join("My Documents").join(name);
    std::fs::write(&path, bytes).unwrap();
    let key = f.shell.recycle(&super::super::volume::parse_path(&format!("C:\\My Documents\\{name}"))).unwrap();
    assert!(!path.exists() && !key.is_empty());
}

#[test]
fn the_recycle_bin_from_the_launcher_restore_last_and_empty() {
    let mut f = fixture("bin");
    search(&mut f.shell, "trash");
    assert_eq!(first(&f.shell), (Kind::Command, "Recycle Bin".to_string()));
    assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().accessory, "Empty");
    // Nothing to empty or restore in an empty bin.
    search(&mut f.shell, "empty recycle bin");
    assert!(!titles(&f.shell).contains(&"Empty Recycle Bin".to_string()));
    press(&mut f.shell, Key::Escape);
    delete_file(&mut f, "old.txt", b"12345");
    delete_file(&mut f, "notes.txt", b"abc");
    search(&mut f.shell, "recycle bin");
    let bin = f.shell.launcher().unwrap().selected_entry().unwrap().clone();
    assert_eq!(bin.accessory, "2 items, 8 bytes");
    // Restore last deleted: the newest, back where it was; the launcher
    // stays open and says so.
    search(&mut f.shell, "undo delete");
    assert_eq!(selected_title(&f.shell), "Restore last deleted");
    assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().subtitle, "notes.txt, back to C:\\My Documents");
    press(&mut f.shell, Key::Enter);
    assert!(f.root.join("C/My Documents/notes.txt").exists());
    assert!(f.shell.launcher_open());
    let note = f.shell.launcher().unwrap().note.clone().unwrap();
    assert_eq!(note, (String::from("Restored \"notes.txt\" to C:\\My Documents."), false));
    assert!(f.shell.spoken().unwrap().starts_with("Restored \"notes.txt\" to C:\\My Documents. "));
    assert_eq!(f.shell.launcher().unwrap().legend().0, note.0);
    // Empty Recycle Bin asks first, with the count and the size.
    search(&mut f.shell, "empty recycle bin");
    assert_eq!(selected_title(&f.shell), "Empty Recycle Bin");
    assert!(f.shell.launcher().unwrap().note.is_none(), "typing clears the note");
    press(&mut f.shell, Key::Enter);
    let question = f.shell.launcher().unwrap().question.clone().unwrap();
    assert_eq!(question.action.confirm.as_deref(), Some("Permanently delete the item in the Recycle Bin (5 bytes)? This cannot be undone."));
    assert!(f.shell.spoken().unwrap().ends_with("Enter to go on, Escape to cancel."));
    press(&mut f.shell, Key::Escape);
    assert_eq!(f.shell.bin_items().len(), 1, "Esc: nothing deleted");
    press(&mut f.shell, Key::Enter);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.bin_items().is_empty());
    assert_eq!(f.shell.launcher().unwrap().note.as_ref().unwrap().0, "Emptied the Recycle Bin: 1 item (5 bytes) deleted for good.");
    assert!(!f.root.join("C/My Documents/old.txt").exists());
}

#[test]
fn bin_lists_what_is_in_the_bin_to_restore_one_or_delete_it_for_good() {
    let mut f = fixture("bin-list");
    delete_file(&mut f, "report.txt", b"report");
    delete_file(&mut f, "cat.bmp", b"BM");
    // The Recycle Bin command's Enter types "bin ".
    search(&mut f.shell, "recycle bin");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.launcher().unwrap().query(), "bin ");
    assert_eq!(titles(&f.shell), ["cat.bmp", "report.txt", "Empty Recycle Bin"]);
    assert!(f.shell.spoken().unwrap().starts_with("cat.bmp, deleted, "));
    // Typed after it: found by name.
    search(&mut f.shell, "bin rep");
    assert_eq!(selected_title(&f.shell), "report.txt");
    // Ctrl+K: its actions; Delete for good asks.
    f.shell.key(Key::Char('k'), ctrl());
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.launcher().unwrap().question.is_some());
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.bin_items().len(), 1);
    assert_eq!(f.shell.launcher().unwrap().note.as_ref().unwrap().0, "Deleted \"report.txt\" for good.");
    // Restore and show it: back, and the folder window shows it selected.
    search(&mut f.shell, "bin");
    f.shell.key(Key::Enter, ctrl());
    assert!(!f.shell.launcher_open());
    assert!(f.root.join("C/My Documents/cat.bmp").exists());
    assert_eq!(f.shell.explorer_path().as_deref(), Some("\\My Documents"));
    // Picking bin items teaches the ranking nothing.
    assert!(!f.shell.launcher.history.picks.iter().any(|p| p.id.starts_with("bin:")));
    search(&mut f.shell, "bin");
    assert_eq!(titles(&f.shell), ["The Recycle Bin is empty"]);
}

// ── Settings, Launcher (#589) ─────────────────────────────────────────────

fn open_page(f: &mut Fixture) {
    f.shell.open_settings(super::super::settings::Section::Launcher);
    assert!(f.shell.settings().unwrap().launcher.is_some());
}

fn page(f: &Fixture) -> &super::page::Page {
    f.shell.settings().unwrap().launcher.as_ref().unwrap()
}

#[test]
fn the_shortcut_is_recorded_on_the_settings_page_and_used_at_once() {
    let mut f = fixture("record");
    open_page(&mut f);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.recording_hotkey());
    // While recording, Alt+Space is the page's, not the launcher's.
    assert!(!f.shell.is_launcher_key(Key::Char(' '), alt()));
    // Win+V is refused (clipboard history's), and does not open it.
    f.shell.key(Key::Char('v'), Mods { logo: true, ..Mods::default() });
    assert!(!f.shell.clip_open());
    assert!(page(&f).note.as_ref().unwrap().0.contains("clipboard history"));
    // Ctrl+Alt+K: free, kept at once.
    let keys = Mods { ctrl: true, alt: true, ..Mods::default() };
    f.shell.key(Key::Char('k'), keys);
    assert!(!f.shell.recording_hotkey());
    assert_eq!(f.shell.launcher_hotkey().label(), "Ctrl+Alt+K");
    assert!(!f.shell.is_launcher_key(Key::Char(' '), alt()));
    // It opens the launcher, whose legend names it.
    f.shell.key(Key::Char('k'), keys);
    assert!(f.shell.launcher_open());
    assert_eq!(f.shell.launcher().unwrap().hotkey, "Ctrl+Alt+K");
    f.shell.key(Key::Char('k'), keys);
    assert!(!f.shell.launcher_open());
    // Kept as a name the launcher's command shows too.
    f.shell.key(Key::Char('k'), keys);
    search(&mut f.shell, "launcher shortcut");
    assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().accessory, "Ctrl+Alt+K");
}

#[test]
fn choose_other_keys_in_the_launcher_opens_the_page_recording() {
    let mut f = fixture("record-from-launcher");
    search(&mut f.shell, "launcher shortcut");
    f.shell.key(Key::Enter, ctrl());
    assert!(!f.shell.launcher_open());
    assert!(f.shell.recording_hotkey());
    assert_eq!(f.shell.settings().unwrap().section, super::super::settings::Section::Launcher);
    // Ctrl+C is warned about; Enter takes it anyway.
    f.shell.key(Key::Char('c'), ctrl());
    assert_eq!(f.shell.launcher_hotkey(), Hotkey::ALT_SPACE, "not yet");
    assert!(page(&f).note.as_ref().unwrap().0.starts_with("Programs use Ctrl+C to copy"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.launcher_hotkey().label(), "Ctrl+C");
}

#[test]
fn the_search_engine_and_an_address_of_ones_own_from_the_page() {
    let mut f = fixture("engine-page");
    open_page(&mut f);
    // Tab to the engine row: Shortcut, Alt+Space, Turn off, engine.
    for _ in 0..3 {
        press(&mut f.shell, Key::Tab);
    }
    press(&mut f.shell, Key::Right);
    search(&mut f.shell, "rust");
    let web = f.shell.launcher().unwrap().listing.shown.iter().find(|s| s.entry.id == "fallback:web").unwrap().entry.clone();
    assert_eq!(web.actions[0].act, Do::Url("https://duckduckgo.com/?q=rust".into()));
    press(&mut f.shell, Key::Escape);
    // Custom: typed, checked, kept.
    f.shell.focus_settings();
    for _ in 0..5 {
        press(&mut f.shell, Key::Right);
    }
    assert_eq!(page(&f).engine, "Custom");
    type_text(&mut f.shell, "https://kagi.com/search?q={query}");
    press(&mut f.shell, Key::Enter);
    assert_eq!(page(&f).url_error, None);
    search(&mut f.shell, "rust");
    let web = f.shell.launcher().unwrap().listing.shown.iter().find(|s| s.entry.id == "fallback:web").unwrap().entry.clone();
    assert_eq!(web.actions[0].act, Do::Url("https://kagi.com/search?q=rust".into()));
    assert!(web.subtitle.starts_with("kagi.com,"));
}

#[test]
fn parts_turned_off_on_the_page_leave_the_results() {
    let mut f = fixture("parts");
    search(&mut f.shell, "12*7");
    assert_eq!(first(&f.shell).0, Kind::Answer);
    press(&mut f.shell, Key::Escape);
    f.shell.launcher_page_outcome(super::page::Outcome::Show(super::prefs::Part::Answers, false));
    f.shell.launcher_page_outcome(super::page::Outcome::Show(super::prefs::Part::Web, false));
    f.shell.launcher_page_outcome(super::page::Outcome::Show(super::prefs::Part::Programs, false));
    search(&mut f.shell, "12*7");
    assert!(f.shell.launcher().unwrap().listing.shown.iter().all(|s| s.entry.kind != Kind::Answer && s.entry.kind != Kind::Fallback));
    search(&mut f.shell, "notepad");
    assert!(!titles(&f.shell).contains(&"Notepad".to_string()));
    // Settings, Launcher stays findable, to turn them on again.
    search(&mut f.shell, "launcher");
    assert!(titles(&f.shell).contains(&"Launcher".to_string()));
    f.shell.launcher_page_outcome(super::page::Outcome::Show(super::prefs::Part::Programs, true));
    search(&mut f.shell, "notepad");
    assert!(titles(&f.shell).contains(&"Notepad".to_string()));
}

#[test]
fn clearing_history_on_the_page_can_be_undone() {
    let mut f = fixture("clear-undo");
    search(&mut f.shell, "pa");
    press(&mut f.shell, Key::Enter);
    let _ = f.shell.take_launch();
    open_page(&mut f);
    assert_eq!(page(&f).picks, 1);
    f.shell.launcher_page_outcome(super::page::Outcome::ClearHistory);
    assert_eq!(page(&f).picks, 0);
    assert_eq!(page(&f).cleared.as_deref(), Some("Forgot 1 learned pick. Undo puts them back."));
    assert_eq!(page(&f).focus, super::page::Focus::Undo);
    press(&mut f.shell, Key::Enter);
    assert_eq!(page(&f).picks, 1);
    assert!(page(&f).undo.is_none());
    assert_eq!(page(&f).cleared.as_deref(), Some("Put back 1 learned pick."));
}

/// #1820: Alt+Space finds a Start Menu shortcut a program made while the
/// session went on (the next time it opens), and starts its target.
#[test]
fn a_shortcut_added_to_the_start_menu_meanwhile_is_found() {
    let mut f = fixture("new-link");
    search(&mut f.shell, "orchid");
    assert!(!titles(&f.shell).iter().any(|t| t == "Orchid"));
    press(&mut f.shell, Key::Escape);
    let folder = f.root.join("C/WINDOWS/Start Menu/Programs");
    std::fs::create_dir_all(&folder).unwrap();
    let bytes = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\WINDOWS\\MSPAINT.EXE".into(), ..Default::default() });
    std::fs::write(folder.join("Orchid.lnk"), bytes).unwrap();
    search(&mut f.shell, "orchid");
    assert_eq!(first(&f.shell), (Kind::Program, "Orchid".to_string()));
}

/// #2566: on a prepared drive, `CMD.EXE` (in `SYSTEM` and `SysWOW64`) is
/// listed once as "Command Prompt" and found by "command", "command prompt",
/// "cmd", "cmd.exe" and "terminal".
#[test]
fn command_prompt_is_listed_once_and_found_by_its_name_and_by_cmd() {
    let mut f = fixture("cmd-name");
    crate::win32::crt::prepare_drive();
    f.shell.refresh();
    for query in ["command", "command prompt", "cmd", "CMD.EXE", "terminal"] {
        search(&mut f.shell, query);
        assert_eq!(first(&f.shell), (Kind::Program, "Command Prompt".to_string()), "{query}");
        let shown = titles(&f.shell);
        assert_eq!(shown.iter().filter(|t| t.eq_ignore_ascii_case("Command Prompt") || t.eq_ignore_ascii_case("cmd")).count(), 1, "{query}: {shown:?}");
        assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().subtitle, "C:\\WINDOWS\\SYSTEM\\CMD.EXE", "{query}");
    }
    search(&mut f.shell, "command");
    press(&mut f.shell, Key::Enter);
    assert_eq!(f.shell.take_launch().unwrap().path, "\\WINDOWS\\SYSTEM\\CMD.EXE");
    assert_eq!(super::builtin_program("cmd.exe"), Some(("Command Prompt", &["cmd", "terminal"][..])));
    assert_eq!(super::builtin_program("FIREFOX.EXE"), None);
}

/// #2566: every built-in program whose window name differs from its file
/// name (and a shortcut whose name differs from its target's) is found by
/// both, with or without Start Menu shortcuts, without duplicates.
#[test]
fn builtin_programs_are_found_by_window_name_and_by_file_name() {
    let mut f = fixture("builtin-names");
    crate::win32::crt::prepare_drive();
    let app_dir = f.root.join("C/Program Files/App Center");
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::write(app_dir.join("app-center-gui.exe"), b"MZ").unwrap();
    std::fs::write(app_dir.join("app-center.exe"), b"MZ").unwrap();
    let link = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\Program Files\\App Center\\app-center-gui.exe".into(), ..Default::default() });
    std::fs::write(f.root.join("C/WINDOWS/Start Menu/Programs/App Center.lnk"), link).unwrap();
    f.shell.refresh();

    // With Start Menu shortcuts present: Paint (`MSPAINT.EXE`), Calculator
    // (`CALC.EXE`), Notepad (`NOTEPAD.EXE`), App Center (`app-center-gui.exe`).
    for (queries, expected) in [
        (&["paint", "mspaint", "mspaint.exe"][..], "Paint"),
        (&["calculator", "calc", "calc.exe"], "Calculator"),
        (&["notepad", "notepad.exe"], "Notepad"),
        (&["app center", "app-center-gui", "app-center-gui.exe"], "App Center"),
    ] {
        for &query in queries {
            search(&mut f.shell, query);
            assert_eq!(first(&f.shell), (Kind::Program, expected.to_string()), "{query}");
            let count = titles(&f.shell).iter().filter(|t| t.eq_ignore_ascii_case(expected)).count();
            assert_eq!(count, 1, "{query} listed {expected} once: {:?}", titles(&f.shell));
        }
    }

    // The shell's own Windows programs: by window name and `.exe` name.
    for (queries, kind, expected) in [
        (&["task manager", "taskmgr", "taskmgr.exe"][..], Kind::Command, "Task Manager"),
        (&["windows explorer", "file explorer", "explorer", "explorer.exe"], Kind::Command, "Windows Explorer"),
        (&["settings", "control", "control panel", "control.exe"], Kind::Setting, "Settings"),
    ] {
        for &query in queries {
            search(&mut f.shell, query);
            assert_eq!(first(&f.shell), (kind, expected.to_string()), "{query}");
        }
    }

    // Typing "exe" alone matches "Run..." ("execute"), not every `.exe`.
    search(&mut f.shell, "exe");
    assert_eq!(first(&f.shell), (Kind::Command, "Run...".to_string()));

    // Without Start Menu shortcuts (only the `.exe` files on the drive):
    // still titled by their window names and found by both names.
    press(&mut f.shell, Key::Escape);
    let _ = std::fs::remove_dir_all(f.root.join("C/WINDOWS/Start Menu/Programs"));
    let _ = std::fs::remove_dir_all(f.root.join("C/ProgramData/Microsoft/Windows/Start Menu/Programs"));
    f.shell.refresh();
    for (queries, expected) in [
        (&["command", "cmd"][..], "Command Prompt"),
        (&["paint", "mspaint"], "Paint"),
        (&["calculator", "calc"], "Calculator"),
        (&["notepad", "notepad.exe"], "Notepad"),
        (&["app center", "app-center-gui"], "App Center"),
    ] {
        for &query in queries {
            search(&mut f.shell, query);
            assert_eq!(first(&f.shell), (Kind::Program, expected.to_string()), "without shortcuts: {query}");
        }
    }
}

/// #2566: another program's file of a built-in one's name keeps its own
/// name, so both are listed; a shortcut to it is found by its file name.
#[test]
fn another_programs_calc_exe_is_not_called_calculator() {
    let mut f = fixture("other-calc");
    crate::win32::crt::prepare_drive();
    let tools = f.root.join("C/Tools");
    std::fs::create_dir_all(&tools).unwrap();
    for file in ["calc.exe", "cmd.exe"] {
        std::fs::write(tools.join(file), b"MZ").unwrap();
    }
    let link = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\Tools\\cmd.exe".into(), ..Default::default() });
    std::fs::write(f.root.join("C/WINDOWS/Start Menu/Programs/Old Shell.lnk"), link).unwrap();
    f.shell.refresh();
    search(&mut f.shell, "calc");
    let programs: Vec<(String, String)> = {
        let shown = &f.shell.launcher().unwrap().listing.shown;
        shown.iter().filter(|s| s.entry.kind == Kind::Program).map(|s| (s.entry.title.clone(), s.entry.subtitle.clone())).collect()
    };
    assert!(programs.contains(&("calc".into(), "C:\\Tools\\calc.exe".into())), "{programs:?}");
    assert!(programs.iter().any(|(title, at)| title == "Calculator" && !at.contains("Tools")), "{programs:?}");
    search(&mut f.shell, "cmd");
    let shown = titles(&f.shell);
    assert!(shown.contains(&"Old Shell".to_string()) && shown.contains(&"Command Prompt".to_string()), "{shown:?}");
    let named = |path: &str| super::builtin_at(&super::parse_path(path)).map(|(name, _)| name);
    for path in ["C:\\WINDOWS\\calc.exe", "C:\\windows\\system32\\CALC.EXE", "C:\\WINDOWS\\SysWOW64\\calc.exe"] {
        assert_eq!(named(path), Some("Calculator"), "{path}");
    }
    assert_eq!(named("C:\\Program Files\\App Center\\app-center-gui.exe"), Some("App Center"));
    for path in ["C:\\calc.exe", "C:\\Tools\\calc.exe", "C:\\WINDOWS\\TEMP\\calc.exe", "C:\\Tools\\WINDOWS\\calc.exe"] {
        assert_eq!(named(path), None, "{path}");
    }
}

/// Opening the launcher again reads no shortcut again: what each starts is
/// kept with what the search found.
#[test]
fn opening_the_launcher_again_does_not_read_the_shortcuts_again() {
    let mut f = fixture("links-once");
    let seven = f.root.join("C/Program Files/7-Zip");
    std::fs::create_dir_all(&seven).unwrap();
    std::fs::write(seven.join("7zFM.exe"), b"MZ").unwrap();
    let link = f.root.join("C/WINDOWS/Start Menu/Programs/File Manager.lnk");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    std::fs::write(&link, crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\Program Files\\7-Zip\\7zFM.exe".into(), ..Default::default() })).unwrap();
    f.shell.refresh();
    search(&mut f.shell, "7zfm");
    assert_eq!(first(&f.shell), (Kind::Program, "File Manager".to_string()));
    press(&mut f.shell, Key::Escape);
    // (The same length: the look at the Start Menu's folders finds them as they were.)
    std::fs::write(&link, vec![0; std::fs::metadata(&link).unwrap().len() as usize]).unwrap();
    search(&mut f.shell, "7zfm");
    assert_eq!(first(&f.shell), (Kind::Program, "File Manager".to_string()));
}

#[test]
fn a_shortcuts_target_file_name_is_searchable_unless_it_has_arguments() {
    let mut f = fixture("shortcut-target-stem");
    crate::win32::crt::prepare_drive();
    let seven = f.root.join("C/Program Files/7-Zip");
    std::fs::create_dir_all(&seven).unwrap();
    std::fs::write(seven.join("7zFM.exe"), b"MZ").unwrap();
    let programs = f.root.join("C/WINDOWS/Start Menu/Programs");
    let fm = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\Program Files\\7-Zip\\7zFM.exe".into(), ..Default::default() });
    std::fs::write(programs.join("7-Zip File Manager.lnk"), fm).unwrap();
    let build = crate::win32::lnk::write(&crate::win32::lnk::ShellLink { target: "C:\\WINDOWS\\SYSTEM\\CMD.EXE".into(), arguments: "/k build.bat".into(), ..Default::default() });
    std::fs::write(programs.join("Build.lnk"), build).unwrap();
    f.shell.refresh();

    for query in ["7-zip", "7zfm", "7zfm.exe"] {
        search(&mut f.shell, query);
        assert_eq!(first(&f.shell), (Kind::Program, "7-Zip File Manager".to_string()), "{query}");
        assert_eq!(titles(&f.shell).iter().filter(|t| t.contains("7-Zip") || t.eq_ignore_ascii_case("7zFM")).count(), 1, "{query}");
    }
    // A shortcut with arguments (`CMD.EXE /k ...`) does not take "cmd" or
    // "terminal" away from Command Prompt, though its title is shorter.
    for query in ["cmd", "terminal", "command"] {
        search(&mut f.shell, query);
        assert_eq!(first(&f.shell), (Kind::Program, "Command Prompt".to_string()), "{query}");
    }
    search(&mut f.shell, "build");
    assert_eq!(first(&f.shell), (Kind::Program, "Build".to_string()));
}
