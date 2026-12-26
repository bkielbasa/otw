//! Tests of the Explorer-style file dialog without the bar of places
//! (#2359): Windows' own dialogs (`testdata/filedlg2359-windows.txt`,
//! printed by `scripts/windows-oracle/filedlg2345.c` and
//! `filedlg2361.c`) replayed.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2359-windows.txt");

/// A control of Windows' dialog: a `child depth=0` line.
#[derive(Clone, Debug)]
struct Control {
    class: String,
    id: u32,
    visible: bool,
    rect: (i32, i32, i32, i32),
    style: u32,
    text: String,
}

/// One dialog of the measurement: what was asked, how it came up and,
/// where it was sized by 100 x 50, how it was then.
#[derive(Debug, Default)]
struct Round {
    name: String,
    save: bool,
    flags: u32,
    flags_ex: u32,
    short: bool,
    client: (i32, i32),
    window: (i32, i32),
    style: u32,
    least: (i32, i32),
    controls: Vec<Control>,
    sized: Vec<Control>,
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap().trim_end_matches(',')
}

fn size(text: &str) -> (i32, i32) {
    let (w, h) = text.split_once('x').unwrap();
    (w.parse().unwrap(), h.parse().unwrap())
}

fn hex(text: &str) -> u32 {
    u32::from_str_radix(text, 16).unwrap()
}

fn rounds() -> Vec<Round> {
    let mut all: Vec<Round> = Vec::new();
    let mut sized = false;
    for line in WINDOWS.lines().skip(1) {
        if let Some(rest) = line.strip_prefix("round ") {
            let (name, asked) = rest.rsplit_once(": ").unwrap();
            sized = false;
            all.push(Round { name: name.into(), save: asked.contains("GetSave"), flags: hex(word(asked, "flags ")), flags_ex: hex(word(asked, "FlagsEx ")), short: word(asked, "lStructSize ") == "136", ..Round::default() });
        } else if line.starts_with("  shown:") {
            let last = all.last_mut().unwrap();
            (last.client, last.window) = (size(word(line, "client ")), size(line.split_whitespace().nth(3).unwrap()));
            (last.style, last.least) = (hex(word(line, " style=")), size(word(line, "min track ")));
        } else if line.starts_with("  sized ") {
            sized = line.starts_with("  sized by 100 x 50");
        } else if line.starts_with("    child depth=0 ") {
            let (x, y) = word(line, " at ").split_once(',').unwrap();
            let (w, h) = size(line[line.find(" at ").unwrap()..].split_whitespace().nth(2).unwrap());
            let id: i32 = word(line, "id=").parse().unwrap();
            let control = Control {
                class: word(line, "class=").into(),
                id: id as u32,
                visible: word(line, "visible=") == "1",
                rect: (x.parse().unwrap(), y.parse().unwrap(), w, h),
                style: hex(word(line, " style=")),
                text: line.split("text=\"").nth(1).unwrap().trim_end_matches('"').into(),
            };
            let last = all.last_mut().unwrap();
            if sized { &mut last.sized } else { &mut last.controls }.push(control);
        }
    }
    all
}

/// The OPENFILENAME of a round for a program of `memory`'s kind: the
/// short one is 76 bytes for a 32-bit program, 136 for a 64-bit one.
fn asked(ctx: &ApiContext, memory: &mut Memory, round: &Round) -> Request {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, round.flags);
    let view = View::new(memory, &OPENFILENAME, OFN);
    if round.short {
        let size = if memory.ptr == 8 { 136 } else { 76 };
        view.set(memory, 0, size);
    }
    view.set(memory, 22, round.flags_ex);
    if round.flags & OFN_ENABLEHOOK != 0 {
        view.set(memory, 18, HOOK);
    }
    read_request(ctx, memory, OFN, round.save, true)
}

/// OTW's control for one of Windows': by id and class (the folder view
/// is OTW's list view; the toolbar's hidden Static shares its id).
fn ours(ctx: &ApiContext, dialog: u32, control: &Control) -> Option<(bool, (i32, i32, i32, i32), u32, String)> {
    let (id, class) = match control.class.as_str() {
        "SHELLDLL_DefView" => (view::VIEW_ID, "SysListView32"),
        class => (control.id, class),
    };
    let shared = ctx.shared.borrow();
    shared.gui.windows.iter().find(|w| w.parent == dialog && w.id == id && w.class.eq_ignore_ascii_case(class)).map(|w| (w.visible, (w.x, w.y, w.width, w.height), w.style, w.title.clone()))
}

fn assert_controls(ctx: &ApiContext, dialog: u32, controls: &[Control], what: &str) {
    for control in controls {
        let (visible, rect, style, text) = ours(ctx, dialog, control).unwrap_or_else(|| panic!("{what}: no {control:?}"));
        assert_eq!((visible, rect), (control.visible, control.rect), "{what}: {control:?}");
        // The standard controls' kind and text (the bars', the list's
        // and the grip's are `filedlg_bars`' and `filedlg_view`'s; Look
        // in and the types show the folder and the type).
        if matches!(control.class.as_str(), "ToolbarWindow32" | "SHELLDLL_DefView" | "ListBox" | "ScrollBar") || control.id == bars::TOOLBAR_ID {
            continue;
        }
        let kind = if control.class == "ComboBox" { 0x3_020F } else { 0x3_0FFF };
        assert_eq!(style & kind, control.style & kind, "{what}: the style of {control:?}");
        if !matches!(control.id, LOOK_IN_ID | TYPE_ID) {
            assert_eq!(text, control.text, "{what}: {control:?}");
        }
    }
}

