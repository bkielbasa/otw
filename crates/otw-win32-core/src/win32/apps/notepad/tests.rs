//! Notepad's behaviours, on a drive of the test's own: files and their
//! encodings, editing, the questions it asks, its command line.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::command::{arguments, parse, title, Command};
use super::history::{diff, Change, History};
use super::search::{find, replace_all as replace_every, selected_is_match, Query};
use super::text::{decode, detect, encode, line_column, line_count, line_start, time_date, Encoding, Eol, Format};
use super::*;
use crate::win32::apps::tests::context;
use crate::win32::apps::ui::{form_layout, Answer, Ask, SCRIPT};
use crate::win32::nt6::testing::Sparse;

fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn utf16(text: &str, little: bool, bom: bool) -> Vec<u8> {
    let mark: &[u8] = match (bom, little) {
        (false, _) => &[],
        (true, true) => &[0xFF, 0xFE],
        (true, false) => &[0xFE, 0xFF],
    };
    mark.iter().copied().chain(text.encode_utf16().flat_map(|u| if little { u.to_le_bytes() } else { u.to_be_bytes() })).collect()
}

// ── Encodings and line endings ───────────────────────────────────────────

/// Files of every form Notepad reads: their bytes, and the form found.
fn samples() -> Vec<(&'static str, Vec<u8>, Format)> {
    let form = |encoding, bom, eol| Format { encoding, bom, eol };
    vec![
        ("empty", Vec::new(), form(Encoding::Utf8, false, Eol::CrLf)),
        ("ascii", b"one\r\ntwo\r\n".to_vec(), form(Encoding::Utf8, false, Eol::CrLf)),
        ("one line", b"no line end".to_vec(), form(Encoding::Utf8, false, Eol::CrLf)),
        ("utf-8", "Zażółć gęślą jaźń\r\n😀 emoji\r\n".as_bytes().to_vec(), form(Encoding::Utf8, false, Eol::CrLf)),
        ("utf-8 with a mark", [&[0xEF, 0xBB, 0xBF][..], "żółw\r\n".as_bytes()].concat(), form(Encoding::Utf8, true, Eol::CrLf)),
        ("utf-8, unix", "pierwsza\ndruga\n\ntrzecia".as_bytes().to_vec(), form(Encoding::Utf8, false, Eol::Lf)),
        ("utf-8, old mac", b"a\rb\rc\r".to_vec(), form(Encoding::Utf8, false, Eol::Cr)),
        ("utf-16 le", utf16("Zażółć\r\n😀\r\n", true, true), form(Encoding::Utf16Le, true, Eol::CrLf)),
        ("utf-16 be", utf16("Zażółć\r\n😀\r\n", false, true), form(Encoding::Utf16Be, true, Eol::CrLf)),
        ("utf-16 le, unix", utf16("a\nb\n", true, true), form(Encoding::Utf16Le, true, Eol::Lf)),
        ("utf-16 le without a mark", utf16("plain text\r\nmore\r\n", true, false), form(Encoding::Utf16Le, false, Eol::CrLf)),
        ("utf-16 be without a mark", utf16("plain text\nmore\n", false, false), form(Encoding::Utf16Be, false, Eol::Lf)),
        ("utf-16, only the mark", vec![0xFF, 0xFE], form(Encoding::Utf16Le, true, Eol::CrLf)),
        // "café déjà" and a euro sign in code page 1252: no UTF-8.
        ("ansi", b"caf\xE9 d\xE9j\xE0 \x80\r\nnext\r\n".to_vec(), form(Encoding::Ansi, false, Eol::CrLf)),
        ("ansi, unix", b"na\xEFve\n".to_vec(), form(Encoding::Ansi, false, Eol::Lf)),
    ]
}

#[test]
fn a_file_is_read_in_the_form_its_bytes_show() {
    for (name, bytes, format) in samples() {
        assert_eq!(decode(&bytes, 1252).format, format, "{name}");
        assert_eq!(detect(&bytes), (format.encoding, format.bom), "{name}");
    }
    assert_eq!(String::from_utf16_lossy(&decode("Zażółć\n😀".as_bytes(), 1252).units), "Zażółć\r\n😀");
    assert_eq!(String::from_utf16_lossy(&decode(b"caf\xE9 \x80", 1252).units), "café €");
    assert_eq!(String::from_utf16_lossy(&decode(&utf16("żółw", false, true), 1252).units), "żółw");
    // Polish letters in code page 1250.
    assert_eq!(String::from_utf16_lossy(&decode(b"\xBF\xF3\xB3w", 1250).units), "żółw");
}

#[test]
fn a_file_saved_unchanged_is_the_same_bytes() {
    for (name, bytes, _) in samples() {
        let loaded = decode(&bytes, 1252);
        assert!(!loaded.mixed, "{name}");
        // In the text every line ends with CR LF, whatever the file has.
        assert!(loaded.units.iter().enumerate().all(|(i, &u)| u != 0x0A || loaded.units[i - 1] == 0x0D), "{name}");
        assert_eq!(encode(&loaded.units, loaded.format, 1252), bytes, "{name}");
    }
}

#[test]
fn every_encoding_and_line_ending_can_be_written() {
    let text = units("żółw\r\n😀\r\n");
    let write = |encoding, bom, eol| encode(&text, Format { encoding, bom, eol }, 1250);
    assert_eq!(write(Encoding::Utf8, false, Eol::CrLf), "żółw\r\n😀\r\n".as_bytes());
    assert_eq!(write(Encoding::Utf8, true, Eol::Lf), [&[0xEF, 0xBB, 0xBF][..], "żółw\n😀\n".as_bytes()].concat());
    assert_eq!(write(Encoding::Utf16Le, true, Eol::Cr), utf16("żółw\r😀\r", true, true));
    assert_eq!(write(Encoding::Utf16Be, true, Eol::CrLf), utf16("żółw\r\n😀\r\n", false, true));
    assert_eq!(write(Encoding::Utf16Le, false, Eol::Lf), utf16("żółw\n😀\n", true, false));
    // The code page has the letters, not the emoji (two units: two marks).
    assert_eq!(write(Encoding::Ansi, false, Eol::CrLf), b"\xBF\xF3\xB3w\r\n??\r\n");
    assert!(!text::fits(&text, Encoding::Ansi, 1250));
    assert!(text::fits(&units("żółw"), Encoding::Ansi, 1250));
    assert!(!text::fits(&units("żółw"), Encoding::Ansi, 1252));
    assert!(text::fits(&text, Encoding::Utf8, 1252));
    // Each written form reads back as the same text in the same form.
    for (encoding, bom) in [(Encoding::Utf8, false), (Encoding::Utf8, true), (Encoding::Utf16Le, true), (Encoding::Utf16Be, true)] {
        for eol in [Eol::CrLf, Eol::Lf, Eol::Cr] {
            let loaded = decode(&write(encoding, bom, eol), 1250);
            assert_eq!((loaded.units.as_slice(), loaded.format), (text.as_slice(), Format { encoding, bom, eol }));
        }
    }
}

