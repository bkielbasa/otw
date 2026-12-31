//! #1555: an MDICLIENT's scroll bars as Windows shows them.
//! scripts/windows-oracle/mdi1557.c rounds s and x (windows-oracle runs
//! 51663057236 and 51664265452, Server 2022; Server 2025 the same up to
//! ScrollChildren of an MDICLIENT without bars, which the two do
//! differently and is not replayed), kept as testdata/mdi1557s-windows.txt
//! and mdi1557x-windows.txt: each step done to the same frame, MDICLIENT
//! and children here, then what it left right after the call and once
//! the posted WM_MDICALCCHILDSCROLL is taken (the children's places, the
//! client area, which bars show and their range, page and position)
//! compared line by line, and the number of WM_MDICALCCHILDSCROLL
//! messages the step posted.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::user::mdi::*;
use crate::win32::user::mdi_scroll::*;
use super::mdi_tests::{context, program_with, Program};
mod user_test_env {
    #![allow(unused_imports)]
    pub use crate::kernel::pe::ImportName;
    pub use crate::win32::gdi::{read_rect, sys_color, DcTarget, SYSBRUSH_BASE};
    pub use crate::win32::gfx::{Rect, Region, Rgb, Surface, Target};
    pub use crate::win32::user::*;
    pub use crate::win32::{caret, read_cstr, ApiContext, ApiOutcome, GuestClass, GuestHook, GuestMemory, GuestMessage, GuestTimer, GuestWindow, GuiState, RawInput, SharedState};
}
#[allow(unused_imports)]
use user_test_env::*;

const KEPT_S: &str = include_str!("../testdata/mdi1557s-windows.txt");
const KEPT_X: &str = include_str!("../testdata/mdi1557x-windows.txt");
const MDIS_ALLCHILDSTYLES: u32 = 1;

/// A step of the probe: its name, how many WM_MDICALCCHILDSCROLL were
/// posted (wParam 0; icon arrange sends one with 1), whether its first
/// state is the one right after the call and its states (the last once the posted messages are taken).
struct Step {
    name: String,
    calcs: usize,
    at_once: bool,
    states: Vec<Vec<String>>,
}

/// The initial state (if the round prints " after made:" before its
/// first step) and the steps of the probe's round `round` (from "round
/// NAME" to the next round) in `kept`, up to the step `until`.
fn steps(kept: &str, round: &str, until: &str) -> (Option<Vec<String>>, Vec<Step>) {
    let mut made: Option<Vec<String>> = None;
    let mut out: Vec<Step> = Vec::new();
    let mut inside = false;
    let mut block = false;
    for line in kept.lines() {
        if line.starts_with("round ") {
            inside = line.starts_with(&format!("round {round}"));
            block = false;
            continue;
        }
        if !inside {
            continue;
        }
        if let Some(name) = line.strip_prefix("step ") {
            if name == until {
                break;
            }
            out.push(Step { name: name.into(), calcs: 0, at_once: false, states: Vec::new() });
            block = false;
            continue;
        }
        if out.is_empty() {
            if line == " after made:" {
                made = Some(Vec::new());
                block = true;
            } else if let (true, Some(text), Some(lines)) = (block, line.strip_prefix("  "), made.as_mut()) {
                if ["child", "client ", "horz:", "vert:"].iter().any(|s| text.starts_with(s)) {
                    lines.push(shown(text));
                } else {
                    block = false;
                }
            }
            continue;
        }
        let Some(step) = out.last_mut() else { continue };
        if line.starts_with(" after ") {
            step.at_once |= step.states.is_empty() && line == " after the call:";
            step.states.push(Vec::new());
            block = true;
        } else if line == "  msg client WM_MDICALCCHILDSCROLL 0 0" {
            step.calcs += 1;
        } else if let (true, Some(text)) = (block, line.strip_prefix("  ")) {
            if ["child", "client ", "horz:", "vert:"].iter().any(|s| text.starts_with(s)) {
                step.states.last_mut().unwrap().push(shown(text));
            } else {
                block = false;
            }
        }
    }
    (made, out)
}

