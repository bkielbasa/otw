//! Clipboard history in the shell, on a temporary drive C: set up like a
//! fresh install, watching a clipboard of its own (a fake one: programs'
//! copies are put there as `clipboard::publish` and `notify` would): what
//! Win+V, the launcher and Settings do with it.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::super::settings::Section;
use super::super::volume::Volume;
use super::super::{setup, Key, Mods, Shell};
use super::model::{Content, EXCLUDE};
use super::State;
use crate::win32::clipboard::{ClipFormat, SystemClipboard, CF_DIB, CF_TEXT, CF_UNICODETEXT};

struct Fixture {
    shell: Shell,
    clipboard: SystemClipboard,
    root: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn shell_on(volume: Volume, clipboard: &SystemClipboard) -> Shell {
    let mut shell = Shell::new(Some(volume), Vec::new());
    shell.set_screen(1024, 700);
    shell.cliphist = State::watching(clipboard.clone());
    shell
}

fn fixture(tag: &str) -> Fixture {
    let root = crate::win32::crt::TestDir::new(&format!("cliphist-{tag}")).kept();
    let source = root.join("source");
    std::fs::create_dir_all(&source).unwrap();
    for name in ["NOTEPAD.EXE", "MSPAINT.EXE"] {
        std::fs::write(source.join(name), b"MZ").unwrap();
    }
    let volume = Volume::Host(root.join("C"));
    setup::install(&volume, Some(&source)).unwrap();
    crate::win32::crt::TEST_DRIVE.with(|d| *d.borrow_mut() = Some(root.join("C")));
    let clipboard = SystemClipboard::default();
    let shell = shell_on(volume, &clipboard);
    Fixture { shell, clipboard, root }
}

/// A program's copy of `text` (Unicode and ANSI), as Notepad makes it.
fn text(text: &str) -> Vec<(ClipFormat, Vec<u8>)> {
    let mut unicode: Vec<u8> = text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    unicode.extend([0, 0]);
    let mut ansi = crate::win32::unicode::string_to_ansi(text);
    ansi.push(0);
    vec![(ClipFormat::Standard(CF_UNICODETEXT), unicode), (ClipFormat::Standard(CF_TEXT), ansi)]
}

fn named(name: &str, data: &[u8]) -> (ClipFormat, Vec<u8>) {
    (ClipFormat::Named(name.into()), data.to_vec())
}

/// A program changes the clipboard and closes it: whole at once.
fn copies(f: &mut Fixture, entries: Vec<(ClipFormat, Vec<u8>)>) {
    f.clipboard.with(|s| {
        s.entries = entries;
        // (Its EmptyClipboard took any earlier promises away.)
        s.delayed.clear();
        s.owner = 0;
        s.sequence += 1;
        s.notified = s.sequence;
        s.changed_by = 0;
    });
    f.shell.tick();
}

/// What is on the (fake) clipboard now, as text.
fn on_clipboard(f: &Fixture) -> Option<String> {
    f.clipboard.with(|s| super::model::text_of(&s.entries))
}

fn win_v(shell: &mut Shell) -> bool {
    shell.key(Key::Char('v'), Mods { logo: true, ..Mods::default() })
}

fn press(shell: &mut Shell, key: Key) {
    shell.key(key, Mods::default());
}

fn ctrl(shell: &mut Shell, key: Key) {
    shell.key(key, Mods { ctrl: true, ..Mods::default() });
}

fn type_text(shell: &mut Shell, text: &str) {
    for ch in text.chars() {
        shell.key(Key::Char(ch), Mods::default());
    }
}

fn texts(shell: &Shell) -> Vec<String> {
    shell.clip_history().items.iter().map(|i| i.text.clone()).collect()
}

fn turned_on(tag: &str) -> Fixture {
    let mut f = fixture(tag);
    f.shell.set_clip_history(true);
    f
}

#[test]
fn win_v_with_the_history_off_says_what_it_does_and_turns_it_on() {
    let mut f = fixture("off");
    copies(&mut f, text("before"));
    assert!(texts(&f.shell).is_empty(), "off: nothing kept");
    assert!(win_v(&mut f.shell));
    assert!(f.shell.clip_open());
    assert!(f.shell.wants_keyboard(), "the panel has the keyboard");
    assert!(f.shell.spoken().unwrap().starts_with("Clipboard history is off."));
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.clip_history_on(), "kept in Windows' value");
    let (_, data) = crate::win32::registry::query(&f.shell.clip_key(), "EnableClipboardHistory").unwrap();
    assert_eq!(data, 1u32.to_le_bytes());
    // What was on the clipboard is the first item; the panel lists it.
    assert_eq!(texts(&f.shell), ["before"]);
    assert!(f.shell.clip_panel().unwrap().on);
    assert!(f.shell.spoken().unwrap().starts_with("Text, before"));
    // Win+V again closes it.
    assert!(win_v(&mut f.shell));
    assert!(!f.shell.clip_open());
}

