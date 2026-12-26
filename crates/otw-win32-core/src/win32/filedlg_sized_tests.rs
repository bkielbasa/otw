//! Tests of the size and place an Explorer-style file dialog leaves to
//! the next one (#2360): Windows' own dialogs, one after another
//! (`testdata/filedlg2408-windows.txt`, groups kept and kept-again,
//! printed by `scripts/windows-oracle/filedlg2408.c`), replayed in their
//! order.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::super::tests::{context, ofn, set_flags, Memory, HOOK, OFN};
use super::*;

const WINDOWS: &str = include_str!("testdata/filedlg2408-windows.txt");

const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;

type Rectangle = (i32, i32, i32, i32);

/// One dialog of the measurement.
#[derive(Debug, Default)]
struct Round {
    name: &'static str,
    save: bool,
    flags: u32,
    flags_ex: u32,
    short: bool,
    /// Its owner's window and where that one's client area is.
    owner: Option<(Rectangle, (i32, i32))>,
    /// How it came up, and what it can be sized down to.
    shown: Rectangle,
    sizable: bool,
    least: (i32, i32),
    /// Where it was moved and sized to before it was closed.
    moved: Option<Rectangle>,
    /// Its controls as it came up: (class, id, visible, rectangle).
    controls: Vec<(&'static str, u32, bool, Rectangle)>,
}

fn word<'a>(line: &'a str, label: &str) -> &'a str {
    line[line.find(label).unwrap() + label.len()..].split_whitespace().next().unwrap().trim_end_matches(',')
}

fn pair(text: &str, between: char) -> (i32, i32) {
    let (a, b) = text.split_once(between).unwrap();
    (a.parse().unwrap(), b.parse().unwrap())
}

/// "X,Y WxH" after `label`.
fn rectangle(line: &str, label: &str) -> Rectangle {
    let mut words = line[line.find(label).unwrap() + label.len()..].split_whitespace();
    let ((x, y), (w, h)) = (pair(words.next().unwrap(), ','), pair(words.next().unwrap(), 'x'));
    (x, y, w, h)
}

fn rounds() -> Vec<Round> {
    let mut all: Vec<Round> = Vec::new();
    for line in WINDOWS.lines().skip_while(|l| !l.starts_with("group kept:")) {
        if let Some(rest) = line.strip_prefix("round ") {
            let (name, asked) = rest.split_once(": Get").unwrap();
            let owner = asked.contains("an owner at ").then(|| (rectangle(asked, "an owner at "), pair(word(asked, "client area is at "), ',')));
            let hex = |label: &str| u32::from_str_radix(word(asked, label), 16).unwrap();
            all.push(Round { name, save: asked.starts_with("Save"), flags: hex("flags "), flags_ex: hex("FlagsEx "), short: word(asked, "lStructSize ") == "136", owner, ..Round::default() });
            continue;
        }
        let Some(round) = all.last_mut() else {
            continue;
        };
        if line.starts_with("  shown: ") {
            round.shown = rectangle(line, "window ");
            round.sizable = u32::from_str_radix(word(line, "style="), 16).unwrap() & user::WS_THICKFRAME != 0;
            round.least = pair(word(line, "min track "), 'x');
        } else if line.starts_with("  moved: ") {
            round.moved = Some(rectangle(line, "window "));
        } else if line.starts_with("    child class=") {
            let id: i32 = word(line, "id=").parse().unwrap();
            round.controls.push((word(line, "class="), id as u32, word(line, "visible=") == "1", rectangle(line, " at ")));
        }
    }
    all
}

/// The OPENFILENAME of a round for a program of `memory`'s kind, with
/// the probe's hook when it had one.
fn asked(ctx: &ApiContext, memory: &mut Memory, round: &Round, owner: u32) -> Request {
    ofn(memory, true, "", "C:\\Dokumenty", 1);
    set_flags(memory, round.flags);
    let view = View::new(memory, &OPENFILENAME, OFN);
    if round.short {
        let size = if memory.ptr == 8 { 136 } else { 76 };
        view.set(memory, 0, size);
    }
    view.set(memory, 1, owner);
    view.set(memory, 22, round.flags_ex);
    if round.flags & OFN_ENABLEHOOK != 0 {
        view.set(memory, 18, HOOK);
    }
    read_request(ctx, memory, OFN, round.save, true)
}