#[test]
fn mixed_line_endings_become_the_one_used_most() {
    let loaded = decode(b"a\nb\nc\r\nd\re", 1252);
    assert!(loaded.mixed);
    assert_eq!(loaded.format.eol, Eol::Lf);
    assert_eq!(String::from_utf16_lossy(&loaded.units), "a\r\nb\r\nc\r\nd\r\ne");
    assert_eq!(encode(&loaded.units, loaded.format, 1252), b"a\nb\nc\nd\ne");
    assert_eq!(decode(b"a\r\nb\r\nc\n", 1252).format.eol, Eol::CrLf);
    assert_eq!(decode(b"a\rb\rc\n", 1252).format.eol, Eol::Cr);
    assert_eq!(Eol::CrLf.label(), "Windows (CRLF)");
    assert_eq!(Eol::Lf.label(), "Unix (LF)");
    assert_eq!(Eol::Cr.label(), "Classic Mac (CR)");
    let labels: Vec<&str> = samples().iter().map(|(_, _, f)| f.encoding_label()).collect();
    assert!(["UTF-8", "UTF-8 with BOM", "UTF-16 LE", "UTF-16 BE", "ANSI"].iter().all(|label| labels.contains(label)));
}

#[test]
fn lines_and_columns_count_from_one() {
    let text = units("one\r\n😀two\r\n\r\nlast");
    assert_eq!(line_column(&text, 0), (1, 1));
    assert_eq!(line_column(&text, 3), (1, 4));
    assert_eq!(line_column(&text, 5), (2, 1));
    // (The emoji is two units and one column.)
    assert_eq!(line_column(&text, 7), (2, 2));
    assert_eq!(line_column(&text, 12), (3, 1));
    assert_eq!(line_column(&text, text.len()), (4, 5));
    assert_eq!(line_column(&text, 999), (4, 5));
    assert_eq!(line_count(&text), 4);
    assert_eq!(line_count(&[]), 1);
    assert_eq!(line_start(&text, 1), Some(0));
    assert_eq!(line_start(&text, 2), Some(5));
    assert_eq!(line_start(&text, 3), Some(12));
    assert_eq!(line_start(&text, 4), Some(14));
    assert_eq!(line_start(&text, 5), None);
    assert_eq!(line_start(&text, 0), None);
    assert_eq!(time_date(2026, 12, 26, 14, 5), "14:05 2026-12-26");
    assert_eq!(time_date(2027, 1, 2, 0, 0), "00:00 2027-01-02");
}

// ── Find and Replace ─────────────────────────────────────────────────────

fn query(text: &str, match_case: bool, wrap: bool) -> Query {
    Query { text: units(text), match_case, wrap }
}

#[test]
fn find_goes_forward_backward_and_round() {
    let text = units("Żaba, żaba i ŻABA; aba");
    let all = query("żaba", false, false);
    assert_eq!(find(&text, (0, 0), &all, false), Some((0, 4)));
    assert_eq!(find(&text, (0, 4), &all, false), Some((6, 10)));
    assert_eq!(find(&text, (6, 10), &all, false), Some((13, 17)));
    assert_eq!(find(&text, (13, 17), &all, false), None);
    assert_eq!(find(&text, (13, 17), &query("żaba", false, true), false), Some((0, 4)), "round the end");
    // Backward: the one before the selection.
    assert_eq!(find(&text, (13, 17), &all, true), Some((6, 10)));
    assert_eq!(find(&text, (0, 4), &all, true), None);
    assert_eq!(find(&text, (0, 4), &query("żaba", false, true), true), Some((13, 17)), "round the start");
    // The case matters when asked.
    assert_eq!(find(&text, (0, 0), &query("żaba", true, false), false), Some((6, 10)));
    assert_eq!(find(&text, (0, 0), &query("ŻABA", true, false), false), Some((13, 17)));
    assert_eq!(find(&text, (0, 0), &query("aba", true, false), false), Some((1, 4)));
    assert_eq!(find(&text, (0, 0), &query("nothing", false, true), false), None);
    assert_eq!(find(&text, (0, 0), &query("", false, true), false), None);
    // A selection given backwards (the caret before its start) is the same.
    assert_eq!(find(&text, (4, 0), &all, false), Some((6, 10)));
    // Across a line break.
    assert_eq!(find(&units("a\r\nb"), (0, 0), &query("a\r\nb", true, false), false), Some((0, 4)));
    assert!(selected_is_match(&text, (6, 10), &all));
    assert!(selected_is_match(&text, (10, 6), &all));
    assert!(!selected_is_match(&text, (6, 9), &all));
    assert!(!selected_is_match(&text, (0, 4), &query("żaba", true, false)));
}

#[test]
fn replace_all_replaces_each_occurrence_once() {
    let (text, count) = replace_every(&units("aaa bab AB"), &query("a", false, false), &units("aa"));
    assert_eq!((String::from_utf16_lossy(&text).as_str(), count), ("aaaaaa baab aaB", 5));
    let (text, count) = replace_every(&units("aaaa"), &query("aa", true, false), &units("a"));
    assert_eq!((String::from_utf16_lossy(&text).as_str(), count), ("aa", 2), "none overlapping");
    let (text, count) = replace_every(&units("one\r\ntwo\r\n"), &query("\r\n", true, false), &units(" "));
    assert_eq!((String::from_utf16_lossy(&text).as_str(), count), ("one two ", 2));
    let (text, count) = replace_every(&units("abc"), &query("x", true, false), &units("y"));
    assert_eq!((String::from_utf16_lossy(&text).as_str(), count), ("abc", 0));
    assert_eq!(replace_every(&units("abc"), &query("", true, false), &units("y")).1, 0);
    assert_eq!(String::from_utf16_lossy(&replace_every(&units("a-b-c"), &query("-", true, false), &[]).0), "abc");
}

// ── Undo and redo ────────────────────────────────────────────────────────

#[test]
fn a_change_is_what_differs_between_two_texts() {
    let change = |old: &str, new: &str| diff(&units(old), &units(new)).map(|c| (c.at, String::from_utf16_lossy(&c.removed), String::from_utf16_lossy(&c.inserted)));
    assert_eq!(change("abc", "abc"), None);
    assert_eq!(change("", ""), None);
    assert_eq!(change("abc", "abXc"), Some((2, String::new(), "X".into())));
    assert_eq!(change("abc", "ac"), Some((1, "b".into(), String::new())));
    assert_eq!(change("hello world", "hello there"), Some((6, "world".into(), "there".into())));
    assert_eq!(change("", "new"), Some((0, String::new(), "new".into())));
    assert_eq!(change("aaa", "aaaa"), Some((3, String::new(), "a".into())));
    assert_eq!(change("aaaa", "aa"), Some((2, "aa".into(), String::new())));
}

/// Type `text` after `have`, a character a change, as the Edit control
/// tells of it.
fn typed(history: &mut History, have: &mut Vec<u16>, text: &str) {
    for unit in text.encode_utf16() {
        // (Enter is one change: CR LF.)
        let inserted = if unit == 0x0A { vec![0x0D, 0x0A] } else { vec![unit] };
        history.record(Change { at: have.len(), removed: Vec::new(), inserted: inserted.clone() });
        have.extend(inserted);
    }
}

fn undone(history: &mut History, have: &mut Vec<u16>) -> Option<String> {
    let change = history.undo()?;
    history::apply(have, &change);
    Some(String::from_utf16_lossy(have))
}