#[test]
fn a_copy_is_kept_once_whole_and_a_private_one_never() {
    let mut f = turned_on("a_copy_is_kept_once_whole_and_a_private_");
    // Half-way through a copy (the clipboard still open): not yet.
    f.clipboard.with(|s| {
        s.entries = text("hunter2");
        s.sequence += 1;
    });
    f.shell.tick();
    assert!(texts(&f.shell).is_empty());
    // The password manager's format arrives and the clipboard closes.
    let mut private = text("hunter2");
    private.push(named(EXCLUDE, &[]));
    copies(&mut f, private);
    assert!(texts(&f.shell).is_empty(), "never kept");
    let mut zero = text("token");
    zero.push(named("CanIncludeInClipboardHistory", &0u32.to_le_bytes()));
    copies(&mut f, zero);
    copies(&mut f, text("first"));
    copies(&mut f, text("second"));
    copies(&mut f, text("first"));
    assert_eq!(texts(&f.shell), ["first", "second"], "the same copy again moves up");
    assert_eq!(f.shell.clip_history().items[0].times, 2);
}

#[test]
fn enter_pastes_the_older_item_into_the_program_that_had_the_keyboard() {
    let mut f = turned_on("enter_pastes_the_older_item_into_the_pro");
    f.shell.focus_program();
    let mut rich = text("Hello from WordPad");
    rich.push(named("Rich Text Format", b"{\\rtf1 {\\b Hello} from WordPad}"));
    copies(&mut f, rich);
    let mut surface = crate::win32::gfx::Surface::new(20, 10, 24);
    surface.put(0, 0, 0xFF0000);
    copies(&mut f, vec![(ClipFormat::Standard(CF_DIB), crate::win32::clipboard::surface_to_dib(&surface))]);
    assert_eq!(f.shell.clip_history().items[0].content, Content::Image);
    win_v(&mut f.shell);
    // The newest first: the picture, then the text.
    assert!(f.shell.spoken().unwrap().starts_with("Image, 20 x 10"));
    press(&mut f.shell, Key::Down);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.clip_open());
    assert!(!f.shell.wants_keyboard(), "the keyboard is the program's again");
    assert_eq!(on_clipboard(&f).as_deref(), Some("Hello from WordPad"));
    assert!(f.clipboard.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Named("Rich Text Format".into()))), "every format, as copied");
    assert!(f.shell.take_paste(), "the desktop types Ctrl+V");
    assert!(!f.shell.take_paste(), "once");
    // It is on top now, and the paste is not a new item.
    f.shell.tick();
    assert_eq!(texts(&f.shell), ["Hello from WordPad", ""]);
    // Shift+Enter: as plain text, the formatting gone.
    win_v(&mut f.shell);
    f.shell.key(Key::Enter, Mods { shift: true, ..Mods::default() });
    assert_eq!(f.clipboard.with(|s| s.entries.len()), 2);
    assert_eq!(on_clipboard(&f).as_deref(), Some("Hello from WordPad"));
    assert!(f.shell.take_paste());
    // Ctrl+Enter only copies.
    win_v(&mut f.shell);
    press(&mut f.shell, Key::Down);
    ctrl(&mut f.shell, Key::Enter);
    assert!(!f.shell.take_paste());
    assert!(f.clipboard.with(|s| s.entries.iter().any(|(f, _)| *f == ClipFormat::Standard(CF_DIB))));
    // With the desktop's own window in front, it is only copied.
    f.shell.focus_desktop();
    win_v(&mut f.shell);
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.take_paste());
}