/// Every dialog of the measurement, for 32- and 64-bit programs: OTW's
/// has Windows' size, its sizing border where Windows' has one (with no
/// hook also without OFN_ENABLESIZING), no bar of places, and each
/// control where Windows has it - File name an Edit (edt1) with the
/// short OPENFILENAME, cmb13 with the whole one; sized by 100 x 50 its
/// controls follow as Windows' do, and it is no smaller than it came up.
#[test]
fn the_dialog_without_the_bar_of_places_is_windows_dialog() {
    let all = rounds();
    assert_eq!(all.len(), 12, "the dialogs kept");
    assert_eq!(all.iter().filter(|r| !r.sized.is_empty()).count(), 2);
    for ptr in [4, 8] {
        for round in &all {
            let (ctx, _drive) = context();
            ctx.shared.borrow_mut().x64 = ptr == 8;
            let mut memory = Memory::new(ptr);
            let request = asked(&ctx, &mut memory, round);
            let what = format!("ptr {ptr}, {}", round.name);
            assert_eq!((request.short, request.flags_ex), (round.short, round.flags_ex), "{what}");
            assert!(request.small(), "{what}");
            let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
            assert_eq!(client(&ctx, hwnd), round.client, "{what}: the client area");
            let (x, y, w, h) = place(&ctx, hwnd);
            assert_eq!((w, h), round.window, "{what}: the window");
            let style = ctx.shared.borrow().gui.window(hwnd).unwrap().style;
            assert_eq!(style & user::WS_THICKFRAME, round.style & user::WS_THICKFRAME, "{what}: the sizing border");
            assert_controls(&ctx, hwnd, &round.controls, &what);
            let has = |id: u32, class: &str| ctx.shared.borrow().gui.windows.iter().any(|w| w.parent == hwnd && w.id == id && w.class == class);
            assert!(!has(bars::PLACES_ID, "ToolbarWindow32"), "{what}: no bar of places");
            assert_eq!(has(bars::GRIP_ID, "ScrollBar"), round.controls.iter().any(|c| c.class == "ScrollBar"), "{what}: the size grip");
            assert_eq!(has(FILE_EDIT_ID, "Edit"), round.short, "{what}: edt1");
            assert_eq!(with_state(&ctx, hwnd, |s| s.item), Some(false), "{what}: no item dialog");
            if style & user::WS_THICKFRAME != 0 {
                assert_eq!(with_state(&ctx, hwnd, |s| s.track.0), Some(round.least), "{what}: the least size");
            }
            if !round.sized.is_empty() {
                user::set_window_pos(&ctx, &mut memory, hwnd, 0, x, y, w + 100, h + 50, SWP_NOZORDER | SWP_NOACTIVATE);
                assert_controls(&ctx, hwnd, &round.sized, &format!("{what}, sized by 100 x 50"));
            }
            finish(&ctx, hwnd);
            user::destroy_window(&ctx, &mut memory, hwnd);
        }
    }
}

/// The short OPENFILENAME with no hook and no template is the item
/// dialog still (filedlg2345.c, group look), as is the whole one
/// without OFN_EX_NOPLACESBAR; a structure of another size has no
/// FlagsEx.
#[test]
fn the_short_openfilename_without_a_hook_is_the_item_dialog() {
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        let round = Round { flags: OFN_EXPLORER | OFN_HIDEREADONLY, short: true, ..Round::default() };
        let request = asked(&ctx, &mut memory, &round);
        assert!(request.short && !request.small(), "ptr {ptr}");
        let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
        assert_eq!(with_state(&ctx, hwnd, |s| s.item), Some(true), "ptr {ptr}");
        assert!(ctx.shared.borrow().gui.windows.iter().any(|w| w.parent == hwnd && w.id == bars::PLACES_ID), "ptr {ptr}: the bar of places");
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);

        // (FlagsEx is read from the whole structure alone.)
        let round = Round { flags: OFN_EXPLORER | OFN_HIDEREADONLY | OFN_ENABLEHOOK, flags_ex: OFN_EX_NOPLACESBAR, short: true, ..Round::default() };
        let request = asked(&ctx, &mut memory, &round);
        assert_eq!((request.short, request.flags_ex), (true, 0), "ptr {ptr}");
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 0, 60);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        assert_eq!((request.short, request.flags_ex, request.small()), (false, 0, false), "ptr {ptr}");
    }
}

/// The two layouts' sizes: with the bar of places 555 x 385 (382 with
/// the Read only box alone); without it 420 wide and 267 with Help,
/// 265 with the Read only box alone, and with neither 239 (the short
/// OPENFILENAME) or 267 with the list 28 higher (the whole one).
#[test]
fn the_layouts_have_windows_sizes() {
    use super::{small, wide};
    assert_eq!((wide(false, false).client, wide(true, false).client, wide(true, true).client, wide(false, true).client), ((555, 385), (555, 382), (555, 385), (555, 385)));
    for short in [false, true] {
        assert_eq!((small(true, true, short).client, small(false, true, short).client, small(true, false, short).client), ((420, 267), (420, 267), (420, 265)));
        assert_eq!(small(true, false, short).list, (6, 33, 408, 138));
    }
    assert_eq!((small(false, false, true).client, small(false, false, true).list, small(false, false, true).open), ((420, 239), (6, 33, 408, 138), (333, 179, 75, 23)));
    assert_eq!((small(false, false, false).client, small(false, false, false).list, small(false, false, false).open), ((420, 267), (6, 33, 408, 166), (333, 207, 75, 23)));
    assert!(wide(false, false).bar_of_places && !small(false, false, false).bar_of_places);
}