fn redone(history: &mut History, have: &mut Vec<u16>) -> Option<String> {
    let change = history.redo()?;
    history::apply(have, &change);
    Some(String::from_utf16_lossy(have))
}

#[test]
fn undo_takes_back_a_word_and_redo_makes_it_again() {
    let (mut history, mut have) = (History::new(), Vec::new());
    assert!(history.at_saved() && !history.can_undo() && !history.can_redo());
    typed(&mut history, &mut have, "one two  three\nfour");
    assert!(!history.at_saved() && history.can_undo());
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("one two  three\r\n"));
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("one two  three"), "the line break is a step");
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("one two  "));
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("one "));
    assert!(history.can_redo());
    assert_eq!(redone(&mut history, &mut have).as_deref(), Some("one two  "));
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("one "));
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some(""));
    assert_eq!(undone(&mut history, &mut have), None);
    assert!(history.at_saved(), "all undone: as it was opened");
    assert_eq!(redone(&mut history, &mut have).as_deref(), Some("one "));
    // Typing after an undo: what was undone cannot be redone.
    typed(&mut history, &mut have, "x");
    assert!(!history.can_redo());
    assert_eq!(redone(&mut history, &mut have), None);
    assert_eq!(String::from_utf16_lossy(&have), "one x");
}

#[test]
fn deleting_one_after_another_is_one_step() {
    let (mut history, mut have) = (History::new(), units("abcdef"));
    // Backspace from the end, three times.
    for at in [5, 4, 3] {
        let change = Change { at, removed: vec![have[at]], inserted: Vec::new() };
        history::apply(&mut have, &change);
        history.record(change);
    }
    assert_eq!(String::from_utf16_lossy(&have), "abc");
    // Delete at the start, twice: another step (it is elsewhere).
    for _ in 0..2 {
        let change = Change { at: 0, removed: vec![have[0]], inserted: Vec::new() };
        history::apply(&mut have, &change);
        history.record(change);
    }
    assert_eq!(String::from_utf16_lossy(&have), "c");
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("abc"));
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("abcdef"));
    assert_eq!(undone(&mut history, &mut have), None);
}

#[test]
fn the_history_knows_when_the_text_is_as_saved() {
    let (mut history, mut have) = (History::new(), Vec::new());
    typed(&mut history, &mut have, "ab");
    history.mark_saved();
    assert!(history.at_saved());
    // Typing on after a save is a step of its own: undoing it is the
    // saved text again.
    typed(&mut history, &mut have, "cd");
    assert!(!history.at_saved());
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some("ab"));
    assert!(history.at_saved());
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some(""));
    assert!(!history.at_saved(), "before the saved text");
    // Another text typed from there: the saved one cannot be reached.
    typed(&mut history, &mut have, "zz");
    assert_eq!(undone(&mut history, &mut have).as_deref(), Some(""));
    assert!(!history.at_saved());
    assert_eq!(redone(&mut history, &mut have).as_deref(), Some("zz"));
    assert!(!history.at_saved());
}

// ── The command line, the title, the keys, the layout ────────────────────

#[test]
fn the_command_line_names_one_file() {
    assert_eq!(parse(""), Command::Edit(None));
    assert_eq!(parse("   "), Command::Edit(None));
    assert_eq!(parse("C:\\a.txt"), Command::Edit(Some("C:\\a.txt".into())));
    assert_eq!(parse("\"C:\\My Documents\\a b.txt\""), Command::Edit(Some("C:\\My Documents\\a b.txt".into())));
    assert_eq!(parse("C:\\My Documents\\a b.txt"), Command::Edit(Some("C:\\My Documents\\a b.txt".into())), "unquoted, with spaces");
    assert_eq!(parse("/A C:\\a.txt"), Command::Edit(Some("C:\\a.txt".into())));
    assert_eq!(parse("/w \"a.txt\""), Command::Edit(Some("a.txt".into())));
    assert_eq!(parse("/p C:\\a.txt"), Command::Print("C:\\a.txt".into()));
    assert_eq!(parse("/P \"C:\\a b.txt\""), Command::Print("C:\\a b.txt".into()));
    assert_eq!(parse("/pt \"C:\\a b.txt\" \"Printer\" \"drv\" \"LPT1\""), Command::Print("C:\\a b.txt".into()));
    assert_eq!(parse("readme.md"), Command::Edit(Some("readme.md".into())));
    // After the program's own name, however it was written.
    assert_eq!(arguments("notepad C:\\a.txt"), "C:\\a.txt");
    assert_eq!(arguments("\"C:\\WINDOWS\\NOTEPAD.EXE\" \"C:\\a b.txt\""), "\"C:\\a b.txt\"");
    assert_eq!(arguments("C:\\Windows\\System32\\notepad.exe /p x.txt"), "/p x.txt");
    assert_eq!(arguments("notepad.exe"), "");
    assert_eq!(arguments("\"C:\\WINDOWS\\NOTEPAD.EXE\""), "");
    assert_eq!(title(None, false), "Untitled - Notepad");
    assert_eq!(title(None, true), "*Untitled - Notepad");
    assert_eq!(title(Some("C:\\Docs\\Zażółć.txt"), false), "Zażółć.txt - Notepad");
    assert_eq!(title(Some("C:\\Docs\\a.txt"), true), "*a.txt - Notepad");
}

#[test]
fn the_keys_people_expect_are_the_commands() {
    let key = |key: char, control: bool, shift: bool| shortcut(key as u32, control, shift);
    for (letter, command) in [('N', id::NEW), ('O', id::OPEN), ('S', id::SAVE), ('F', id::FIND), ('H', id::REPLACE), ('G', id::GO_TO), ('A', id::SELECT_ALL), ('Z', id::UNDO), ('Y', id::REDO), ('P', id::PRINT)] {
        assert_eq!(key(letter, true, false), Some(Key::Command(command)), "Ctrl+{letter}");
        assert_eq!(key(letter, false, false), None, "{letter} alone types");
    }
    assert_eq!(key('S', true, true), Some(Key::Command(id::SAVE_AS)));
    assert_eq!(key('Z', true, true), Some(Key::Command(id::REDO)));
    assert_eq!(shortcut(0x72, false, false), Some(Key::Command(id::FIND_NEXT)), "F3");
    assert_eq!(shortcut(0x72, false, true), Some(Key::Command(id::FIND_PREVIOUS)), "Shift+F3");
    assert_eq!(shortcut(0x74, false, false), Some(Key::Command(id::TIME_DATE)), "F5");
    assert_eq!(shortcut(0xBB, true, false), Some(Key::Command(id::LARGER)));
    assert_eq!(shortcut(0xBD, true, false), Some(Key::Command(id::SMALLER)));
    assert_eq!(shortcut(0x30, true, false), Some(Key::Command(id::SIZE_RESET)));
    assert_eq!(shortcut(0x22, false, false), Some(Key::Page(true, false)));
    assert_eq!(shortcut(0x21, false, true), Some(Key::Page(false, true)));
    // The Edit control's own: Ctrl+C, X, V, the arrows.
    for own in [0x43, 0x58, 0x56, 0x25, 0x27, 0x2E] {
        assert_eq!(shortcut(own, true, false), None);
    }
    // Every command of the menu that names a key has it once.
    let ids: Vec<u32> = MENUS.iter().flat_map(|(_, items)| items.iter().map(|(id, _)| *id)).filter(|&id| id != 0).collect();
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "no command twice");
}

