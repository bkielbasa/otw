//! Tests of the Explorer-style file dialog's bar of places, toolbar and
//! size grip (#2345): Windows' own dialog
//! (`testdata/filedlg2345-windows.txt`, `scripts/windows-oracle/filedlg2345.c`)
//! replayed. (What the two toolbars make of the buttons they are given
//! is the toolbar's: `toolbar_filedlg_tests.rs` in the comctl crate.)

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2345-windows.txt");

/// A `child depth=0` line: class, id, visible, place, style.
type Child = (String, u32, bool, (i32, i32, i32, i32), u32);

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap()
}

fn child(line: &str) -> Child {
    let (x, y) = word(line, " at ").split_once(',').unwrap();
    let (w, h) = line[line.find(" at ").unwrap()..].split_whitespace().nth(2).unwrap().split_once('x').unwrap();
    let id: i32 = word(line, "id=").parse().unwrap();
    (word(line, "class=").into(), id as u32, word(line, "visible=") == "1", (x.parse().unwrap(), y.parse().unwrap(), w.parse().unwrap(), h.parse().unwrap()), u32::from_str_radix(word(line, "style="), 16).unwrap())
}

/// The lines of round `name` from its line `from` (a prefix) to the next
/// line that is no child's.
fn children(name: &str, from: &str) -> Vec<Child> {
    WINDOWS
        .lines()
        .skip_while(|l| !l.starts_with(&format!("round {name}")))
        .skip_while(|l| !l.starts_with(from))
        .skip(1)
        .take_while(|l| l.starts_with("    child "))
        .filter(|l| l.starts_with("    child depth=0 "))
        .map(child)
        .collect()
}

/// The bars and the grip among a dialog's kept children.
fn bars_of_windows(all: Vec<Child>) -> Vec<Child> {
    all.into_iter().filter(|c| matches!((c.0.as_str(), c.1), ("ToolbarWindow32", _) | ("Static", TOOLBAR_ID) | ("ScrollBar", _))).collect()
}

/// A dialog with a hook, `flags`, showing `folder`.
fn dialog(ptr: u32, flags: u32, folder: &str) -> (ApiContext, crate::win32::crt::TestDir, Memory, u32) {
    let (ctx, drive) = context();
    ctx.shared.borrow_mut().x64 = ptr == 8;
    let mut memory = Memory::new(ptr);
    ofn(&mut memory, true, "", folder, 1);
    set_flags(&mut memory, flags);
    View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
    let request = read_request(&ctx, &mut memory, OFN, false, true);
    let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
    (ctx, drive, memory, hwnd)
}

/// OTW's window of `class` and `id` in `dialog`, as a kept line says it.
fn ours(ctx: &ApiContext, dialog: u32, class: &str, id: u32) -> Option<Child> {
    let shared = ctx.shared.borrow();
    shared.gui.windows.iter().find(|w| w.parent == dialog && w.id == id && w.class == class).map(|w| (w.class.clone(), w.id, w.visible, (w.x, w.y, w.width, w.height), w.style))
}

/// The window's kind: its style without WS_VISIBLE (kept apart here).
fn kind(style: u32) -> u32 {
    style & !WS_VISIBLE
}

/// Every drawing is 16 x 16 in the letters `icon::from_art` knows.
#[test]
fn the_drawings_are_whole() {
    for art in PLACE_ART.iter().chain(&TOOLBAR_ART) {
        assert_eq!(art.len(), 256, "{art}");
        assert!(art.bytes().all(|b| b".kwbyrgGo".contains(&b)), "{art}");
        assert!(art.bytes().any(|b| b != b'.'), "something is drawn");
    }
    assert_eq!((PLACE_ART.len(), PLACES.len()), (5, 5));
}

