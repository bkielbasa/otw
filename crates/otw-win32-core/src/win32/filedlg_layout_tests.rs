//! Tests of the Explorer-style file dialog's size, its controls' places
//! and File name's list (#2316): Windows' own dialog
//! (`testdata/filedlg2316-windows.txt`, `scripts/windows-oracle/filedlg2314.c`)
//! replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2316-windows.txt");
/// The rounds before these that chose files, in the probe's order.
const BEFORE: &str = include_str!("testdata/filedlg2314-windows.txt");

/// A control of Windows' dialog: a `child depth=0` line.
#[derive(Debug, PartialEq, Eq)]
struct Control {
    class: String,
    id: u32,
    visible: bool,
    rect: (i32, i32, i32, i32),
    style: u32,
    text: String,
}

/// One dialog of `group controls`.
#[derive(Debug)]
struct Shown {
    name: String,
    save: bool,
    flags: u32,
    client: (i32, i32),
    window: (i32, i32),
    controls: Vec<Control>,
}

/// The word after `label` in `line`.
fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap()
}

fn size(text: &str) -> (i32, i32) {
    let (w, h) = text.split_once('x').unwrap();
    (w.parse().unwrap(), h.parse().unwrap())
}

fn shown() -> Vec<Shown> {
    let mut all: Vec<Shown> = Vec::new();
    for line in WINDOWS.lines().skip_while(|l| *l != "group controls").skip(1).take_while(|l| !l.starts_with("group ")) {
        if let Some(rest) = line.strip_prefix("round ") {
            let (name, asked) = rest.rsplit_once(": ").unwrap();
            let flags = u32::from_str_radix(word(asked, "flags ").trim_end_matches(','), 16).unwrap();
            all.push(Shown { name: name.into(), save: asked.contains("Save"), flags, client: (0, 0), window: (0, 0), controls: Vec::new() });
        } else if line.starts_with("  shown:") {
            let last = all.last_mut().unwrap();
            last.client = size(word(line, "client "));
            last.window = size(line.split_whitespace().nth(3).unwrap());
        } else if line.starts_with("    child depth=0 ") {
            let (x, y) = word(line, " at ").split_once(',').unwrap();
            let (w, h) = size(line[line.find(" at ").unwrap()..].split_whitespace().nth(2).unwrap());
            all.last_mut().unwrap().controls.push(Control {
                class: word(line, "class=").into(),
                id: word(line, "id=").parse().unwrap(),
                visible: word(line, "visible=") == "1",
                rect: (x.parse().unwrap(), y.parse().unwrap(), w, h),
                style: u32::from_str_radix(word(line, "style="), 16).unwrap(),
                text: line.split("text=\"").nth(1).unwrap().trim_end_matches('"').into(),
            });
        }
    }
    all
}

/// The controls OTW's dialog has of Windows': not its toolbars (the
/// bar of places, the one right of Look in), the folder view (OTW's
/// list is lst1 itself, shown) nor the hidden stc1.
fn ours(control: &Control) -> bool {
    !matches!(control.class.as_str(), "ToolbarWindow32" | "SHELLDLL_DefView" | "#32770") && control.id != 0x440
}