#[test]
fn the_window_is_the_text_over_the_status_row() {
    let (edit, row) = layout(800, 600, true);
    assert_eq!(edit, (0, 0, 800, 600 - STATUS_HEIGHT));
    assert_eq!(row, Some((0, 600 - STATUS_HEIGHT, 800, STATUS_HEIGHT)));
    assert_eq!(layout(800, 600, false), ((0, 0, 800, 600), None));
    // Too small for both: nothing is negative.
    let (edit, row) = layout(10, 5, true);
    assert_eq!((edit, row), ((0, 0, 10, 0), Some((0, 0, 10, 5))));
    assert_eq!(layout(-3, -3, true).0, (0, 0, 0, 0));
    // The cells follow each other without overlapping, inside the row.
    for width in [200, 640, 1920] {
        let cells = status_cells(width);
        assert!(cells.windows(2).all(|pair| pair[0].1 <= pair[1].0), "{cells:?}");
        assert!(cells.iter().all(|&(left, right)| left >= 0 && right <= width.max(left)), "{cells:?}");
        assert_eq!(cells[2].1, width);
    }
    // The small dialogs: fields left, buttons right, all inside.
    for (fields, buttons) in [(1, 2), (2, 4), (1, 1)] {
        let form = form_layout(fields, buttons);
        let all: Vec<(i32, i32, i32, i32)> = form.labels.iter().chain(&form.edits).chain(&form.buttons).copied().collect();
        assert_eq!((form.labels.len(), form.edits.len(), form.buttons.len()), (fields, fields, buttons));
        for &(x, y, w, h) in &all {
            assert!(x >= 0 && y >= 0 && x + w <= form.client.0 && y + h <= form.client.1, "{fields} {buttons}: {:?} in {:?}", (x, y, w, h), form.client);
        }
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                let apart = a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1;
                assert!(apart, "{a:?} and {b:?} overlap");
            }
        }
    }
}

// ── The window ───────────────────────────────────────────────────────────

/// The answers to the questions Notepad will ask, in order.
fn answers(list: Vec<Answer>) {
    SCRIPT.with(|script| script.borrow_mut().0 = list.into());
}

/// The questions asked since the last look, and that every answer was
/// used.
fn asked() -> Vec<Ask> {
    SCRIPT.with(|script| {
        let mut script = script.borrow_mut();
        assert!(script.0.is_empty(), "answers nobody asked for: {:?}", script.0);
        core::mem::take(&mut script.1)
    })
}

/// The message boxes among `asks`: their texts.
fn boxes(asks: &[Ask]) -> Vec<String> {
    asks.iter().filter_map(|ask| if let Ask::Box { text, .. } = ask { Some(text.clone()) } else { None }).collect()
}

fn type_text(ctx: &ApiContext, memory: &mut Sparse, frame: u32, text: &str) {
    let edit = edit_of(ctx, frame);
    for unit in text.encode_utf16() {
        user::send(ctx, memory, edit, 0x0102, u32::from(unit), 0);
    }
}

fn shown(ctx: &ApiContext, frame: u32) -> String {
    String::from_utf16_lossy(&text_of(ctx, frame))
}

fn window_title(ctx: &ApiContext, frame: u32) -> String {
    with(ctx, frame, |s| s.title.clone()).unwrap()
}

/// A key pressed with Ctrl and Shift as given, as the program's loop
/// sees it.
fn press(ctx: &ApiContext, memory: &mut Sparse, frame: u32, key: u32, control: bool, shift: bool) -> bool {
    ctx.shared.borrow_mut().gui.keys[0x11] = if control { 0x80 } else { 0 };
    ctx.shared.borrow_mut().gui.keys[0x10] = if shift { 0x80 } else { 0 };
    let done = pretranslate(ctx, memory, frame, &GuestMessage { hwnd: edit_of(ctx, frame), message: 0x0100, wparam: key, lparam: 0 });
    ctx.shared.borrow_mut().gui.keys[0x11] = 0;
    ctx.shared.borrow_mut().gui.keys[0x10] = 0;
    done
}

/// A drive with `C:\Docs`, and Notepad started with `arguments`.
fn started(name: &str, files: &[(&str, &[u8])], arguments: &str) -> (ApiContext, Sparse, crate::win32::crt::TestDir, Result<u32, u32>) {
    let (ctx, mut memory, drive) = context(name);
    std::fs::create_dir_all(drive.join("Docs")).unwrap();
    for (file, bytes) in files {
        std::fs::write(drive.join("Docs").join(file), bytes).unwrap();
    }
    let frame = open(&ctx, &mut memory, arguments);
    (ctx, memory, drive, frame)
}

fn file(drive: &crate::win32::crt::TestDir, name: &str) -> Vec<u8> {
    std::fs::read(drive.join("Docs").join(name)).unwrap()
}

#[test]
fn a_file_named_on_the_command_line_is_shown_edited_and_saved() {
    let (ctx, mut memory, drive, frame) = started("np-edit", &[("a.txt", "pierwsza\nżółw\n".as_bytes())], "\"C:\\Docs\\a.txt\"");
    let frame = frame.unwrap();
    assert!(user::is_window(&ctx, frame) && is_window(&ctx, frame));
    assert_eq!(shown(&ctx, frame), "pierwsza\r\nżółw\r\n");
    assert_eq!(window_title(&ctx, frame), "a.txt - Notepad");
    assert_eq!(status(&ctx, frame), ["Ln 1, Col 1".to_string(), "Unix (LF)".into(), "UTF-8".into()]);
    assert!(!modified(&ctx, frame));
    // Typing at the caret (the start).
    type_text(&ctx, &mut memory, frame, "Zaż ");
    assert_eq!(shown(&ctx, frame), "Zaż pierwsza\r\nżółw\r\n");
    assert!(modified(&ctx, frame));
    assert_eq!(window_title(&ctx, frame), "*a.txt - Notepad");
    assert_eq!(status(&ctx, frame)[0], "Ln 1, Col 5");
    assert_eq!(file(&drive, "a.txt"), "pierwsza\nżółw\n".as_bytes(), "not saved yet");
    // Ctrl+S: the file's own line ending and encoding.
    assert!(press(&ctx, &mut memory, frame, 'S' as u32, true, false));
    assert_eq!(file(&drive, "a.txt"), "Zaż pierwsza\nżółw\n".as_bytes());
    assert!(!modified(&ctx, frame));
    assert_eq!(window_title(&ctx, frame), "a.txt - Notepad");
    // Closing asks nothing and the window is gone.
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    assert!(!user::is_window(&ctx, frame) && !is_window(&ctx, frame));
    assert_eq!(asked(), []);
}

#[test]
fn each_encoding_opens_and_saves_back_byte_for_byte() {
    for (name, bytes, format) in samples() {
        let (ctx, mut memory, drive, frame) = started("np-bytes", &[("f.txt", &bytes)], "C:\\Docs\\f.txt");
        let frame = frame.unwrap();
        assert_eq!(status(&ctx, frame)[1..], [format.eol.label().to_string(), format.encoding_label().to_string()], "{name}");
        // A change and its undo: the text is as the file again.
        type_text(&ctx, &mut memory, frame, "x");
        command(&ctx, &mut memory, frame, id::UNDO);
        assert!(!modified(&ctx, frame), "{name}");
        std::fs::write(drive.join("Docs/f.txt"), b"overwritten").unwrap();
        command(&ctx, &mut memory, frame, id::SAVE);
        assert_eq!(file(&drive, "f.txt"), bytes, "{name}");
        assert_eq!(asked(), [], "{name}");
    }
}