#[test]
fn pinned_items_survive_a_restart_and_the_rest_do_not() {
    let mut f = turned_on("pinned_items_survive_a_restart_and_the_r");
    copies(&mut f, text("my address"));
    copies(&mut f, text("passing thought"));
    win_v(&mut f.shell);
    press(&mut f.shell, Key::Down);
    ctrl(&mut f.shell, Key::Char('p'));
    assert!(f.shell.clip_history().items.iter().any(|i| i.pinned && i.text == "my address"));
    assert!(f.shell.spoken().unwrap().contains("pinned"));
    let file = f.root.join("C/WINDOWS/Local Settings/Application Data/Microsoft/Windows/Clipboard/Pinned.otw");
    assert!(file.exists(), "kept in the user's local application data");
    // A restart: a new shell, a new (empty) clipboard.
    let clipboard = SystemClipboard::default();
    let mut again = shell_on(Volume::Host(f.root.join("C")), &clipboard);
    again.tick();
    assert_eq!(texts(&again), ["my address"]);
    assert!(again.clip_history().items[0].pinned);
    // Unpinning the last removes the file.
    let id = again.clip_history().items[0].id;
    again.clip_pin(id, false);
    assert!(!file.exists());
}

#[test]
fn delete_and_clear_all_from_the_panel() {
    let mut f = turned_on("delete_and_clear_all_from_the_panel");
    for t in ["a", "b", "c"] {
        copies(&mut f, text(t));
    }
    win_v(&mut f.shell);
    press(&mut f.shell, Key::Delete);
    assert_eq!(texts(&f.shell), ["b", "a"]);
    assert!(f.shell.spoken().unwrap().starts_with("Text, b"), "the next one is selected");
    ctrl(&mut f.shell, Key::Char('p'));
    f.shell.key(Key::Delete, Mods { ctrl: true, shift: true, ..Mods::default() });
    assert!(f.shell.spoken().unwrap().starts_with("Clear all 1 unpinned items?"));
    press(&mut f.shell, Key::Enter);
    assert_eq!(texts(&f.shell), ["b"]);
    assert!(f.shell.clip_open(), "it stays open");
    press(&mut f.shell, Key::Escape);
    assert!(!f.shell.clip_open());
}

#[test]
fn another_user_gets_their_own_history() {
    let mut f = turned_on("another_user_gets_their_own_history");
    copies(&mut f, text("mine"));
    assert_eq!(texts(&f.shell), ["mine"]);
    // As after a log off and someone else's log on.
    f.shell.cliphist.user = Some(String::from("HKEY_USERS\\someone-else"));
    f.shell.tick();
    assert!(texts(&f.shell).is_empty());
}

#[test]
fn settings_turn_it_on_and_clear_the_clipboard_data() {
    let mut f = fixture("settings");
    f.shell.open_settings(Section::Clipboard);
    let page = f.shell.settings().unwrap().clipboard.as_ref().unwrap();
    assert!(!page.on);
    press(&mut f.shell, Key::Char(' '));
    assert!(f.shell.clip_history_on());
    assert!(f.shell.settings().unwrap().clipboard.as_ref().unwrap().on);
    copies(&mut f, text("pin me"));
    let id = f.shell.clip_history().items[0].id;
    f.shell.clip_pin(id, true);
    copies(&mut f, text("forget me"));
    assert_eq!(f.shell.settings().unwrap().clipboard.as_ref().unwrap().kept, (2, 1));
    press(&mut f.shell, Key::Tab);
    press(&mut f.shell, Key::Enter);
    assert_eq!(texts(&f.shell), ["pin me"], "every unpinned item went");
    assert_eq!(on_clipboard(&f), None, "and the clipboard is empty");
    let page = f.shell.settings().unwrap().clipboard.as_ref().unwrap();
    assert_eq!(page.note.as_deref(), Some("Cleared."));
    // Off again: nothing kept while it is.
    f.shell.key(Key::Tab, Mods { shift: true, ..Mods::default() });
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.clip_history_on());
    copies(&mut f, text("while off"));
    assert!(texts(&f.shell).is_empty());
    assert_eq!(super::super::settings::section_of_page("clipboard").0, Some(Section::Clipboard));
}