/// A state line of the probe in the words compared: a child's place and
/// size (and iconic or zoomed), the client area and its bars, and each
/// bar's GetScrollInfo (with its return and error, #2012) and
/// GetScrollBarInfo line whole.
fn shown(line: &str) -> String {
    let words: Vec<&str> = line.split(' ').collect();
    if line.starts_with("child") {
        let style = u32::from_str_radix(words[4], 16).unwrap();
        return format!("{} {} {}{}", words[0], words[1], words[2], flags(style));
    }
    if line.starts_with("client ") {
        let style = u32::from_str_radix(words[5], 16).unwrap();
        return format!("client {} bars {:x}", words[1], (style >> 20) & 3);
    }
    line.to_string()
}

/// A child's style in words: hidden, iconic, zoomed.
fn flags(style: u32) -> String {
    [(WS_VISIBLE, 0, " hidden"), (WS_MINIMIZE, WS_MINIMIZE, " iconic"), (WS_MAXIMIZE, WS_MAXIMIZE, " zoomed")]
        .iter()
        .filter(|(bit, set, _)| style & bit == *set)
        .map(|(_, _, word)| *word)
        .collect()
}

/// The same lines of the windows here, calling GetScrollInfo and
/// GetScrollBarInfo as the probe's `bar_state` does.
fn state(p: &mut Program) -> Vec<String> {
    let mut out = Vec::new();
    {
        let shared = p.ctx.shared.borrow();
        let gui = &shared.gui;
        for &c in &p.children {
            let Some(w) = gui.window(c) else { continue };
            out.push(format!("{}: {},{} {}x{}{}", p.name(c), w.x, w.y, w.width, w.height, flags(reported_style(w))));
        }
        let client = gui.window(p.client).unwrap();
        let (cw, ch) = client_size(client);
        out.push(format!("client {cw}x{ch} bars {:x}", (client.style >> 20) & 3));
    }
    let (ctx, client_hwnd) = (p.ctx, p.client);
    let (info, sb) = (0x5_8000u32, 0x5_8100u32);
    for (name, which, objid) in [("horz:", 0u32, 0xFFFF_FFFAu32), ("vert:", 1, 0xFFFF_FFFB)] {
        p.write_bytes(info, &[0; 28]).unwrap();
        p.write_u32(info, 28).unwrap();
        p.write_u32(info + 4, 0x17).unwrap();
        ctx.shared.borrow_mut().last_error = 0;
        let r = crate::win32::dispatch_with_memory(ctx, p, "USER32.dll", &ImportName::ByName("GetScrollInfo".into()), &[client_hwnd, which, info], 0)
            .unwrap()
            .value;
        let err = ctx.shared.borrow().last_error;
        let min = p.read_u32(info + 8).unwrap() as i32;
        let max = p.read_u32(info + 12).unwrap() as i32;
        let page = p.read_u32(info + 16).unwrap();
        let pos = p.read_u32(info + 20).unwrap() as i32;
        let track = p.read_u32(info + 24).unwrap() as i32;
        p.write_bytes(sb, &[0; 60]).unwrap();
        p.write_u32(sb, 60).unwrap();
        let rb = crate::win32::dispatch_with_memory(ctx, p, "USER32.dll", &ImportName::ByName("GetScrollBarInfo".into()), &[client_hwnd, objid, sb], 0)
            .unwrap()
            .value;
        let rgstate = p.read_u32(sb + 36).unwrap();
        out.push(format!("{name} ret {r} error {err} min {min} max {max} page {page} pos {pos} track {track}; bar info {rb} state {rgstate:08X}"));
    }
    out
}

/// Take the posted WM_MDICALCCHILDSCROLL messages as the program's loop
/// would: how many.
fn pump(p: &mut Program) -> usize {
    let ctx = p.ctx;
    let mut taken = 0;
    while let Some(m) = fetch_message(ctx, p, 0, WM_MDICALCCHILDSCROLL, WM_MDICALCCHILDSCROLL, true, false) {
        send(ctx, p, m.hwnd, m.message, m.wparam, m.lparam);
        taken += 1;
    }
    taken
}

fn number(text: &str) -> i32 {
    text.parse().unwrap()
}

/// "X,Y" and "WxH".
fn pair(text: &str, by: char) -> (i32, i32) {
    let (a, b) = text.split_once(by).unwrap();
    (number(a), number(b))
}

fn child_index(name: &str) -> usize {
    (name.as_bytes()["child".len()] - b'A') as usize
}