#[test]
fn a_file_that_is_not_there_can_be_made_or_not() {
    // Yes: the file is made, empty, and is the text's file.
    let (ctx, mut memory, drive) = context("np-missing");
    std::fs::create_dir_all(drive.join("Docs")).unwrap();
    answers(vec![Answer::Button(IDYES)]);
    let frame = open(&ctx, &mut memory, "C:\\Docs\\new.txt").unwrap();
    assert_eq!(boxes(&asked()), ["Cannot find C:\\Docs\\new.txt.\n\nDo you want to create it?"]);
    assert_eq!(file(&drive, "new.txt"), b"");
    assert_eq!(window_title(&ctx, frame), "new.txt - Notepad");
    // No: an untitled text.
    answers(vec![Answer::Button(IDNO)]);
    let frame = open(&ctx, &mut memory, "C:\\Docs\\other.txt").unwrap();
    assert_eq!(asked().len(), 1);
    assert_eq!(window_title(&ctx, frame), "Untitled - Notepad");
    assert!(!drive.join("Docs/other.txt").exists());
    // Cancel: no window, exit code 0.
    answers(vec![Answer::Button(2)]);
    assert_eq!(open(&ctx, &mut memory, "C:\\Docs\\other.txt"), Err(0));
    assert_eq!(asked().len(), 1);
    // A name without a folder is in the current folder.
    ctx.shared.borrow_mut().current_dir = b"C:\\Docs".to_vec();
    let frame = open(&ctx, &mut memory, "new.txt").unwrap();
    assert_eq!(window_title(&ctx, frame), "new.txt - Notepad");
    assert_eq!(with(&ctx, frame, |s| s.path.clone()).unwrap().as_deref(), Some("C:\\Docs\\new.txt"));
    // A folder is no file to show: asked as for one that is not there.
    std::fs::create_dir_all(drive.join("Docs/folder")).unwrap();
    answers(vec![Answer::Button(IDNO)]);
    assert!(open(&ctx, &mut memory, "C:\\Docs\\folder").is_ok());
    assert_eq!(asked().len(), 1);
}

#[test]
fn printing_says_it_is_not_there_and_ends_with_code_one() {
    let (ctx, mut memory, _drive) = context("np-print");
    answers(vec![Answer::Button(1)]);
    assert_eq!(open(&ctx, &mut memory, "/p C:\\Docs\\a.txt"), Err(1));
    assert_eq!(boxes(&asked()), ["Printing is not available in OTW yet, so a.txt was not printed."]);
    // No window is left behind.
    assert!(states().keys().all(|(pid, _)| *pid != ctx.shared.borrow().pid));
    // From the menu: a message, the window stays.
    let frame = open(&ctx, &mut memory, "").unwrap();
    answers(vec![Answer::Button(1)]);
    assert!(press(&ctx, &mut memory, frame, 'P' as u32, true, false));
    assert_eq!(boxes(&asked()), ["Printing is not available in OTW yet."]);
    assert!(user::is_window(&ctx, frame));
}

#[test]
fn closing_with_changes_asks_and_each_answer_does_its_thing() {
    let question = "Do you want to save the changes to a.txt?";
    // Cancel: the window stays, nothing saved.
    let (ctx, mut memory, drive, frame) = started("np-close", &[("a.txt", b"old")], "C:\\Docs\\a.txt");
    let frame = frame.unwrap();
    type_text(&ctx, &mut memory, frame, "new ");
    answers(vec![Answer::Button(2)]);
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    assert_eq!(boxes(&asked()), [question]);
    assert!(user::is_window(&ctx, frame) && modified(&ctx, frame));
    assert_eq!(file(&drive, "a.txt"), b"old");
    // No: the window goes, nothing saved.
    answers(vec![Answer::Button(IDNO)]);
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    assert_eq!(boxes(&asked()), [question]);
    assert!(!user::is_window(&ctx, frame));
    assert_eq!(file(&drive, "a.txt"), b"old");
    // Yes: saved, then the window goes.
    let frame = open(&ctx, &mut memory, "C:\\Docs\\a.txt").unwrap();
    type_text(&ctx, &mut memory, frame, "new ");
    answers(vec![Answer::Button(IDYES)]);
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    assert_eq!(boxes(&asked()), [question]);
    assert!(!user::is_window(&ctx, frame));
    assert_eq!(file(&drive, "a.txt"), b"new old");
    // An untitled text, Yes: Save As asks where; cancelled there, the
    // window stays; given a name, it is saved and the window goes.
    let frame = open(&ctx, &mut memory, "").unwrap();
    type_text(&ctx, &mut memory, frame, "note");
    answers(vec![Answer::Button(IDYES), Answer::File(None)]);
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    let asks = asked();
    assert_eq!(boxes(&asks), ["Do you want to save the changes to Untitled?"]);
    assert!(matches!(&asks[1], Ask::Save { name, .. } if name == "Untitled.txt"));
    assert!(user::is_window(&ctx, frame));
    answers(vec![Answer::Button(IDYES), Answer::File(Some(("C:\\Docs\\note.txt".into(), 1)))]);
    user::send(&ctx, &mut memory, frame, WM_CLOSE, 0, 0);
    asked();
    assert!(!user::is_window(&ctx, frame));
    assert_eq!(file(&drive, "note.txt"), b"note");
    // Windows shutting down asks the same (WM_QUERYENDSESSION).
    let frame = open(&ctx, &mut memory, "C:\\Docs\\a.txt").unwrap();
    assert_eq!(user::send(&ctx, &mut memory, frame, WM_QUERYENDSESSION, 0, 0), 1, "no changes: go on");
    type_text(&ctx, &mut memory, frame, "x");
    answers(vec![Answer::Button(2)]);
    assert_eq!(user::send(&ctx, &mut memory, frame, WM_QUERYENDSESSION, 0, 0), 0);
    answers(vec![Answer::Button(IDNO)]);
    assert_eq!(user::send(&ctx, &mut memory, frame, WM_QUERYENDSESSION, 0, 0), 1);
    asked();
}