/// Every Explorer-style dialog of the measurement, for 32- and 64-bit
/// programs: OTW's is the size of Windows' (571 x 424; 571 x 421 with
/// the Read only box and no Help), and each standard control has
/// Windows' id, class, place, size, text and visibility - File name
/// (cmb13) a ComboBoxEx32 22 high with the types 28 below it, the Read
/// only box and Help there but hidden unless asked for, the rows a row
/// higher when either is shown.
#[test]
fn an_explorer_style_dialog_has_windows_size_and_controls() {
    let all = shown();
    assert_eq!(all.len(), 7, "the dialogs kept");
    for ptr in [4, 8] {
        for dialog in &all {
            let (ctx, _drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Memory::new(ptr);
            ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
            set_flags(&mut memory, dialog.flags);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let request = read_request(&ctx, &mut memory, OFN, dialog.save, true);
            let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
            let what = format!("ptr {ptr}, {}", dialog.name);
            assert_eq!(client(&ctx, hwnd), dialog.client, "{what}: the client area");
            let (_, _, w, h) = place(&ctx, hwnd);
            assert_eq!((w, h), dialog.window, "{what}: the window");
            for control in dialog.controls.iter().filter(|c| ours(c)) {
                let item = controls::dialog_item_of(&ctx, hwnd, control.id);
                assert_ne!(item, 0, "{what}: {control:?} is there");
                let shared = ctx.shared.borrow();
                let window = shared.gui.window(item).unwrap();
                assert_eq!(window.parent, hwnd, "{what}: {control:?}");
                assert!(window.class.eq_ignore_ascii_case(&control.class), "{what}: {control:?} is a {}", window.class);
                assert_eq!((window.x, window.y, window.width, window.height), control.rect, "{what}: {control:?}");
                // (lst1 is OTW's list of files, shown; Windows' is
                // hidden under its folder view.)
                if control.id == FILE_LIST_ID {
                    continue;
                }
                assert_eq!(window.visible, control.visible, "{what}: {control:?}");
                // (Look in and the types show the folder and the type.)
                if !matches!(control.id, LOOK_IN_ID | TYPE_ID) {
                    assert_eq!(window.title, control.text, "{what}: {control:?}");
                }
                // The kind of control: WS_GROUP, WS_TABSTOP and a
                // label's, a button's or a combo box's own bits
                // (owner-drawn apart: OTW draws Look in itself).
                let kind = if control.class == "ComboBox" { 0x3_020F } else { 0x3_0FFF };
                assert_eq!(window.style & kind, control.style & kind, "{what}: the style of {control:?}");
            }
            finish(&ctx, hwnd);
            user::destroy_window(&ctx, &mut memory, hwnd);
        }
    }
}

/// What the measurement says, in short.
#[test]
fn the_kept_dialogs_hold_each_case() {
    let all = shown();
    let of = |name: &str| all.iter().find(|d| d.name == name).unwrap_or_else(|| panic!("no round {name}"));
    let rect = |name: &str, id: u32| of(name).controls.iter().find(|c| c.id == id).unwrap().rect;
    assert_eq!((of("ctl save").window, of("ctl open, the read only box").window), ((571, 424), (571, 421)));
    assert_eq!((rect("ctl save", FILE_COMBO_ID), rect("ctl save", TYPE_ID)), ((195, 328, 246, 22), (195, 356, 246, 21)), "the types 28 below File name");
    assert_eq!((rect("ctl save, help", FILE_COMBO_ID), rect("ctl save, help", HELP_ID)), ((195, 299, 246, 22), (474, 354, 75, 23)));
    assert_eq!(rect("ctl open, several files", FILE_LIST_ID), (99, 36, 450, 283));
    let classes: Vec<&str> = of("ctl save").controls.iter().filter(|c| c.id == FILE_COMBO_ID).map(|c| c.class.as_str()).collect();
    assert_eq!(classes, ["ComboBoxEx32"], "cmb13 at the dialog's level");
}

/// The files a line of rounds chose: of the item dialogs' `result:` and
/// the others' `answer=1 ... lpstrFile "..."` lines.
fn chosen(line: &str) -> Option<String> {
    let line = line.trim_start();
    if let Some(path) = line.strip_prefix("result: ") {
        return Some(path.to_string());
    }
    line.starts_with("answer=1").then(|| line.split("lpstrFile \"").nth(1).unwrap().split('"').next().unwrap().to_string())
}

/// The rounds of `group names` and `names2`: (the round's line, the
/// list Windows showed when it was dropped if it was, the file chosen).
fn name_rounds() -> Vec<(String, Option<Vec<String>>, Option<String>)> {
    let mut all: Vec<(String, Option<Vec<String>>, Option<String>)> = Vec::new();
    for line in WINDOWS.lines().skip_while(|l| *l != "group names") {
        if let Some(rest) = line.strip_prefix("round ") {
            // (The rounds m4 are kept as their first line: each chose
            // the file it names.)
            let many = rest.starts_with("m4 ").then(|| rest.split("lpstrFile \"").nth(1).unwrap().trim_end_matches('"').to_string());
            all.push((rest.to_string(), None, many));
        } else if line.starts_with("  cmb13 dropped:") {
            all.last_mut().unwrap().1 = Some(Vec::new());
        } else if line.starts_with("  cmb13 item ") {
            let path = line.split('"').nth(1).unwrap().to_string();
            all.last_mut().unwrap().1.as_mut().unwrap().push(path);
        } else if let Some(path) = chosen(line) {
            all.last_mut().unwrap().2 = Some(path);
        }
    }
    all
}

/// File name's list as Windows filled it, round by round, with OTW's
/// dialogs (32- and 64-bit): empty until it drops; then the files the
/// user chose lately in any program and any kind of file dialog, whole
/// paths, the latest first, one chosen again moved to the front; only
/// those the type shown lists (all files: the .log too); 20 at most.
/// What is typed in File name stays as the list is filled.
#[test]
fn file_names_list_holds_the_files_chosen_lately() {
    let rounds = name_rounds();
    assert_eq!(rounds.len(), 3 + 3 + 27 + 1, "the rounds kept");
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        std::fs::create_dir_all(drive.join("fd2314")).unwrap();
        // The files chosen before these rounds, by the probe's other
        // programs (item dialogs and hooked ones alike).
        for path in BEFORE.lines().filter_map(chosen) {
            filedlg_kept::keep_names(&ctx, &[path]);
        }
        for (round, list, choice) in &rounds {
            let what = format!("ptr {ptr}, round {round}");
            ctx.shared.borrow_mut().program_path = format!("C:\\Probe\\{}.exe", if round.starts_with('n') { "names" } else { "names2" }).into_bytes();
            // "Text (*.txt)" and "All files (*.*)": the second one in
            // the rounds that say "all files".
            ofn(&mut memory, true, "", "C:\\Dokumenty", if round.contains("all files") { 2 } else { 1 });
            set_flags(&mut memory, OFN_EXPLORER | OFN_ENABLEHOOK | OFN_HIDEREADONLY);
            View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
            let request = read_request(&ctx, &mut memory, OFN, round.contains("GetSaveFileNameW"), true);
            let dialog = open(&ctx, &mut memory, &request, 0).unwrap().0;
            let combo = controls::dialog_item_of(&ctx, dialog, FILE_COMBO_ID);
            let items = |ctx: &ApiContext| -> Vec<String> {
                let list = controls::list_of(ctx, combo);
                ctx.shared.borrow().gui.window(list).unwrap().control.items.iter().map(|item| String::from_utf16_lossy(&controls::item_units(item))).collect()
            };
            assert_eq!(user::send(&ctx, &mut memory, combo, 0x0146, 0, 0), 0, "{what}: CB_GETCOUNT before it drops");
            set_file_name(&ctx, dialog, "typed.txt");
            if let Some(list) = list {
                // CB_SHOWDROPDOWN, as the probe drops it.
                user::send(&ctx, &mut memory, combo, 0x014F, 1, 0);
                assert_eq!(&items(&ctx), list, "{what}");
                assert_eq!(user::send(&ctx, &mut memory, combo, 0x0146, 0, 0) as usize, list.len(), "{what}: CB_GETCOUNT");
                user::send(&ctx, &mut memory, combo, 0x014F, 0, 0);
                assert_eq!(file_name(&ctx, dialog), "typed.txt", "{what}: File name stays");
            }
            if let Some(path) = choice {
                // (Chosen as the probe chose it: named, then IDOK.)
                conclude(&ctx, &mut memory, dialog, vec![path.clone()], false);
                assert_eq!(finish(&ctx, dialog).map(|c| c.paths), Some(vec![path.clone()]), "{what}");
            } else {
                finish(&ctx, dialog);
            }
            user::destroy_window(&ctx, &mut memory, dialog);
        }
    }
}