const SB: &[(&str, u32)] = &[("SB_LINEUP", 0), ("SB_LINEDOWN", 1), ("SB_PAGEUP", 2), ("SB_PAGEDOWN", 3), ("SB_THUMBPOSITION", 4), ("SB_THUMBTRACK", 5), ("SB_TOP", 6), ("SB_BOTTOM", 7), ("SB_ENDSCROLL", 8)];

/// Do the probe's step `name`. A step with states of its own in between
/// (round x's "childB hidden") gives them back.
fn act(p: &mut Program, name: &str) -> Vec<(Vec<String>, usize)> {
    let ctx = p.ctx;
    let (client, frame) = (p.client, p.frame);
    let words: Vec<&str> = name.split(' ').collect();
    let mut between = Vec::new();
    let place = |p: &mut Program, child: u32, x: i32, y: i32| set_window_pos(ctx, p, child, 0, x, y, 0, 0, 0x15);
    match name {
        _ if words[0] == "WM_HSCROLL" || words[0] == "WM_VSCROLL" => {
            let code = SB.iter().find(|(n, _)| *n == words[1].trim_end_matches(',')).unwrap().1;
            let thumb = words.get(2).and_then(|w| w.parse::<i32>().ok()).unwrap_or(0);
            let msg = if words[0] == "WM_HSCROLL" { WM_HSCROLL } else { WM_VSCROLL };
            send(ctx, p, client, msg, make_long(code as i32, thumb), 0);
        }
        _ if words.len() == 4 && words[1] == "moved" => {
            let (x, y) = pair(words[3], ',');
            let child = p.children[child_index(words[0])];
            place(p, child, x, y);
        }
        _ if words[0] == "childA" && words[1] == "at" => {
            let ((x, y), (cx, cy)) = (pair(words[2], ','), pair(words[3], 'x'));
            p.mdi_create("A", x, y, cx, cy, 0, 0);
        }
        "childB made, CW_USEDEFAULT" => {
            let cw = CW_USEDEFAULT;
            p.mdi_create("B", cw, cw, cw, cw, 0, 0);
        }
        "childB made, childA minimized" => {
            p.mdi_create("B", 20, 20, 100, 80, 0, 0);
            let a = p.children[0];
            show_window(ctx, p, a, 6);
        }
        "childB maximized" => {
            let b = p.children[1];
            send(ctx, p, client, WM_MDIMAXIMIZE, b, 0);
        }
        "childB restored" => {
            let b = p.children[1];
            send(ctx, p, client, WM_MDIRESTORE, b, 0);
        }
        "WM_MDITILE" => {
            send(ctx, p, client, WM_MDITILE, 0, 0);
        }
        "WM_MDICASCADE" => {
            send(ctx, p, client, WM_MDICASCADE, 0, 0);
        }
        "WM_MDIICONARRANGE" => {
            send(ctx, p, client, WM_MDIICONARRANGE, 0, 0);
        }
        "childA minimized" | "childA restored" => {
            let a = p.children[0];
            show_window(ctx, p, a, if name.ends_with("minimized") { 6 } else { 9 });
        }
        _ if name.starts_with("the frame sized to ") => {
            let (w, h) = pair(words[4], 'x');
            set_window_pos(ctx, p, frame, 0, 0, 0, w, h, 0x16);
        }
        "childB hidden" => {
            let (a, b) = (p.children[0], p.children[1]);
            show_window(ctx, p, a, 9);
            place(p, a, 10, 10);
            let calcs = pump(p);
            place(p, b, 700, 10);
            let calcs = calcs + pump(p);
            between.push((state(p), calcs));
            show_window(ctx, p, b, 0);
        }
        _ => panic!("a step not known here: {name}"),
    }
    between
}