/// The toolbar (over its hidden Static, which GetDlgItem finds) and the
/// bar of places are where Windows has them, with its ids, classes and
/// styles, for 32- and 64-bit programs; a dialog that cannot be sized
/// has no grip.
#[test]
fn the_bars_are_where_windows_has_them() {
    let windows = bars_of_windows(children("b1 open", "  shown:"));
    assert_eq!(windows.iter().map(|c| (c.0.as_str(), c.1)).collect::<Vec<_>>(), [("Static", 0x440), ("ToolbarWindow32", 0x440), ("ToolbarWindow32", 0x4A0)]);
    for ptr in [4, 8] {
        let (ctx, _drive, mut memory, hwnd) = dialog(ptr, 0x8_0024, "C:\\Dokumenty");
        assert_eq!(client(&ctx, hwnd), (555, 385));
        for line in &windows {
            let window = ours(&ctx, hwnd, &line.0, line.1).unwrap_or_else(|| panic!("ptr {ptr}: no {line:?}"));
            assert_eq!((window.2, window.3, kind(window.4)), (line.2, line.3, kind(line.4)), "ptr {ptr}: {line:?}");
        }
        let first = controls::dialog_item_of(&ctx, hwnd, TOOLBAR_ID);
        assert_eq!(ctx.shared.borrow().gui.window(first).unwrap().class, "Static", "GetDlgItem(stc1) is the hidden Static");
        assert!(ours(&ctx, hwnd, "ScrollBar", GRIP_ID).is_none(), "no grip");
        // The order: after Look in, before the list.
        // (Later children are earlier among the windows.)
        let order: Vec<u32> = user::children(&ctx.shared.borrow().gui, hwnd).into_iter().rev().map(|c| ctx.shared.borrow().gui.window(c).unwrap().id).collect();
        let at = |id: u32| order.iter().position(|&o| o == id).unwrap();
        assert!(at(LOOK_IN_ID) < at(TOOLBAR_ID) && at(TOOLBAR_ID) < at(PLACES_ID) && at(PLACES_ID) < at(FILE_LIST_ID), "{order:x?}");
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// OFN_ENABLESIZING: a size grip in the corner; sized by 100 x 50 the
/// grip stays in the corner, the toolbar and its Static widen by 100,
/// the bar of places grows 50 taller - every kept line of round b3.
#[test]
fn a_sizable_dialog_has_a_grip_and_its_bars_follow_its_size() {
    let grip = bars_of_windows(children("b3 open", "  shown:"));
    assert_eq!(grip.len(), 1);
    assert_eq!((grip[0].0.as_str(), grip[0].1, grip[0].3), ("ScrollBar", GRIP_ID, (538, 368, 17, 17)));
    let sized = bars_of_windows(children("b3 open", "  sized by 100 x 50"));
    assert_eq!(sized.len(), 4);
    for ptr in [4, 8] {
        let (ctx, _drive, mut memory, hwnd) = dialog(ptr, 0x88_0024, "C:\\Dokumenty");
        let window = ours(&ctx, hwnd, "ScrollBar", GRIP_ID).expect("a grip");
        assert_eq!((window.2, window.3, kind(window.4)), (true, grip[0].3, kind(grip[0].4)), "ptr {ptr}");
        let (x, y, w, h) = place(&ctx, hwnd);
        user::set_window_pos(&ctx, &mut memory, hwnd, 0, x, y, w + 100, h + 50, SWP_NOZORDER | SWP_NOACTIVATE);
        resized(&ctx, &mut memory, hwnd, 0);
        assert_eq!(client(&ctx, hwnd), (655, 435));
        for line in &sized {
            let window = ours(&ctx, hwnd, &line.0, line.1).unwrap_or_else(|| panic!("ptr {ptr}: no {line:?}"));
            assert_eq!((window.2, window.3), (line.2, line.3), "ptr {ptr}: {line:?}");
        }
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// The commands are Windows': the places 41060 to 41064 in its order,
/// the toolbar's 40971, 40961, 40962 and 40970 (every `button` line of
/// round b1).
#[test]
fn the_buttons_have_windows_commands() {
    let commands: Vec<(u32, String)> = WINDOWS
        .lines()
        .filter(|l| l.starts_with("    button "))
        .map(|l| (word(l, "command ").parse().unwrap(), l.split("text=\"").nth(1).unwrap().split('"').next().unwrap().to_string()))
        .collect();
    let places: Vec<(u32, String)> = PLACES.iter().enumerate().map(|(i, name)| (PLACE_FIRST + i as u32, name.to_string())).collect();
    let toolbar: Vec<(u32, String)> = [BACK, UP, NEW_FOLDER, VIEWS].into_iter().map(|c| (c, String::new())).collect();
    assert_eq!(commands, [places, toolbar].concat());
}

/// The TBBUTTONs the bars are given, for 32- and 64-bit programs: 20
/// and 32 bytes, iString the name's address after them (-1: none).
#[test]
fn the_buttons_are_tbbuttons_of_the_programs_size() {
    let buttons = [Button { image: 3, command: UP, state: TBSTATE_ENABLED, style: 0, text: None }, Button { image: 1, command: PLACE_FIRST, state: place_state(0, true), style: BTNS_NOPREFIX, text: Some("Żó") }];
    let narrow = button_table(4, 0x5000, &buttons);
    assert_eq!(narrow.len(), 40 + 6);
    assert_eq!(narrow[..20], [3, 0, 0, 0, 0x01, 0xA0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    assert_eq!(narrow[20..40], [1, 0, 0, 0, 0x64, 0xA0, 0, 0, 0x25, 0x20, 0, 0, 0, 0, 0, 0, 0x28, 0x50, 0, 0]);
    assert_eq!(narrow[40..], [0x7B, 0x01, 0xF3, 0, 0, 0]);
    let wide = button_table(8, 0x5000, &buttons);
    assert_eq!(wide.len(), 64 + 6);
    assert_eq!(wide[8..10], [4, 0]);
    assert_eq!(wide[24..32], [0xFF; 8]);
    assert_eq!(wide[32 + 24..64], [0x40, 0x50, 0, 0, 0, 0, 0, 0]);
}

/// Up goes a level up and stops in the drive's root; Back goes through
/// the folders left, the latest first; This PC shows the drive's root;
/// the hook hears CDN_FOLDERCHANGE of each.
#[test]
fn up_back_and_a_place_show_folders() {
    for ptr in [4, 8] {
        let (ctx, _drive, mut memory, hwnd) = dialog(ptr, 0x8_0024, "C:\\Dokumenty\\Żółw");
        let at = |ctx: &ApiContext| folder(ctx, hwnd).unwrap();
        assert_eq!(at(&ctx), "C:\\Dokumenty\\Żółw");
        super::super::command(&ctx, &mut memory, hwnd,BACK, 0);
        assert_eq!(at(&ctx), "C:\\Dokumenty\\Żółw", "nowhere to go back to");
        super::super::command(&ctx, &mut memory, hwnd,UP, 0);
        assert_eq!(at(&ctx), "C:\\Dokumenty");
        super::super::command(&ctx, &mut memory, hwnd,UP, 0);
        assert_eq!(at(&ctx), "C:\\");
        super::super::command(&ctx, &mut memory, hwnd,UP, 0);
        assert_eq!(at(&ctx), "C:\\", "a drive's root is the top");
        assert_eq!(folders_left(&ctx, hwnd), ["C:\\Dokumenty\\Żółw", "C:\\Dokumenty"]);
        super::super::command(&ctx, &mut memory, hwnd,BACK, 0);
        assert_eq!(at(&ctx), "C:\\Dokumenty");
        super::super::command(&ctx, &mut memory, hwnd,BACK, 0);
        assert_eq!(at(&ctx), "C:\\Dokumenty\\Żółw");
        assert!(folders_left(&ctx, hwnd).is_empty());
        // This PC: the root of the drive shown; Network: nowhere.
        super::super::command(&ctx, &mut memory, hwnd,PLACE_FIRST + 3, 0);
        assert_eq!(at(&ctx), "C:\\");
        super::super::command(&ctx, &mut memory, hwnd,PLACE_FIRST + 4, 0);
        assert_eq!(at(&ctx), "C:\\");
        assert_eq!(folders_left(&ctx, hwnd), ["C:\\Dokumenty\\Żółw"]);
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}

/// The folder above a folder.
#[test]
fn the_folder_above() {
    assert_eq!(above("C:\\a\\b").as_deref(), Some("C:\\a"));
    assert_eq!(above("C:\\a").as_deref(), Some("C:\\"));
    assert_eq!(above("C:\\a\\").as_deref(), Some("C:\\"));
    assert_eq!(above("C:\\"), None);
}

/// New Folder makes "New folder" in the folder shown (as Windows did in
/// round n1), then "New folder (2)", and lists it.
#[test]
fn new_folder_makes_a_folder_in_the_folder_shown() {
    let (ctx, drive, mut memory, hwnd) = dialog(4, 0x8_0024, "C:\\Dokumenty");
    super::super::command(&ctx, &mut memory, hwnd, NEW_FOLDER, 0);
    assert!(drive.join("Dokumenty/New folder").is_dir());
    super::super::command(&ctx, &mut memory, hwnd, NEW_FOLDER, 0);
    assert!(drive.join("Dokumenty/New folder (2)").is_dir());
    let listed = with_state(&ctx, hwnd, |s| s.entries.clone()).unwrap();
    assert!(listed.contains(&("New folder".to_string(), true)) && listed.contains(&("New folder (2)".to_string(), true)), "{listed:?}");
    assert_eq!(folder(&ctx, hwnd).unwrap(), "C:\\Dokumenty", "the dialog stays");
    finish(&ctx, hwnd);
    user::destroy_window(&ctx, &mut memory, hwnd);
}

/// A place is a folder that is there: Home the profile, Desktop, the
/// Documents for Libraries; one that is not there is no place to go.
#[test]
fn a_place_is_a_folder_that_is_there() {
    let (ctx, _drive, mut memory, hwnd) = dialog(4, 0x8_0024, "C:\\Dokumenty");
    for (index, csidl) in [(0, 0x28), (1, 0x10), (2, 0x05)] {
        let path = unicode::special_folder(&ctx, csidl);
        let there = path.as_ref().is_some_and(|p| is_folder(&ctx, p));
        assert_eq!(place_folder(&ctx, index, "C:\\Dokumenty"), path.filter(|_| there), "place {index}");
    }
    assert_eq!(place_folder(&ctx, 3, "C:\\Dokumenty").as_deref(), Some("C:\\"));
    assert_eq!(place_folder(&ctx, 4, "C:\\"), None);
    finish(&ctx, hwnd);
    user::destroy_window(&ctx, &mut memory, hwnd);
}