#[test]
fn new_and_open_ask_about_changes_first() {
    let (ctx, mut memory, drive, frame) = started("np-open", &[("a.txt", b"aaa"), ("b.txt", b"\xFF\xFEb\0")], "C:\\Docs\\a.txt");
    let frame = frame.unwrap();
    // Ctrl+O with no changes: the dialog, then the other file.
    answers(vec![Answer::File(Some(("C:\\Docs\\b.txt".into(), 1)))]);
    assert!(press(&ctx, &mut memory, frame, 'O' as u32, true, false));
    assert!(matches!(asked().as_slice(), [Ask::Open { .. }]));
    assert_eq!((shown(&ctx, frame).as_str(), window_title(&ctx, frame).as_str()), ("b", "b.txt - Notepad"));
    assert_eq!(status(&ctx, frame)[2], "UTF-16 LE");
    // With changes: Cancel keeps the text; No drops it.
    type_text(&ctx, &mut memory, frame, "x");
    answers(vec![Answer::Button(2)]);
    command(&ctx, &mut memory, frame, id::OPEN);
    assert_eq!(asked().len(), 1, "no Open dialog after Cancel");
    assert_eq!(shown(&ctx, frame), "xb");
    answers(vec![Answer::Button(IDNO), Answer::File(None)]);
    command(&ctx, &mut memory, frame, id::OPEN);
    assert_eq!(asked().len(), 2);
    assert_eq!(shown(&ctx, frame), "xb", "the Open dialog was cancelled: the text stays");
    // Ctrl+N: Yes saves to the file, then an empty untitled text in the
    // usual form.
    answers(vec![Answer::Button(IDYES)]);
    assert!(press(&ctx, &mut memory, frame, 'N' as u32, true, false));
    asked();
    assert_eq!(file(&drive, "b.txt"), b"\xFF\xFEx\0b\0");
    assert_eq!((shown(&ctx, frame).as_str(), window_title(&ctx, frame).as_str()), ("", "Untitled - Notepad"));
    assert_eq!(status(&ctx, frame), ["Ln 1, Col 1".to_string(), "Windows (CRLF)".into(), "UTF-8".into()]);
    assert!(!modified(&ctx, frame));
    // What a file dropped on the window does: the same question, then it
    // is shown.
    type_text(&ctx, &mut memory, frame, "y");
    answers(vec![Answer::Button(IDNO)]);
    assert!(may_discard(&ctx, &mut memory, frame) && load(&ctx, &mut memory, frame, "C:\\Docs\\a.txt"));
    asked();
    assert_eq!(shown(&ctx, frame), "aaa");
    // A file that cannot be read: a message, the text stays.
    answers(vec![Answer::Button(1)]);
    assert!(!load(&ctx, &mut memory, frame, "C:\\Docs\\gone.txt"));
    assert!(boxes(&asked())[0].starts_with("Cannot open C:\\Docs\\gone.txt."));
    assert_eq!(shown(&ctx, frame), "aaa");
}

#[test]
fn save_as_and_the_encoding_menu_choose_the_form() {
    let (ctx, mut memory, drive, frame) = started("np-saveas", &[("a.txt", "żółw\r\n".as_bytes())], "C:\\Docs\\a.txt");
    let frame = frame.unwrap();
    // Save As, "encoding as it is": the same bytes under the new name,
    // which is the text's file from then on.
    answers(vec![Answer::File(Some(("C:\\Docs\\copy.txt".into(), 1)))]);
    assert!(press(&ctx, &mut memory, frame, 'S' as u32, true, true));
    assert!(matches!(asked().as_slice(), [Ask::Save { name, filter }] if name == "C:\\Docs\\a.txt" && filter.len() == SAVE_TYPES.len() + 1));
    assert_eq!(file(&drive, "copy.txt"), "żółw\r\n".as_bytes());
    assert_eq!(window_title(&ctx, frame), "copy.txt - Notepad");
    // Each file type of Save As writes its encoding.
    for (kind, bytes) in [
        (2, "żółw\r\n".as_bytes().to_vec()),
        (3, [&[0xEF, 0xBB, 0xBF][..], "żółw\r\n".as_bytes()].concat()),
        (4, utf16("żółw\r\n", true, true)),
        (5, utf16("żółw\r\n", false, true)),
        (7, utf16("żółw\r\n", false, true)),
    ] {
        answers(vec![Answer::File(Some((format!("C:\\Docs\\t{kind}.txt"), kind)))]);
        command(&ctx, &mut memory, frame, id::SAVE_AS);
        asked();
        assert_eq!(file(&drive, &format!("t{kind}.txt")), bytes, "type {kind}");
    }
    assert_eq!(status(&ctx, frame)[2], "UTF-16 BE");
    // ANSI cannot hold ż: asked; Yes saves UTF-8 instead, No with
    // question marks, Cancel not at all.
    answers(vec![Answer::File(Some(("C:\\Docs\\ansi.txt".into(), 6))), Answer::Button(2)]);
    command(&ctx, &mut memory, frame, id::SAVE_AS);
    assert!(boxes(&asked())[0].contains("ANSI encoding cannot hold"));
    assert!(!drive.join("Docs/ansi.txt").exists());
    answers(vec![Answer::File(Some(("C:\\Docs\\ansi.txt".into(), 6))), Answer::Button(IDNO)]);
    command(&ctx, &mut memory, frame, id::SAVE_AS);
    asked();
    assert_eq!(file(&drive, "ansi.txt"), b"?\xF3?w\r\n");
    answers(vec![Answer::File(Some(("C:\\Docs\\ansi.txt".into(), 6))), Answer::Button(IDYES)]);
    command(&ctx, &mut memory, frame, id::SAVE_AS);
    asked();
    assert_eq!(file(&drive, "ansi.txt"), "żółw\r\n".as_bytes());
    assert_eq!(status(&ctx, frame)[2], "UTF-8");
    // The Encoding menu: the form changes, which is a change to save.
    assert!(!modified(&ctx, frame));
    command(&ctx, &mut memory, frame, id::EOL_LF);
    assert!(modified(&ctx, frame));
    assert_eq!(window_title(&ctx, frame), "*ansi.txt - Notepad");
    command(&ctx, &mut memory, frame, id::UTF16_LE);
    assert_eq!(status(&ctx, frame)[1..], ["Unix (LF)".to_string(), "UTF-16 LE".into()]);
    command(&ctx, &mut memory, frame, id::SAVE);
    assert_eq!(file(&drive, "ansi.txt"), utf16("żółw\n", true, true));
    assert!(!modified(&ctx, frame));
    // Choosing the form it already has changes nothing.
    command(&ctx, &mut memory, frame, id::UTF16_LE);
    command(&ctx, &mut memory, frame, id::EOL_LF);
    assert!(!modified(&ctx, frame));
    command(&ctx, &mut memory, frame, id::EOL_CR);
    command(&ctx, &mut memory, frame, id::UTF8_BOM);
    command(&ctx, &mut memory, frame, id::SAVE);
    assert_eq!(file(&drive, "ansi.txt"), [&[0xEF, 0xBB, 0xBF][..], "żółw\r".as_bytes()].concat());
    // A folder that is not there: a message, still not saved.
    type_text(&ctx, &mut memory, frame, "x");
    answers(vec![Answer::File(Some(("C:\\Nowhere\\x.txt".into(), 1))), Answer::Button(1)]);
    command(&ctx, &mut memory, frame, id::SAVE_AS);
    assert!(boxes(&asked())[0].starts_with("Cannot save C:\\Nowhere\\x.txt."));
    assert!(modified(&ctx, frame));
}