/// The list is the user's: another user's dialogs show none of it; the
/// item dialogs show it too; an old-style dialog has no list (its File
/// name is edt1) and adds nothing.
#[test]
fn file_names_list_is_one_users() {
    use crate::win32::security::{Sid, Token};
    let (ctx, _drive) = context();
    let user = |name: &str, rid: u32| {
        ctx.shared.borrow_mut().token = Token::user(name, Sid::new(5, &[21, 1, 2, 3, rid]), false, &format!("C:\\Users\\{name}"), false);
    };
    user("Alice", 1000);
    filedlg_kept::keep_names(&ctx, &["C:\\Dokumenty\\Żaba.txt".into(), "C:\\Dokumenty\\obraz.bmp".into()]);
    filedlg_kept::keep_names(&ctx, &["c:\\dokumenty\\żaba.TXT".into()]);
    assert_eq!(filedlg_kept::names(&ctx), ["c:\\dokumenty\\żaba.TXT", "C:\\Dokumenty\\obraz.bmp"], "one chosen again is the latest, once");
    assert_eq!(recent_of(&filedlg_kept::names(&ctx), &["*.bmp".into(), "*.png".into()]), ["C:\\Dokumenty\\obraz.bmp"]);
    user("Bob", 1001);
    assert!(filedlg_kept::names(&ctx).is_empty(), "another user");
    user("Alice", 1000);
    assert_eq!(filedlg_kept::names(&ctx).len(), 2);
    // More than are kept: the oldest go.
    for n in 0..300 {
        filedlg_kept::keep_names(&ctx, &[format!("C:\\Dokumenty\\{n}.txt")]);
    }
    let kept = filedlg_kept::names(&ctx);
    assert_eq!((kept.len(), kept[0].as_str()), (200, "C:\\Dokumenty\\299.txt"));
    assert_eq!(recent_of(&kept, &["*.txt".into()]).len(), 20);
}