/// Replay the round `round` of `kept` up to the step `until` in a frame
/// whose MDICLIENT is made with `style`.
fn replay(kept: &str, round: &str, until: &str, style: u32) {
    let ctx = context();
    let mut p = program_with(&ctx, style);
    let frame = p.frame;
    show_window(&ctx, &mut p, frame, 5);
    if round == "paging" {
        // (Round x makes its child before its first step.)
        p.mdi_create("A", 10, 10, 200, 150, 0, 0);
    }
    pump(&mut p);
    let (made, all) = steps(kept, round, until);
    if let Some(made) = made {
        assert_eq!(state(&mut p), made, "{round}: after made");
    }
    assert!(all.len() > 5, "{round}: steps not found");
    for step in all {
        let between = act(&mut p, &step.name);
        let mut calcs = between.iter().map(|(_, n)| n).sum::<usize>();
        // (Round x's step with states in between: they come first.)
        for (n, (lines, _)) in between.iter().enumerate() {
            assert_eq!(lines, &step.states[n], "{round}: {}: state {n}", step.name);
        }
        if step.at_once {
            assert_eq!(state(&mut p), step.states[0], "{round}: {}: right after the call", step.name);
        }
        calcs += pump(&mut p);
        assert_eq!(&state(&mut p), step.states.last().unwrap(), "{round}: {}: after it", step.name);
        assert_eq!(calcs, step.calcs, "{round}: {}: WM_MDICALCCHILDSCROLL posted", step.name);
    }
}

#[test]
fn a_client_made_with_both_bars_shows_and_scrolls_them_as_windows_does() {
    replay(KEPT_S, "both bars:", "ScrollChildren WM_HSCROLL SB_LINEDOWN", WS_HSCROLL | WS_VSCROLL);
}

#[test]
fn a_client_made_without_bars_never_shows_them() {
    replay(KEPT_S, "no bars:", "WM_HSCROLL SB_LINEDOWN", 0);
}

#[test]
fn a_client_made_with_the_vertical_bar_scrolls_both_ways() {
    replay(KEPT_S, "vertical only:", "ScrollChildren WM_HSCROLL SB_LINEDOWN", WS_VSCROLL);
}

#[test]
fn hidden_children_made_with_mdis_allchildstyles_take_no_room() {
    replay(KEPT_S, "both bars, MDIS_ALLCHILDSTYLES:", "WM_HSCROLL SB_LINEDOWN", WS_HSCROLL | WS_VSCROLL | MDIS_ALLCHILDSTYLES);
}

#[test]
fn pages_lines_and_the_ends_of_the_range_move_the_children_as_on_windows() {
    replay(KEPT_X, "paging", "a step past the end", WS_HSCROLL | WS_VSCROLL);
}

#[test]
fn the_range_is_the_children_and_the_client_area_in_units_of_eight() {
    // (mdi1557 round s: a child at 450,10 200 x 150 in a 580 x 337 area;
    // at -100,-50 with both bars shown, 563 x 320.)
    let rect = |x, y| Rect::sized(x, y, 200, 150);
    let (h, v) = layout(&[rect(450, 10)], (580, 337), (false, false), WS_HSCROLL | WS_VSCROLL, (17, 17));
    assert_eq!((h, v), (Range { min: 0, max: 82, page: 73, over: true }, Range { min: 0, max: 39, page: 40, over: false }));
    assert!(h.needed() && !v.needed());
    let (h, v) = ranges(&[rect(-100, -50)], 563, 320);
    assert_eq!((h, v), (Range { min: -13, max: 70, page: 71, over: true }, Range { min: -7, max: 39, page: 40, over: true }));
    // (Made with the vertical bar alone, a horizontal bar takes no room.)
    let (_, v) = layout(&[rect(450, 10)], (580, 337), (false, false), WS_VSCROLL, (17, 17));
    assert_eq!(v, Range { min: 0, max: 42, page: 43, over: false });
    // (An icon at the bottom edge, mdi1557 round x: 30 units in a page of
    // 30, and no bar.)
    let (_, v) = ranges(&[Rect::sized(0, 209, 160, 28)], 380, 237);
    assert_eq!(v, Range { min: 0, max: 30, page: 30, over: false });
}

#[test]
fn a_scroll_code_moves_by_three_units_a_line_and_the_page_less_one() {
    let range = Range { min: -50, max: 27, page: 28, over: true };
    assert_eq!(scrolled(range, 0, 1), Some(0), "the end of the range less the page");
    assert_eq!(scrolled(range, 0, 0), Some(-3));
    assert_eq!(scrolled(range, -10, 2), Some(-37));
    assert_eq!(scrolled(range, 0, 6), Some(-50));
    assert_eq!(scrolled(range, -40, 7), Some(0));
    assert_eq!(scrolled(range, 0, make_long(4, -20)), Some(-20), "a signed thumb position");
    assert_eq!(scrolled(range, 0, make_long(5, -20)), None, "SB_THUMBTRACK");
    assert_eq!(scrolled(range, 0, 8), None, "SB_ENDSCROLL");
}