#[test]
fn the_panel_follows_the_users_scale() {
    let mut f = turned_on("the_panel_follows_the_users_scale");
    let key = format!("{}\\Control Panel\\Desktop", f.shell.user_key());
    crate::win32::registry::set(&key, "LogPixels", 4, &144u32.to_le_bytes());
    win_v(&mut f.shell);
    let panel = f.shell.clip_panel().unwrap();
    assert_eq!(panel.scale, super::super::panel::Scale(150));
    assert_eq!(panel.rect().width(), 960);
}

#[test]
fn win_v_from_the_launcher_switches_to_clipboard_history() {
    let mut f = turned_on("win_v_from_the_launcher_switches_to_clip");
    f.shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() });
    assert!(f.shell.launcher_open());
    win_v(&mut f.shell);
    assert!(!f.shell.launcher_open());
    assert!(f.shell.clip_open());
}

// ── In the launcher (#585) ───────────────────────────────────────────────

fn launcher_titles(shell: &Shell) -> Vec<(super::super::launcher::model::Kind, String)> {
    let l = shell.launcher().unwrap();
    l.listing.items().iter().map(|&row| l.listing.at(row).unwrap()).map(|s| (s.entry.kind, s.entry.title.clone())).collect()
}

fn search(shell: &mut Shell, text: &str) {
    if !shell.launcher_open() {
        shell.key(Key::Char(' '), Mods { alt: true, ..Mods::default() });
    }
    shell.launcher.open.as_mut().unwrap().set_query("");
    type_text(shell, text);
}

#[test]
fn the_launcher_lists_clippings_after_clip_and_pastes_one() {
    use super::super::launcher::model::Kind;
    let mut f = turned_on("the_launcher_lists_clippings_after_clip_");
    f.shell.focus_program();
    copies(&mut f, text("meeting notes for friday"));
    copies(&mut f, text("https://example.com/agenda"));
    copies(&mut f, text("shopping list"));
    search(&mut f.shell, "clip");
    let listed = launcher_titles(&f.shell);
    assert_eq!(&listed[..3], &[(Kind::Clipping, "shopping list".to_string()), (Kind::Clipping, "https://example.com/agenda".into()), (Kind::Clipping, "meeting notes for friday".into())]);
    assert_eq!(listed.last().unwrap().1, "Open clipboard history");
    type_text(&mut f.shell, " fri");
    assert_eq!(launcher_titles(&f.shell)[0].1, "meeting notes for friday");
    assert_eq!(f.shell.spoken().unwrap(), "meeting notes for friday, clipboard, Text, 1 of 2");
    press(&mut f.shell, Key::Enter);
    assert!(!f.shell.launcher_open());
    assert_eq!(on_clipboard(&f).as_deref(), Some("meeting notes for friday"));
    assert!(f.shell.take_paste(), "pasted into the program that had the keyboard");
    // Ctrl+Enter copies only.
    search(&mut f.shell, "clip shop");
    ctrl(&mut f.shell, Key::Enter);
    assert_eq!(on_clipboard(&f).as_deref(), Some("shopping list"));
    assert!(!f.shell.take_paste());
    // Pinning from the action panel keeps the launcher open.
    search(&mut f.shell, "clip agenda");
    let actions: Vec<String> = f.shell.launcher().unwrap().selected_entry().unwrap().actions.iter().map(|a| a.label.clone()).collect();
    assert_eq!(actions, ["Paste", "Copy", "Paste as plain text", "Pin", "Delete from clipboard history", "Open clipboard history"]);
    ctrl(&mut f.shell, Key::Char('k'));
    for _ in 0..3 {
        press(&mut f.shell, Key::Down);
    }
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.launcher_open());
    assert!(f.shell.clip_history().items.iter().any(|i| i.pinned && i.text.contains("agenda")));
    assert_eq!(f.shell.launcher().unwrap().selected_entry().unwrap().accessory, "Pinned");
}