#[test]
fn undo_redo_and_the_commands_of_the_edit_menu() {
    let (ctx, mut memory, _drive, frame) = started("np-undo", &[], "");
    let frame = frame.unwrap();
    type_text(&ctx, &mut memory, frame, "one two\rthree");
    assert_eq!(shown(&ctx, frame), "one two\r\nthree");
    assert_eq!(status(&ctx, frame)[0], "Ln 2, Col 6");
    assert!(press(&ctx, &mut memory, frame, 'Z' as u32, true, false));
    assert_eq!(shown(&ctx, frame), "one two\r\n");
    command(&ctx, &mut memory, frame, id::UNDO);
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "one ");
    assert_eq!(selection(&ctx, frame), (4, 4), "the caret is where the change was");
    assert!(press(&ctx, &mut memory, frame, 'Y' as u32, true, false));
    assert_eq!(shown(&ctx, frame), "one two");
    assert!(press(&ctx, &mut memory, frame, 'Z' as u32, true, true), "Ctrl+Shift+Z redoes too");
    assert_eq!(shown(&ctx, frame), "one two\r\n");
    command(&ctx, &mut memory, frame, id::REDO);
    command(&ctx, &mut memory, frame, id::REDO);
    assert_eq!(shown(&ctx, frame), "one two\r\nthree");
    // Select All, then typing replaces everything: one step.
    assert!(press(&ctx, &mut memory, frame, 'A' as u32, true, false));
    assert_eq!(selection(&ctx, frame), (0, 14));
    type_text(&ctx, &mut memory, frame, "X");
    assert_eq!(shown(&ctx, frame), "X");
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "one two\r\nthree");
    // Delete removes the selection.
    select(&ctx, &mut memory, frame, 0, 4);
    command(&ctx, &mut memory, frame, id::DELETE);
    assert_eq!(shown(&ctx, frame), "two\r\nthree");
    // The time and date go where the selection is (the clock's time is
    // the caller's to give).
    select(&ctx, &mut memory, frame, 0, 3);
    insert(&ctx, &mut memory, frame, &time_date(2026, 12, 26, 14, 5));
    assert_eq!(shown(&ctx, frame), "14:05 2026-12-26\r\nthree");
    assert_eq!(selection(&ctx, frame), (16, 16));
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "two\r\nthree");
    // All undone: nothing to save.
    command(&ctx, &mut memory, frame, id::UNDO);
    for _ in 0..8 {
        command(&ctx, &mut memory, frame, id::UNDO);
    }
    assert_eq!(shown(&ctx, frame), "");
    assert!(!modified(&ctx, frame));
    assert_eq!(window_title(&ctx, frame), "Untitled - Notepad");
    assert_eq!(asked(), []);
}

#[test]
fn find_replace_and_go_to_line() {
    let (ctx, mut memory, _drive, frame) = started("np-find", &[("a.txt", b"Alpha beta\r\nalpha Beta\r\nALPHA\r\n")], "C:\\Docs\\a.txt");
    let frame = frame.unwrap();
    let find_form = |what: &str| Answer::Form(Some((1, vec![what.to_string()])));
    // Ctrl+F: the dialog, then the first occurrence selected.
    answers(vec![find_form("alpha")]);
    assert!(press(&ctx, &mut memory, frame, 'F' as u32, true, false));
    assert!(matches!(asked().as_slice(), [Ask::Form { caption, fields, .. }] if caption == "Find" && fields[0].1.is_empty()));
    assert_eq!(selection(&ctx, frame), (0, 5));
    // F3 and Shift+F3 go on without asking, round the ends.
    assert!(press(&ctx, &mut memory, frame, 0x72, false, false));
    assert_eq!(selection(&ctx, frame), (12, 17));
    assert_eq!(status(&ctx, frame)[0], "Ln 2, Col 6");
    assert!(press(&ctx, &mut memory, frame, 0x72, false, false));
    assert!(press(&ctx, &mut memory, frame, 0x72, false, false));
    assert_eq!(selection(&ctx, frame), (0, 5), "round the end");
    assert!(press(&ctx, &mut memory, frame, 0x72, false, true));
    assert_eq!(selection(&ctx, frame), (24, 29), "backward, round the start");
    // The dialog opens with the selection as what to find.
    answers(vec![Answer::Form(None)]);
    command(&ctx, &mut memory, frame, id::FIND);
    assert!(matches!(asked().as_slice(), [Ask::Form { fields, .. }] if fields[0].1 == "ALPHA"));
    // Match Case, Wrap Around off: nothing after the last one, a message.
    command(&ctx, &mut memory, frame, id::MATCH_CASE);
    command(&ctx, &mut memory, frame, id::WRAP_AROUND);
    answers(vec![find_form("alpha"), Answer::Button(1)]);
    command(&ctx, &mut memory, frame, id::FIND);
    assert_eq!(boxes(&asked()), ["Cannot find \"alpha\"."]);
    assert_eq!(selection(&ctx, frame), (24, 29), "the selection stays");
    command(&ctx, &mut memory, frame, id::FIND_PREVIOUS);
    assert_eq!(selection(&ctx, frame), (12, 17));
    command(&ctx, &mut memory, frame, id::MATCH_CASE);
    command(&ctx, &mut memory, frame, id::WRAP_AROUND);
    // Replace: Find Next, Replace (the occurrence selected, then the
    // next one found), Close.
    select(&ctx, &mut memory, frame, 0, 0);
    let replace_form = |button: u32| Answer::Form(Some((button, vec!["beta".to_string(), "gamma".to_string()])));
    answers(vec![replace_form(1), replace_form(3), Answer::Form(None)]);
    assert!(press(&ctx, &mut memory, frame, 'H' as u32, true, false));
    assert_eq!(asked().len(), 3);
    assert_eq!(shown(&ctx, frame), "Alpha gamma\r\nalpha Beta\r\nALPHA\r\n");
    assert_eq!(selection(&ctx, frame), (19, 23), "the next one is selected");
    // Replace All: every one, the count told, one step to undo.
    answers(vec![Answer::Form(Some((4, vec!["alpha".to_string(), "x".to_string()]))), Answer::Button(1)]);
    command(&ctx, &mut memory, frame, id::REPLACE);
    assert_eq!(boxes(&asked()), ["Replaced 3 occurrences."]);
    assert_eq!(shown(&ctx, frame), "x gamma\r\nx Beta\r\nx\r\n");
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "Alpha gamma\r\nalpha Beta\r\nALPHA\r\n");
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "Alpha beta\r\nalpha Beta\r\nALPHA\r\n");
    assert!(!modified(&ctx, frame));
    // Ctrl+G: the dialog offers the caret's line; the line's start.
    select(&ctx, &mut memory, frame, 14, 14);
    answers(vec![Answer::Form(Some((1, vec!["3".to_string()])))]);
    assert!(press(&ctx, &mut memory, frame, 'G' as u32, true, false));
    assert!(matches!(asked().as_slice(), [Ask::Form { caption, fields, .. }] if caption == "Go To Line" && fields[0].1 == "2"));
    assert_eq!(selection(&ctx, frame), (24, 24));
    assert_eq!(status(&ctx, frame)[0], "Ln 3, Col 1");
    // A line that is not there, and no number: messages, the caret stays.
    answers(vec![Answer::Form(Some((1, vec!["9".to_string()]))), Answer::Button(1)]);
    command(&ctx, &mut memory, frame, id::GO_TO);
    assert_eq!(boxes(&asked()), ["There is no line 9: the text has 4 lines."]);
    answers(vec![Answer::Form(Some((1, vec!["two".to_string()]))), Answer::Button(1)]);
    command(&ctx, &mut memory, frame, id::GO_TO);
    assert_eq!(boxes(&asked()), ["Type the number of a line."]);
    assert_eq!(selection(&ctx, frame), (24, 24));
}

