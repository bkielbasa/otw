//! Tests of a new folder given a name it cannot simply take (#2408):
//! Windows' own dialog asked in each of the ways the probe tried
//! (`testdata/filedlg2408-windows.txt`, group rename, printed by
//! `scripts/windows-oracle/filedlg2408.c`), replayed round by round; and
//! Backspace in the list (group more).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, Memory};
use super::tests::{dialog, entry, note, NOTE, TEXT};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2408-windows.txt");

/// One round of group rename.
#[derive(Default)]
struct Round {
    label: &'static str,
    /// The name typed for the new folder.
    typed: &'static str,
    /// The boxes that came up: (caption, the default button's id).
    boxes: Vec<(&'static str, u32)>,
    /// What was pressed in each: a button's id, or None for the box
    /// closed.
    answers: Vec<Option<u32>>,
    /// The WM_NOTIFY codes the hook heard after the name was typed.
    heard: Vec<i32>,
    /// What the folder held afterwards: (name, a folder).
    left: Vec<(&'static str, bool)>,
    /// The list's items afterwards: (name as shown, selected).
    items: Vec<(&'static str, bool)>,
    /// The class of the window with the focus afterwards.
    focus: &'static str,
}

fn quoted(line: &'static str, after: &str) -> &'static str {
    line[line.find(after).unwrap() + after.len()..].split('"').nth(1).unwrap()
}

fn number(line: &str, after: &str) -> i64 {
    line[line.find(after).unwrap() + after.len()..].split(|c: char| !(c.is_ascii_digit() || c == '-')).next().unwrap().parse().unwrap()
}

fn group(name: &str) -> impl Iterator<Item = &'static str> {
    let first = format!("group {name}:");
    WINDOWS.lines().skip_while(move |l| !l.starts_with(&first)).skip(1).take_while(|l| !l.starts_with("end of group"))
}

fn rounds() -> Vec<Round> {
    let mut rounds: Vec<Round> = Vec::new();
    let mut named = false;
    for line in group("rename") {
        let text = line.trim_start();
        if line.starts_with("round ") {
            rounds.push(Round { label: line, ..Round::default() });
            named = false;
            continue;
        }
        let round = rounds.last_mut().unwrap();
        if text.ends_with(" typed in it and Enter:") {
            round.typed = quoted(text, "");
            named = true;
        } else if text.starts_with("a box: ") {
            round.boxes.push((quoted(text, "caption "), number(text, " id ") as u32));
        } else if text.starts_with("the box's button ") {
            round.answers.push(Some(number(text, "button ") as u32));
        } else if text.starts_with("WM_CLOSE posted to the box") {
            round.answers.push(None);
        } else if text.starts_with("the hook: WM_NOTIFY code ") && named {
            round.heard.push(number(text, "code ") as i32);
        } else if text.starts_with("in the folder: ") {
            round.left.push((quoted(text, ": "), text.ends_with("(a folder)")));
        } else if text.starts_with("item ") {
            round.items.push((quoted(text, ": "), text.ends_with("state 0003")));
        } else if text.starts_with("after that: the focus is in a ") {
            round.focus = text.strip_prefix("after that: the focus is in a ").unwrap().split(' ').next().unwrap();
        }
    }
    rounds
}

/// Keys the keyboard gives: `\n` Enter, `\x1b` Escape, else a character.
fn keys(ctx: &ApiContext, text: &str) {
    let mut shared = ctx.shared.borrow_mut();
    for unit in text.encode_utf16() {
        let (vk, ch) = match unit {
            0x0A => (0x0D, 13),
            0x1B => (0x1B, 0x1B),
            _ => (0, u32::from(unit)),
        };
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: true, ch: Some(ch), origin: None, given: None });
        shared.gui.input.push_back(crate::win32::RawInput::Key { vk, down: false, ch: None, origin: None, given: None });
    }
    shared.gui.script = Some(["t 30"].map(String::from).into());
}

/// Windows' six rounds, for a 32- and a 64-bit program: which box comes
/// up for the name typed (its caption and default button are the ones
/// OTW's box has), and what each answer leaves: on the disk, in the
/// list, selected, heard by the hook, and where the focus is.
#[test]
fn a_name_that_cannot_be_taken_is_asked_about_as_on_windows() {
    let rounds = rounds();
    assert_eq!(rounds.len(), 6, "the rounds kept");
    for ptr in [4, 8] {
        for round in &rounds {
            let what = format!("ptr {ptr}: {}", round.label);
            let (ctx, drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            // (What the probe made for each round.)
            std::fs::create_dir_all(drive.join("fd2408/r/mine")).unwrap();
            std::fs::write(drive.join("fd2408/r/mine/inner.txt"), b"x").unwrap();
            std::fs::write(drive.join("fd2408/r/taken.txt"), b"x").unwrap();
            let mut memory = Memory::new(ptr);
            let (hwnd, heard, _list) = dialog(&ctx, &mut memory, "C:\\fd2408\\r");
            let view = list_of(&ctx, hwnd);
            let lst1 = controls::dialog_item_of(&ctx, hwnd, FILE_LIST_ID);
            super::super::command(&ctx, &mut memory, hwnd, bars::NEW_FOLDER, 0);
            let index = entry(&ctx, hwnd, "New folder");
            heard.borrow_mut().clear();

            // The box Windows showed is the one OTW has for this name.
            let ours = if round.typed.contains(naming::NOT_IN_A_NAME) {
                naming::CHARACTERS
            } else if drive.join("fd2408/r").join(round.typed.to_lowercase()).is_dir() {
                naming::REPLACE
            } else {
                naming::FILE_THERE
            };
            assert!(!round.boxes.is_empty() && round.boxes.len() == round.answers.len(), "{what}");
            for shown in &round.boxes {
                assert_eq!(*shown, (ours.0, ours.2), "{what}: the box's caption and default button");
            }
            // Each answer as a key: Enter for the default button; N for
            // No (a box of Yes and No has no other way out here, where
            // Windows' can be closed, which is No); Escape for Cancel.
            let typed: String = round
                .answers
                .iter()
                .map(|answer| match answer {
                    Some(id) if *id == ours.2 => '\n',
                    _ if ours == naming::REPLACE => 'n',
                    _ => '\x1b',
                })
                .collect();
            keys(&ctx, &typed);

            let units: Vec<u8> = round.typed.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            memory.write_bytes(TEXT, &units).unwrap();
            note(&mut memory, view, LVN_ENDLABELEDITW, &crate::win32::x64::LVITEM, &[(1, index), (5, TEXT)]);
            assert_eq!(notified(&ctx, &mut memory, hwnd, u64::from(NOTE)), Some(0), "{what}: the name is not the entry's");
            let pressed = |input: &crate::win32::RawInput| matches!(input, crate::win32::RawInput::Key { down: true, .. });
            assert!(!ctx.shared.borrow().gui.input.iter().any(pressed), "{what}: every answer went to a box");
            assert_eq!(*heard.borrow(), round.heard, "{what}");
            assert!(user::is_window(&ctx, hwnd) && folder(&ctx, hwnd).as_deref() == Some("C:\\fd2408\\r"), "{what}: the dialog is still up");

            // The disk.
            let mut held: Vec<(String, bool)> = std::fs::read_dir(drive.join("fd2408/r")).unwrap().filter_map(Result::ok).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir())).collect();
            held.sort_by_key(|entry| entry.0.to_lowercase());
            let left: Vec<(String, bool)> = round.left.iter().filter(|entry| entry.0 != "inner.txt").map(|&(name, is_dir)| (name.to_string(), is_dir)).collect();
            assert_eq!(held, left, "{what}");
            assert!(drive.join("fd2408/r/mine/inner.txt").is_file(), "{what}");

            // The list (Windows shows a file without its extension, and
            // the new folder last until the list is read again).
            let selected = ctx.shared.borrow().gui.window(lst1).unwrap().control.selected;
            let names: Vec<String> = with_state(&ctx, hwnd, |s| s.entries.iter().map(|e| e.0.trim_end_matches(".txt").to_string()).collect()).unwrap();
            let mut shown: Vec<&str> = round.items.iter().map(|item| item.0).collect();
            shown.sort_by_key(|name| name.to_lowercase());
            assert_eq!(names, shown, "{what}");
            let marked = round.items.iter().find(|item| item.1).map(|item| item.0);
            assert_eq!(usize::try_from(selected).ok().map(|i| names[i].as_str()), marked, "{what}: the item selected");
            assert_eq!(round.focus, "SysListView32", "{what}");
            assert_eq!(ctx.shared.borrow().gui.focus_hwnd, view, "{what}: the focus is the list view's");
            finish(&ctx, hwnd);
            user::destroy_window(&ctx, &mut memory, hwnd);
        }
    }
}