#[test]
fn the_launchers_own_search_shows_a_few_matching_clippings() {
    use super::super::launcher::model::Kind;
    let mut f = turned_on("the_launchers_own_search_shows_a_few_mat");
    copies(&mut f, text("notepad tips and tricks"));
    search(&mut f.shell, "tricks");
    assert!(launcher_titles(&f.shell).contains(&(Kind::Clipping, "notepad tips and tricks".to_string())));
    // Two letters: too few to look in what was copied.
    search(&mut f.shell, "tr");
    assert!(!launcher_titles(&f.shell).iter().any(|(k, _)| *k == Kind::Clipping));
    // Nothing of it while the history is off.
    f.shell.set_clip_history(false);
    search(&mut f.shell, "tricks");
    assert!(!launcher_titles(&f.shell).iter().any(|(k, _)| *k == Kind::Clipping));
    search(&mut f.shell, "clip");
    assert_eq!(launcher_titles(&f.shell), [(Kind::Command, "Clipboard history is off".to_string())]);
    press(&mut f.shell, Key::Enter);
    assert!(f.shell.clip_open(), "the panel says what it does and offers to turn it on");
    assert!(!f.shell.clip_panel().unwrap().on);
    // The command finds the history too.
    press(&mut f.shell, Key::Escape);
    search(&mut f.shell, "clipboard hist");
    assert_eq!(launcher_titles(&f.shell)[0], (Kind::Command, "Clipboard history".to_string()));
}

#[test]
fn ctrl_v_pastes_into_the_shells_own_fields() {
    let mut f = fixture("field");
    crate::shell::launcher::copy_text("pasted\nsecond line");
    search(&mut f.shell, "x ");
    ctrl(&mut f.shell, Key::Char('v'));
    assert_eq!(f.shell.launcher().unwrap().query(), "x pasted");
}

#[test]
fn a_text_field_types_nothing_for_win_v() {
    // In the VM the logon screen's user name field got a "v" for Win+V.
    let mut edit = super::super::Edit::default();
    edit.key(Key::Char('v'), Mods { logo: true, ..Mods::default() });
    assert_eq!(edit.text, "");
    edit.key(Key::Char('v'), Mods::default());
    assert_eq!(edit.text, "v");
}

#[test]
fn a_screenshot_is_kept_as_an_image() {
    let mut f = turned_on("a_screenshot_is_kept_as_an_image");
    f.shell.focus_program();
    let (w, h) = (1024, 700);
    let mut image = crate::win32::gfx::Surface::new(w, h, 32);
    for (i, px) in image.pixels.iter_mut().enumerate() {
        *px = i as u32 & 0xFF_FFFF;
    }
    let rect = super::super::Rect::sized(0, 0, w, h);
    let frozen = super::super::capture::Frozen { image, pointer: (500, 400), shape: super::super::cursor::Shape::Arrow, windows: Vec::new(), active: None, monitors: vec![rect] };
    // Print Screen, the screen, a drag: copied and saved.
    assert!(f.shell.key(Key::PrintScreen, Mods::default()));
    f.shell.screen_taken(frozen);
    f.shell.pointer_down(120, 150, super::super::Button::Left, true, &[]);
    f.shell.pointer_move(319, 249);
    f.shell.pointer_up(319, 249, super::super::Button::Left, true);
    assert!(!f.shell.capturing());
    f.shell.tick();
    let top = &f.shell.clip_history().items[0];
    assert_eq!(top.content, Content::Image);
    assert!(f.clipboard.with(|s| s.entries.iter().any(|(k, _)| *k == ClipFormat::Named("PNG".into()))));
    win_v(&mut f.shell);
    assert!(f.shell.spoken().unwrap().starts_with("Image, 200 x 100"), "{:?}", f.shell.spoken());
}