#[test]
fn word_wrap_and_the_font_keep_the_text() {
    let (ctx, mut memory, _drive, frame) = started("np-wrap", &[], "");
    let frame = frame.unwrap();
    type_text(&ctx, &mut memory, frame, "some words to wrap");
    select(&ctx, &mut memory, frame, 5, 10);
    let before = edit_of(&ctx, frame);
    let style = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.style);
    assert_ne!(style(before) & 0x80, 0, "it scrolls sideways");
    command(&ctx, &mut memory, frame, id::WORD_WRAP);
    let after = edit_of(&ctx, frame);
    assert!(after != before && !user::is_window(&ctx, before) && user::is_window(&ctx, after));
    assert_eq!(style(after) & (0x80 | WS_HSCROLL), 0, "it wraps");
    assert_eq!(shown(&ctx, frame), "some words to wrap");
    assert_eq!(selection(&ctx, frame), (5, 10));
    // Typing, undo and the history go on in the new control.
    type_text(&ctx, &mut memory, frame, "W");
    assert_eq!(shown(&ctx, frame), "some W to wrap");
    command(&ctx, &mut memory, frame, id::UNDO);
    command(&ctx, &mut memory, frame, id::UNDO);
    assert_eq!(shown(&ctx, frame), "some words to ");
    command(&ctx, &mut memory, frame, id::WORD_WRAP);
    assert_ne!(style(edit_of(&ctx, frame)) & 0x80, 0);
    // The font: larger, smaller, the usual size, the other face.
    let size = |ctx: &ApiContext| with(ctx, frame, |s| (s.size, s.face == MONOSPACE, s.font)).unwrap();
    let (usual, _, font) = size(&ctx);
    assert!(font != 0);
    assert!(press(&ctx, &mut memory, frame, 0xBB, true, false));
    assert!(size(&ctx).0 > usual);
    for _ in 0..100 {
        command(&ctx, &mut memory, frame, id::LARGER);
    }
    assert_eq!(size(&ctx).0, 72);
    for _ in 0..100 {
        command(&ctx, &mut memory, frame, id::SMALLER);
    }
    assert_eq!(size(&ctx).0, 8);
    assert!(press(&ctx, &mut memory, frame, 0x30, true, false));
    assert_eq!(size(&ctx).0, usual);
    command(&ctx, &mut memory, frame, id::FONT_PROPORTIONAL);
    assert!(!size(&ctx).1);
    assert_eq!(ctx.shared.borrow().gui.window(edit_of(&ctx, frame)).map(|w| w.font), Some(size(&ctx).2), "the Edit control has the font");
    // Format > Font (#2466): the Font dialog comes up with the text's
    // font; what it gives is the Edit control's font, and neither of the
    // menu's two faces is ticked. Cancelled, the font stays.
    let edit_font = |ctx: &ApiContext| {
        let shared = ctx.shared.borrow();
        let handle = shared.gui.window(edit_of(ctx, frame)).map_or(0, |w| w.font);
        match shared.gdi.objects.get(&handle) {
            Some(crate::win32::gdi::GdiObject::Font(font)) => (String::from_utf8_lossy(&font.face).into_owned(), font.height, font.weight, font.italic),
            other => panic!("the Edit control's font: {other:?}"),
        }
    };
    assert_eq!(edit_font(&ctx), (PROPORTIONAL.to_string(), -usual, 400, false));
    answers(vec![Answer::Font(Some(("Georgia".into(), 24, 700, true)))]);
    command(&ctx, &mut memory, frame, id::FONT);
    assert_eq!(asked(), [Ask::Font { face: PROPORTIONAL.into(), height: usual, weight: 400, italic: false }]);
    assert_eq!(edit_font(&ctx), ("Georgia".to_string(), -24, 700, true));
    answers(vec![Answer::Font(None)]);
    command(&ctx, &mut memory, frame, id::FONT);
    assert_eq!(asked(), [Ask::Font { face: "Georgia".into(), height: 24, weight: 700, italic: true }]);
    assert_eq!(edit_font(&ctx), ("Georgia".to_string(), -24, 700, true));
    // Larger Text keeps the face; a size beyond Notepad's range is held
    // to it; the menu's Monospace Font is the plain face again.
    command(&ctx, &mut memory, frame, id::LARGER);
    assert_eq!(edit_font(&ctx), ("Georgia".to_string(), -27, 700, true));
    answers(vec![Answer::Font(Some(("Arial".into(), 400, 400, false)))]);
    command(&ctx, &mut memory, frame, id::FONT);
    asked();
    assert_eq!(edit_font(&ctx), ("Arial".to_string(), -72, 400, false));
    command(&ctx, &mut memory, frame, id::FONT_MONOSPACE);
    assert_eq!(edit_font(&ctx), (MONOSPACE.to_string(), -72, 400, false));
    command(&ctx, &mut memory, frame, id::SIZE_RESET);
    // What the dialog is asked and what it gives, as Notepad takes it.
    let request = crate::win32::apps::ui::font_request(frame, "Georgia".into(), 24, 700, true);
    assert_eq!((request.owner, request.flags, request.wide), (frame, 0x0101_0041, true));
    assert_eq!(request.font.as_ref().map(|f| (f.face.as_str(), f.height, f.weight, f.italic)), Some(("Georgia", -24, 700, 1)));
    let chosen = |face: &str| crate::win32::fontdlg::Choice { font: crate::win32::fontdlg::Font { face: face.into(), height: -21, weight: 700, italic: 255, ..Default::default() }, ..Default::default() };
    assert_eq!(crate::win32::apps::ui::font_choice(Some(chosen("Tahoma"))), Some(("Tahoma".into(), 21, 700, true)));
    assert_eq!(crate::win32::apps::ui::font_choice(Some(chosen(""))), None, "no face chosen");
    assert_eq!(crate::win32::apps::ui::font_choice(None), None);
    // The status row can be hidden: the text takes its place.
    let height = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map_or(0, |w| w.height);
    let with_row = height(edit_of(&ctx, frame));
    command(&ctx, &mut memory, frame, id::STATUS_BAR);
    assert_eq!(height(edit_of(&ctx, frame)), with_row + STATUS_HEIGHT);
    assert_eq!(shown(&ctx, frame), "some words to ");
}

#[test]
fn a_large_file_opens_whole() {
    // Ten megabytes: 200,000 lines of 50 bytes.
    let line = "The quick brown fox jumps over the lazy dog 0123\r\n";
    let bytes = line.repeat(200_000).into_bytes();
    assert_eq!(bytes.len(), 10_000_000);
    let (ctx, mut memory, drive, frame) = started("np-large", &[("big.log", &bytes)], "C:\\Docs\\big.log");
    let frame = frame.unwrap();
    assert_eq!(text_of(&ctx, frame).len(), 10_000_000);
    assert!(go_to(&ctx, &mut memory, frame, 150_000));
    assert_eq!(status(&ctx, frame)[0], "Ln 150000, Col 1");
    // It can be typed in and saved.
    type_text(&ctx, &mut memory, frame, "!");
    command(&ctx, &mut memory, frame, id::SAVE);
    let saved = file(&drive, "big.log");
    assert_eq!(saved.len(), 10_000_001);
    assert_eq!(saved[149_999 * 50], b'!');
    assert_eq!(asked(), []);
}