/// With no one to answer nothing is put together: the folder keeps its
/// name and the one that is there what it holds.
#[test]
fn a_box_nobody_answers_keeps_the_name() {
    let (ctx, drive) = context();
    std::fs::create_dir_all(drive.join("fd2408/r/mine")).unwrap();
    std::fs::write(drive.join("fd2408/r/taken.txt"), b"x").unwrap();
    let mut memory = Memory::new(4);
    let (hwnd, _heard, _list) = dialog(&ctx, &mut memory, "C:\\fd2408\\r");
    super::super::command(&ctx, &mut memory, hwnd, bars::NEW_FOLDER, 0);
    for name in ["mine", "taken.txt"] {
        let index = entry(&ctx, hwnd, "New folder") as usize;
        assert!(!renamed(&ctx, &mut memory, hwnd, index, name), "{name}");
        assert!(drive.join("fd2408/r/New folder").is_dir(), "{name}");
    }
    finish(&ctx, hwnd);
    user::destroy_window(&ctx, &mut memory, hwnd);
}

/// Backspace in the list goes up as the Up button does (group more: the
/// key itself, and WM_KEYDOWN posted to the list view): the list view's
/// LVN_KEYDOWN with VK_BACK, and the hook hears what it heard on
/// Windows. Another key does nothing.
#[test]
fn backspace_in_the_list_goes_up() {
    let lines: Vec<&str> = group("more").collect();
    let after = |from: &str| -> (Vec<i32>, &'static str) {
        let at = lines.iter().position(|l| l.trim_start().starts_with(from)).unwrap();
        let heard: Vec<&str> = lines[at + 1..].iter().take_while(|l| l.contains("the hook: ")).copied().collect();
        (heard.iter().map(|l| number(l, "code ") as i32).collect(), quoted(heard[0], "CDM_GETFOLDERPATH="))
    };
    let presses = [after("Backspace pressed and let go"), after("WM_KEYDOWN and WM_KEYUP of Backspace posted")];
    for ptr in [4, 8] {
        let (ctx, drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        std::fs::create_dir_all(drive.join("fd2408/a/deep")).unwrap();
        let mut memory = Memory::new(ptr);
        // (The folders above were shown by the dialogs before, as the
        // probe's were.)
        for shown in ["C:\\fd2408", "C:\\fd2408\\a"] {
            let (hwnd, _, _) = dialog(&ctx, &mut memory, shown);
            finish(&ctx, hwnd);
            user::destroy_window(&ctx, &mut memory, hwnd);
        }
        let (hwnd, heard, _list) = dialog(&ctx, &mut memory, "C:\\fd2408\\a\\deep");
        let view = list_of(&ctx, hwnd);
        let key = |memory: &mut Memory, vk: u32| {
            heard.borrow_mut().clear();
            // (NMLVKEYDOWN: the header, then wVKey.)
            note(memory, view, LVN_KEYDOWN, &crate::win32::x64::NMLISTVIEW, &[]);
            memory.write_u32(NOTE + 3 * ptr, vk).unwrap();
            notified(&ctx, memory, hwnd, u64::from(NOTE))
        };
        key(&mut memory, 0x41);
        assert_eq!((heard.borrow().len(), folder(&ctx, hwnd).unwrap().as_str()), (0, "C:\\fd2408\\a\\deep"), "ptr {ptr}: another key");
        for (codes, path) in &presses {
            assert_eq!(key(&mut memory, VK_BACK), Some(0), "ptr {ptr}");
            assert_eq!(*heard.borrow(), *codes, "ptr {ptr}: {path}");
            assert_eq!(folder(&ctx, hwnd).unwrap(), *path, "ptr {ptr}");
        }
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
    }
}