/// #632: the markup window's picture follows its edits onto the
/// clipboard; clipboard history keeps one item for it, the picture as it
/// is now, not one per pause in the editing. A pinned one stays as it was.
#[test]
fn a_marked_up_screenshot_is_one_item_replaced_as_it_changes() {
    let mut f = turned_on("a_marked_up_screenshot_is_one_item");
    f.shell.focus_program();
    let (w, h) = (1024, 700);
    let mut image = crate::win32::gfx::Surface::new(w, h, 32);
    for (i, px) in image.pixels.iter_mut().enumerate() {
        *px = (i as u32).wrapping_mul(2654435761) & 0xFF_FFFF;
    }
    let rect = super::super::Rect::sized(0, 0, w, h);
    let frozen = super::super::capture::Frozen { image, pointer: (500, 400), shape: super::super::cursor::Shape::Arrow, windows: Vec::new(), active: None, monitors: vec![rect] };
    assert!(f.shell.key(Key::PrintScreen, Mods { logo: true, ..Mods::default() }));
    f.shell.screen_taken(frozen);
    f.shell.tick();
    let images = |shell: &Shell| shell.clip_history().items.iter().filter(|i| i.content == Content::Image).map(|i| i.id).collect::<Vec<_>>();
    assert_eq!(images(&f.shell).len(), 1, "the screenshot");
    let guest = f.shell.screenshots.saved.clone().expect("saved");
    f.shell.open_markup(&guest);
    assert!(f.shell.markup().is_some());
    let mut at = crate::shell::now();
    // A pen stroke from where the last one ended: each picture differs.
    let mut stroke = |f: &mut Fixture, arrow: Key| {
        press(&mut f.shell, Key::Char('p'));
        press(&mut f.shell, Key::Enter);
        for _ in 0..3 {
            ctrl(&mut f.shell, arrow);
        }
        press(&mut f.shell, Key::Enter);
        at += std::time::Duration::from_secs(2);
        f.shell.capture_tick(at);
        f.shell.tick();
    };
    stroke(&mut f, Key::Right);
    stroke(&mut f, Key::Down);
    let kept = images(&f.shell);
    assert_eq!(kept.len(), 1, "one item for the session: {:?}", f.shell.clip_history().items.iter().map(|i| i.title()).collect::<Vec<_>>());
    let png = f.clipboard.with(|s| s.entries.iter().find(|(k, _)| *k == ClipFormat::Named("PNG".into())).map(|(_, d)| d.clone())).unwrap();
    let top = f.shell.clip_history().items[0].formats();
    assert!(top.iter().any(|(k, d)| *k == ClipFormat::Named("PNG".into()) && *d == png), "the item is the picture as it is now");
    // Pinned, it stays as it was; the next edit is an item of its own.
    f.shell.clip_pin(kept[0], true);
    stroke(&mut f, Key::Left);
    let now = images(&f.shell);
    assert_eq!(now.len(), 2);
    assert!(now.contains(&kept[0]));
    // ... which the edit after it replaces again.
    stroke(&mut f, Key::Up);
    assert_eq!(images(&f.shell).len(), 2);
}

/// A program that runs, and its window that owns what it copies, as the
/// history's asks find them: (process, window).
fn owner_process() -> (u32, u32) {
    use crate::win32::kobj;
    let pid = kobj::with(|k| k.new_pid(1, false));
    let hwnd = kobj::window_slot(pid) << kobj::HWND_SLOT_SHIFT | 0x10;
    kobj::with(|k| k.add_window(hwnd, pid));
    (pid, hwnd)
}

fn ended(pid: u32) {
    crate::win32::kobj::with(|k| k.end(pid, 0));
}

/// What was sent to process `pid` and waits there.
fn sent_to(pid: u32) -> Vec<crate::win32::xmsg::Message> {
    crate::win32::kobj::with(|k| k.inbox.get(&pid).map(|q| q.iter().cloned().collect()).unwrap_or_default())
}