/// Windows' 26 dialogs in their order, for 32- and 64-bit programs:
/// each comes up where and as large as Windows' did after the ones
/// before it - a sizable one as the last one closed (no smaller than its
/// own least size, by its owner when that one moved), one that cannot be
/// sized as itself - with Windows' least size; the dialog without the
/// bar of places that came up at a kept size has its controls where
/// Windows had them.
#[test]
fn a_dialog_comes_up_as_the_last_one_closed() {
    let all = rounds();
    assert_eq!(all.len(), 26, "the dialogs kept");
    assert_eq!(all.iter().filter(|r| !r.controls.is_empty()).count(), 1);
    for ptr in [4, 8] {
        let (ctx, _drive) = context();
        ctx.shared.borrow_mut().x64 = ptr == 8;
        let mut memory = Memory::new(ptr);
        for round in &all {
            let what = format!("ptr {ptr}, {}", round.name);
            let owner = round.owner.map_or(0, |((x, y, width, height), corner)| {
                let owner = user::create_window(&ctx, &mut memory, CreateParams { class: "#32770".into(), style: WS_OVERLAPPEDWINDOW | WS_VISIBLE, x, y, width, height, ..CreateParams::default() });
                assert_eq!(user::client_screen_origin(&ctx.shared.borrow().gui, owner), corner, "{what}: the owner's client area");
                owner
            });
            let request = asked(&ctx, &mut memory, round, owner);
            let hwnd = open(&ctx, &mut memory, &request, owner).unwrap().0;
            assert_eq!(with_state(&ctx, hwnd, |s| s.item), Some(false), "{what}: no item dialog");
            assert_eq!(place(&ctx, hwnd), round.shown, "{what}: as it comes up");
            let style = ctx.shared.borrow().gui.window(hwnd).unwrap().style;
            assert_eq!(style & user::WS_THICKFRAME != 0, round.sizable, "{what}: the sizing border");
            if round.sizable {
                assert_eq!(with_state(&ctx, hwnd, |s| s.track.0), Some(round.least), "{what}: the least size");
            }
            for &(class, id, visible, rect) in &round.controls {
                // (The folder view is OTW's list view.)
                let (id, class) = if class == "SHELLDLL_DefView" { (view::VIEW_ID, "SysListView32") } else { (id, class) };
                let shared = ctx.shared.borrow();
                let ours = shared.gui.windows.iter().find(|w| w.parent == hwnd && w.id == id && w.class.eq_ignore_ascii_case(class)).map(|w| (w.visible, (w.x, w.y, w.width, w.height)));
                assert_eq!(ours, Some((visible, rect)), "{what}: {class} {id}");
            }
            if let Some((x, y, w, h)) = round.moved {
                user::set_window_pos(&ctx, &mut memory, hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                assert_eq!(place(&ctx, hwnd), (x, y, w, h), "{what}: moved");
            }
            finish(&ctx, hwnd);
            user::destroy_window(&ctx, &mut memory, hwnd);
            if owner != 0 {
                user::destroy_window(&ctx, &mut memory, owner);
            }
        }
    }
}

/// Where a sizable dialog comes up after another: the size left, its
/// own least size at least; the place left with no owner or the owner
/// where the last one's was, else its owner's corner; and what is kept
/// reads back.
#[test]
fn the_size_left_is_no_smaller_than_the_dialogs_own() {
    let work = crate::win32::gfx::Rect { left: 0, top: 0, right: 1024, bottom: 720 };
    let left = Place { rect: (60, 70, 500, 400), owner: None };
    assert_eq!(place_kept(&left, (571, 424), None, None, work), (60, 70, 571, 424), "round k20");
    assert_eq!(place_kept(&left, (436, 306), None, None, work), (60, 70, 500, 400));
    let by_owner = Place { rect: (300, 200, 620, 440), owner: Some((200, 100)) };
    assert_eq!(place_kept(&by_owner, (571, 424), Some((208, 131)), Some((200, 100)), work), (300, 200, 620, 440), "round k14");
    assert_eq!(place_kept(&by_owner, (571, 424), None, None, work), (300, 200, 620, 440), "round k15");
    assert_eq!(place_kept(&by_owner, (571, 424), Some((258, 181)), Some((250, 150)), work), (258, 181, 620, 440), "round k16");
    assert_eq!(from_bytes(&bytes(&by_owner)), Some(by_owner));
    assert_eq!(from_bytes(&bytes(&left)), Some(left));
    assert_eq!(from_bytes(&[0; 28]), None, "no size");
    assert_eq!(from_bytes(&[1; 12]), None);
}

/// Only an Explorer-style dialog that is no item dialog leaves and
/// takes it: the item dialog (no hook) and the old-style one come up as
/// they do, and leave nothing.
#[test]
fn the_other_dialogs_leave_nothing() {
    let (ctx, _drive) = context();
    let mut memory = Memory::new(4);
    memory.hook = Some(Box::new(|_: &mut Memory, _: [u32; 4]| 0));
    for flags in [OFN_EXPLORER | OFN_HIDEREADONLY, OFN_ENABLEHOOK | OFN_HIDEREADONLY] {
        ofn(&mut memory, true, "", "C:\\Dokumenty", 1);
        set_flags(&mut memory, flags);
        View::new(&memory, &OPENFILENAME, OFN).set(&mut memory, 18, HOOK);
        let request = read_request(&ctx, &mut memory, OFN, false, true);
        let hwnd = open(&ctx, &mut memory, &request, 0).unwrap().0;
        finish(&ctx, hwnd);
        user::destroy_window(&ctx, &mut memory, hwnd);
        assert_eq!(left(&ctx), None, "flags {flags:#x}");
    }
}