/// A program copies only promises (`SetClipboardData(format, NULL)`) and
/// closes the clipboard.
fn promises(f: &mut Fixture, owner: u32, pid: u32, delayed: Vec<ClipFormat>) {
    f.clipboard.with(|s| {
        s.entries.clear();
        s.delayed = delayed;
        s.owner = owner;
        s.sequence += 1;
        s.notified = s.sequence;
        s.changed_by = pid;
    });
    f.shell.tick();
}

#[test]
fn a_copy_of_promised_text_is_asked_of_its_owner_once_and_kept() {
    let mut f = turned_on("promised");
    let (pid, owner) = owner_process();
    promises(&mut f, owner, pid, vec![ClipFormat::Standard(CF_UNICODETEXT), ClipFormat::Standard(CF_TEXT)]);
    // Asked for the Unicode text (once, not waited for), nothing kept yet.
    let asked = sent_to(pid);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!((asked[0].hwnd, asked[0].message, asked[0].wparam), (owner, 0x0305, CF_UNICODETEXT));
    assert_eq!(asked[0].kind, crate::win32::xmsg::Kind::Sent);
    assert!(f.shell.cliphist.asking());
    assert!(texts(&f.shell).is_empty());
    f.shell.tick();
    assert_eq!(sent_to(pid).len(), 1, "asked again");
    // The owner renders it (WM_RENDERFORMAT's SetClipboardData): no new
    // change, the same one whole.
    f.clipboard.with(|s| {
        s.entries = text("Zażółć gęślą jaźń 😀");
        s.delayed.clear();
    });
    f.shell.tick();
    assert_eq!(texts(&f.shell), vec!["Zażółć gęślą jaźń 😀".to_string()]);
    assert!(!f.shell.cliphist.asking());
    // The message the owner never took is dropped.
    assert!(sent_to(pid).is_empty());
    f.shell.tick();
    assert_eq!(texts(&f.shell).len(), 1);
    ended(pid);
}

#[test]
fn an_owner_that_does_not_answer_holds_nothing_up() {
    let mut f = turned_on("hung-owner");
    f.shell.cliphist = std::mem::take(&mut f.shell.cliphist).with_render_wait(std::time::Duration::ZERO);
    let (pid, owner) = owner_process();
    promises(&mut f, owner, pid, vec![ClipFormat::Standard(CF_DIB)]);
    assert_eq!(sent_to(pid).len(), 1);
    // Time is up at the next look: the shell goes on, nothing kept.
    f.shell.tick();
    assert!(!f.shell.cliphist.asking());
    assert!(texts(&f.shell).is_empty());
    assert!(sent_to(pid).is_empty());
    // The next copy is kept as usual.
    copies(&mut f, text("after"));
    assert_eq!(texts(&f.shell), vec!["after".to_string()]);
    ended(pid);
}

#[test]
fn a_promised_private_marker_keeps_the_copy_out_without_asking() {
    let mut f = turned_on("promised-private");
    let (pid, owner) = owner_process();
    promises(&mut f, owner, pid, vec![ClipFormat::Standard(CF_UNICODETEXT), ClipFormat::Named(EXCLUDE.into())]);
    assert!(sent_to(pid).is_empty());
    assert!(!f.shell.cliphist.asking());
    assert!(texts(&f.shell).is_empty());
    // CanIncludeInClipboardHistory promised: asked for, its 0 keeps it out.
    promises(&mut f, owner, pid, vec![ClipFormat::Standard(CF_UNICODETEXT), ClipFormat::Named(super::model::CAN_INCLUDE.into())]);
    let asked: Vec<(u32, Option<Vec<u8>>)> = sent_to(pid).into_iter().map(|m| (m.wparam, m.data)).collect();
    assert_eq!(asked, vec![(CF_UNICODETEXT, None), (0xC000, Some(super::model::CAN_INCLUDE.as_bytes().to_vec()))]);
    f.clipboard.with(|s| {
        s.entries = text("secret");
        s.entries.push(named(super::model::CAN_INCLUDE, &0u32.to_le_bytes()));
        s.delayed.clear();
    });
    f.shell.tick();
    assert!(texts(&f.shell).is_empty());
    ended(pid);
}
