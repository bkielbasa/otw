//! Tests of the trackbar's messages, layout, keys, wheel, presses, dragging, buddies and TRBN_THUMBPOSCHANGING.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::test_support::{ORACLE, ORACLE_982, ORACLE_982_V6, ORACLE_V6, PARENT, Parent, after, along, at, hex, message, number, program, rect_of, section, section_of, send, state, track, track_at, track_in};

#[test]
fn mul_div_rounds_halves_away_from_zero() {
    assert_eq!((mul_div(5, 3, 10), mul_div(5, -7, 10), mul_div(1, -7, 10), mul_div(2, 123, 10)), (2, -4, -1, 25));
    assert_eq!((mul_div(7, 9, 0), mul_div(-5, 3, 10), mul_div(i32::MAX, 100, 100)), (0, -2, i32::MAX));
}

/// #916: every message the probe sent and the state after each: the
/// range and the position, the page and line sizes, the selection,
/// the ticks, the thumb's length, the tip's side, a new size and
/// style; in comctl32 version 5 and 6 (#972).
#[test]
fn its_answers_are_windows() {
    for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
        answers_are(oracle, themed);
    }
}

fn answers_are(oracle: &'static str, themed: bool) {
    let mut current: Option<(ApiContext, Parent, u32)> = None;
    let (mut what, mut sent) = ("", 0);
    for line in section_of(oracle, "answers") {
        if let Some(rest) = line.strip_prefix("  new style ") {
            let fields: Vec<&str> = rest.split_whitespace().collect();
            current = Some(track_in(themed, 0, hex(fields[0]), (number(fields[2]), number(fields[3].trim_end_matches(':')))));
            what = rest;
            continue;
        }
        let Some((ctx, m, hwnd)) = current.as_mut() else { continue };
        let (ctx, hwnd) = (&*ctx, *hwnd);
        let Some((did, expected)) = line.rsplit_once(" | ") else { continue };
        let did = did.trim();
        if let Some(rest) = did.strip_prefix("send ") {
            let fields: Vec<&str> = rest.split_whitespace().collect();
            let (wparam, lparam, answer) = (number(fields[1]), number(fields[2]), number(fields[4]));
            // WM_NCHITTEST is the window manager's; index -1 reads
            // before the array on Windows.
            if fields[0] == "WM_NCHITTEST" || (fields[0].starts_with("TBM_GETTIC") && wparam < 0) {
                continue;
            }
            assert_eq!(send(ctx, m, hwnd, message(fields[0]), wparam as u32, lparam as u32), answer, "{themed}, {what}: {did}");
            sent += 1;
        } else if let Some(rest) = did.strip_prefix("resized ") {
            let fields: Vec<&str> = rest.split_whitespace().collect();
            // SWP_NOMOVE | SWP_NOZORDER.
            user::set_window_pos(ctx, m, hwnd, 0, 0, 0, number(fields[0]), number(fields[1]), 0x2 | 0x4);
        } else if did.starts_with("style ") {
            let style = hex(after(did, "window")[1]);
            user::set_style(ctx, m, hwnd, -16, style);
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::full_style), Some(style));
        } else {
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).map(user::full_style), Some(hex(after(did, "style")[0])), "{what}: creating it leaves the style");
        }
        assert_eq!(state(ctx, m, hwnd), expected.trim_end(), "{themed}, {what}: after {did}");
    }
    assert!(sent > 600, "{sent} messages");
}

/// #916: where the thumb and the channel are, for every style, size
/// and range the probe laid out; in comctl32 version 5 and 6 (#972).
#[test]
fn its_layout_is_windows() {
    for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
        layout_is(oracle, themed);
    }
}

fn layout_is(oracle: &'static str, themed: bool) {
    let mut laid_out = 0;
    for line in section_of(oracle, "geometry") {
        let Some((did, expected)) = line.split_once(" | ") else { continue };
        let style = hex(after(did, "style")[0]);
        let size = after(did, "size");
        let client = after(did, "client");
        let (ctx, mut m, hwnd) = track_in(themed, 0, style, (number(size[0]), number(size[1])));
        assert_eq!(client_size(&ctx, hwnd), (number(client[0]), number(client[1])), "{did}");
        let pos = number(after(expected, "pos")[0]);
        let (min, max) = after(expected, "range")[0].split_once("..").map(|(a, b)| (number(a), number(b))).unwrap();
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, (min as u32 & 0xFFFF) | (max as u32 & 0xFFFF) << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, pos as u32);
        assert_eq!(state(&ctx, &mut m, hwnd), expected.trim_end(), "{themed}: {did}");
        laid_out += 1;
    }
    assert!(laid_out > 800, "{laid_out} layouts");
}

/// The lines the probe logged after `lines[from]` (deeper than it),
/// without its own remarks in brackets and the times.
fn logged(lines: &[&'static str], from: usize) -> Vec<String> {
    lines[from + 1..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim()).filter(|l| !l.starts_with('(')).map(|l| l.split(" at ").next().unwrap().to_string()).collect()
}

fn key_of(name: &str) -> u32 {
    match name {
        "Left" => 0x25,
        "Right" => 0x27,
        "Up" => 0x26,
        "Down" => 0x28,
        "Page Up" => 0x21,
        "Page Down" => 0x22,
        "Home" => 0x24,
        "End" => 0x23,
        "Tab" => 0x09,
        "A" => 0x41,
        "Space" => 0x20,
        "Escape" => 0x1B,
        other => panic!("a key {other}"),
    }
}

/// #916: each key from position 5 of 0..10 with a page of 3, in
/// every style and extended style the probe pressed them in: what the
/// parent is sent at the key's press and at its release, and the
/// position after. TBS_DOWNISLEFT turns Up, Down and the page keys
/// round in a horizontal trackbar and Left and Right in a vertical
/// one; WS_EX_LAYOUTRTL turns Left and Right round; TBS_REVERSED,
/// WS_EX_RTLREADING and WS_EX_RIGHT change nothing.
#[test]
fn its_keys_are_windows() {
    for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
        its_keys_are_windows_in(oracle, themed);
    }
}

fn its_keys_are_windows_in(oracle: &'static str, themed: bool) {
    let lines = section_of(oracle, "keys");
    let mut current: Option<(ApiContext, Parent, u32)> = None;
    let (mut what, mut pressed) = ("", 0);
    for (index, line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("  keys style ") {
            let size = after(line, "size");
            let (ctx, mut m, hwnd) = track_in(themed, hex(after(line, "ex")[0]), hex(after(line, "style")[0]), (number(size[0]), number(size[1])));
            // Version 5 never asks before a move, whatever the parent
            // would answer.
            m.refuse = rest.contains("answering 1");
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
            assert_eq!(ctx.shared.borrow().gui.window(hwnd).unwrap().ex_style, hex(after(line, "window")[2]), "{rest}");
            current = Some((ctx, m, hwnd));
            what = rest;
            continue;
        }
        if line.starts_with("  keys at the ends") {
            break;
        }
        let Some((ctx, m, hwnd)) = current.as_mut() else { continue };
        let (ctx, hwnd) = (&*ctx, *hwnd);
        let did = line.trim();
        if let Some(name) = did.strip_suffix(" down:") {
            send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
            send(ctx, m, hwnd, 0x0100, key_of(name), 0);
            assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
            pressed += 1;
        } else if let Some(name) = did.strip_suffix(" up:") {
            send(ctx, m, hwnd, 0x0101, key_of(name), 0);
            assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
        } else if let Some(pos) = did.strip_prefix("position ") {
            assert_eq!(send(ctx, m, hwnd, TBM_GETPOS, 0, 0), number(pos), "{what}");
        }
    }
    assert_eq!(pressed, 12 * 8);
    // The two that matter most, said outright: mirrored, Left is
    // TB_LINEDOWN and Right TB_LINEUP.
    assert_eq!((key_code(0, true, 0x25), key_code(0, true, 0x27)), (Some(TB_LINEDOWN), Some(TB_LINEUP)));
    assert_eq!((key_code(0, false, 0x25), key_code(0, false, 0x27)), (Some(TB_LINEUP), Some(TB_LINEDOWN)));
    assert_eq!((key_code(0, true, 0x26), key_code(0, true, 0x21), key_code(0, true, 0x24)), (Some(TB_LINEUP), Some(TB_PAGEUP), Some(TB_TOP)));
}

/// #916, "keys at the ends and held": a key at the range's end still
/// tells the parent; each repeat of a held key steps and one
/// TB_ENDTRACK follows its release; other keys do nothing; a key's
/// release alone says TB_ENDTRACK; the line size is the arrows' step;
/// a disabled trackbar takes no keys.
#[test]
fn keys_at_the_ends_held_and_disabled() {
    let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
    send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
    send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
    let key = |m: &mut Parent, pos: i32, vk: u32| {
        send(&ctx, m, hwnd, TBM_SETPOS, 1, pos as u32);
        send(&ctx, m, hwnd, 0x0100, vk, 0);
        send(&ctx, m, hwnd, 0x0101, vk, 0);
        m.take()
    };
    // "Left at 0 down: WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 0;
    // up: WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 0".
    for (pos, vk, code) in [(0, 0x25, 0), (0, 0x24, 6), (0, 0x21, 2), (10, 0x27, 1), (10, 0x23, 7)] {
        assert_eq!(key(&mut m, pos, vk), [format!("WM_HSCROLL code {code} pos 0 from it, TBM_GETPOS {pos}"), format!("WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS {pos}")]);
    }
    // "Page Down at 9 (page 2)": to the end.
    send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 2);
    assert_eq!(key(&mut m, 9, 0x22)[0], "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10");
    // "Right down three times, then up".
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    for _ in 0..3 {
        send(&ctx, &mut m, hwnd, 0x0100, 0x27, 0);
    }
    send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 6", "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 7", "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 8", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8"]);
    // Tab, A, Space, Escape: nothing.
    for vk in [0x09, 0x41, 0x20, 0x1B] {
        assert_eq!(key(&mut m, 8, vk), [""; 0], "key {vk:x}");
    }
    // "Right up alone".
    send(&ctx, &mut m, hwnd, 0x0101, 0x27, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8"]);
    // "Right, line size 4" from 5: 9, and again: 10.
    send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 4);
    assert_eq!(key(&mut m, 5, 0x27)[0], "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 9");
    assert_eq!(key(&mut m, 9, 0x27)[0], "WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 10");
    // "Right, disabled": nothing, the position stays.
    user::enable_window(&ctx, &mut m, hwnd, false);
    assert_eq!(key(&mut m, 5, 0x27), [""; 0]);
    assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), 5);
}

/// #916: the wheel moves one position a notch whatever the line size
/// (away: towards the range's start), says TB_THUMBPOSITION with the
/// position and no TB_ENDTRACK, nothing when nothing moved; half
/// notches add up; a disabled trackbar turns too; a vertical one, one
/// with TBS_DOWNISLEFT and a mirrored one go the same way.
#[test]
fn the_wheel_steps_a_position_a_notch() {
    let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
    send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    let wheel = |m: &mut Parent, hwnd: u32, delta: i32| {
        send(&ctx, m, hwnd, 0x020A, (delta as u32) << 16, 0);
        m.take()
    };
    // "the wheel one notch away (120): WM_HSCROLL code 4 pos 4".
    assert_eq!(wheel(&mut m, hwnd, 120), ["WM_HSCROLL code 4 pos 4 from it, TBM_GETPOS 4"]);
    assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 5 from it, TBM_GETPOS 5"]);
    assert_eq!(wheel(&mut m, hwnd, -360), ["WM_HSCROLL code 4 pos 8 from it, TBM_GETPOS 8"]);
    // "the wheel half a notch (60), twice".
    assert_eq!(wheel(&mut m, hwnd, 60), [""; 0]);
    assert_eq!(wheel(&mut m, hwnd, 60), ["WM_HSCROLL code 4 pos 7 from it, TBM_GETPOS 7"]);
    // "one notch towards (-120), line size 2": 5 to 6.
    send(&ctx, &mut m, hwnd, TBM_SETLINESIZE, 0, 2);
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 6 from it, TBM_GETPOS 6"]);
    // "at the end": nothing.
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 10);
    assert_eq!(wheel(&mut m, hwnd, -120), [""; 0]);
    // "disabled": it turns.
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    user::enable_window(&ctx, &mut m, hwnd, false);
    assert_eq!(wheel(&mut m, hwnd, -120), ["WM_HSCROLL code 4 pos 6 from it, TBM_GETPOS 6"]);
    for (ex_style, style, size, said) in [(0, TBS_VERT, (30, 150), "WM_VSCROLL"), (0, TBS_DOWNISLEFT, (150, 30), "WM_HSCROLL"), (0x40_0000, 0, (150, 30), "WM_HSCROLL")] {
        let other = track_at(&ctx, &mut m, ex_style, style, (10, 60), size);
        send(&ctx, &mut m, other, TBM_SETRANGE, 1, 10 << 16);
        send(&ctx, &mut m, other, TBM_SETPOS, 1, 5);
        assert_eq!(wheel(&mut m, other, -120), [format!("{said} code 4 pos 6 from it, TBM_GETPOS 6")], "style {style:x} ex {ex_style:x}");
        user::destroy_window(&ctx, &mut m, other);
    }
}

/// "A..B:V A..B:V" as (from, to, value) runs.
fn runs(text: &str) -> Vec<(i32, i32, i32)> {
    text.split_whitespace()
        .take_while(|run| !run.starts_with('('))
        .map(|run| {
            let (span, value) = run.rsplit_once(':').unwrap();
            let (from, to) = span.split_once("..").unwrap();
            (number(from), number(to), number(value))
        })
        .collect()
}

/// #916: a press and its release at every place along and across the
/// control, in each style the probe pressed in (vertical, TBS_BOTH,
/// TBS_NOTICKS, TBS_REVERSED, TBS_DOWNISLEFT, mirrored, TBS_NOTHUMB):
/// the position afterwards, and whether the press was taken. The
/// channel pages only as far across as the thumb reaches, and along
/// only where the thumb's middle can be.
#[test]
fn presses_page_where_windows_pages() {
    for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
        presses_page_where_windows_pages_in(oracle, themed);
    }
}

fn presses_page_where_windows_pages_in(oracle: &'static str, themed: bool) {
    let lines = section_of(oracle, "mouse");
    let mut current: Option<(ApiContext, Parent, u32, u32)> = None;
    let (mut what, mut pressed) = ("", 0);
    for (index, line) in lines.iter().enumerate() {
        if let Some(rest) = line.strip_prefix("  mouse style ") {
            let size = after(line, "size");
            let style = hex(after(line, "style")[0]);
            let (ctx, mut m, hwnd) = track_in(themed, hex(after(line, "ex")[0]), style, (number(size[0]), number(size[1])));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
            let thumb = rect_of(&ctx, &mut m, hwnd, TBM_GETTHUMBRECT);
            assert_eq!(format!("{} {} {} {}", thumb.left, thumb.top, thumb.right, thumb.bottom), rest.rsplit_once(": ").unwrap().1, "{rest}");
            current = Some((ctx, m, hwnd, style));
            what = rest;
            continue;
        }
        if !line.starts_with("   ") {
            current = None;
        }
        let Some((ctx, m, hwnd, style)) = current.as_mut() else { continue };
        let (ctx, hwnd, style) = (&*ctx, *hwnd, *style);
        let did = line.trim();
        let capture = |ctx: &ApiContext| ctx.shared.borrow().gui.capture;
        if let Some(rest) = did.strip_prefix("presses along it at ") {
            let (across, spans) = rest.split_once(" across: ").unwrap();
            for (from, to, value) in runs(spans) {
                for a in from..=to {
                    send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                    send(ctx, m, hwnd, 0x0201, 1, along(style, a, number(across)));
                    send(ctx, m, hwnd, 0x0202, 0, along(style, a, number(across)));
                    assert_eq!(send(ctx, m, hwnd, TBM_GETPOS, 0, 0), value, "{what}: a press at {a} along, {across} across");
                    pressed += 1;
                }
            }
            m.take();
        } else if let Some(rest) = did.strip_prefix("presses across it at ") {
            let (place, spans) = rest.split_once(" along: ").unwrap();
            for (from, to, value) in runs(spans) {
                for c in from..=to {
                    send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
                    send(ctx, m, hwnd, 0x0201, 1, along(style, number(place), c));
                    let pos = send(ctx, m, hwnd, TBM_GETPOS, 0, 0);
                    let taken = if capture(ctx) != hwnd {
                        -1
                    } else if pos == 5 {
                        55
                    } else {
                        pos
                    };
                    send(ctx, m, hwnd, 0x0202, 0, along(style, number(place), c));
                    assert_eq!(taken, value, "{what}: a press at {place} along, {c} across");
                    assert_eq!(capture(ctx), 0);
                    pressed += 1;
                }
            }
            m.take();
        } else if did.starts_with("a press past the thumb (at ") || did.starts_with("a press before the thumb (at ") || did.starts_with("a press on the thumb and its release") {
            // A press in the middle across, and its release there.
            let size = client_size(ctx, hwnd);
            let (length, breadth) = if style & TBS_VERT != 0 { (size.1, size.0) } else { size };
            let place = if did.contains("on the thumb") { length / 2 } else { number(after(did, "(at")[0]) };
            send(ctx, m, hwnd, TBM_SETPOS, 1, 5);
            send(ctx, m, hwnd, 0x0201, 1, along(style, place, breadth / 2));
            if style & TBS_NOTHUMB == 0 {
                assert_eq!((capture(ctx), ctx.shared.borrow().gui.focus_hwnd), (hwnd, hwnd), "{what}: {did}");
            }
            send(ctx, m, hwnd, 0x0202, 0, along(style, place, breadth / 2));
            assert_eq!(m.take(), logged(&lines, index), "{what}: {did}");
            assert_eq!(capture(ctx), 0);
            pressed += 1;
        }
    }
    assert!(pressed > 3000, "{pressed} presses");
}

/// #916: the thumb dragged. Version 5 says TB_THUMBTRACK at the
/// press; each move that changes the position says it again; the
/// thumb keeps the place it was taken at under the pointer (pressed
/// at its first, middle or last pixel it moves the same); far across
/// it does not snap back; the release says TB_THUMBPOSITION,
/// TB_ENDTRACK and NM_RELEASEDCAPTURE.
#[test]
fn the_thumb_is_dragged() {
    // "the thumb (70..81 at 50 of 0..100) pressed at 70 along and
    // moved pixel by pixel", and at 75 and 80: the same positions.
    let lines = section("mouse");
    for grab in [70, 75, 80] {
        let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
        let header = format!("  the thumb (70..81 at 50 of 0..100) pressed at {grab} along and moved pixel by pixel:");
        let index = lines.iter().position(|l| *l == header).expect("the probe's drag");
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(grab, 13));
        for moved in 1..=12 {
            send(&ctx, &mut m, hwnd, 0x0200, 1, at(grab + moved, 13));
        }
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(grab + 12, 13));
        assert_eq!(m.take(), logged(&lines, index), "taken at {grab}");
        assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), 60);
    }
    // "a press on the thumb (75, 13)" of 0..10 at 5, "moved 6 along:
    // position 6", 18: 7, 31: 8, 43: 9, 55: 10; "moved 300 across"
    // changes nothing by itself; "moved 500 before its start": 0.
    let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
    send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 13));
    assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 5 from it, TBM_GETPOS 5"]);
    for (moved, pos) in [(6, 6), (18, 7), (31, 8), (43, 9), (55, 10)] {
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(75 + moved, 13));
        assert_eq!(m.take(), [format!("WM_HSCROLL code 5 pos {pos} from it, TBM_GETPOS {pos}")], "moved {moved}");
    }
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(75 + 55, 313));
    assert_eq!(m.take(), [""; 0], "far across: where it is along");
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(-425, 13));
    assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 0 from it, TBM_GETPOS 0"]);
    // "moved back to 3 before where it was pressed, released".
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(72, 13));
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(72, 13));
    assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 5 from it, TBM_GETPOS 5", "WM_HSCROLL code 4 pos 5 from it, TBM_GETPOS 5", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 5", "NM_RELEASEDCAPTURE"]);
    // "WM_CANCELMODE during a drag of the thumb" (from 50 of 0..100,
    // moved to 67): TB_THUMBPOSITION and TB_ENDTRACK, no
    // NM_RELEASEDCAPTURE, and the button's release then says nothing.
    // The same when the capture is taken away.
    for cancel in [0x001F, 0x0215] {
        send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 100 << 16);
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
        send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 13));
        send(&ctx, &mut m, hwnd, 0x0200, 1, at(96, 13));
        send(&ctx, &mut m, hwnd, cancel, 0, 0);
        assert_eq!(m.take(), ["WM_HSCROLL code 5 pos 50 from it, TBM_GETPOS 50", "WM_HSCROLL code 5 pos 67 from it, TBM_GETPOS 67", "WM_HSCROLL code 4 pos 67 from it, TBM_GETPOS 67", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 67"]);
        assert_eq!(ctx.shared.borrow().gui.capture, 0);
        send(&ctx, &mut m, hwnd, 0x0202, 0, at(96, 13));
        assert_eq!(m.take(), [""; 0]);
    }
    // "other presses (from 50)": the right and middle buttons and a
    // double click do nothing; nor does a press while disabled.
    for (down, up) in [(0x0204, 0x0205), (0x0207, 0x0208), (0x0203, 0x0202)] {
        send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 50);
        send(&ctx, &mut m, hwnd, down, 1, at(120, 13));
        send(&ctx, &mut m, hwnd, up, 0, at(120, 13));
        assert_eq!((m.take(), send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0)), (Vec::new(), 50), "button message {down:x}");
    }
    user::enable_window(&ctx, &mut m, hwnd, false);
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(120, 13));
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(120, 13));
    assert_eq!((m.take(), send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), ctx.shared.borrow().gui.capture), (Vec::new(), 50, 0));
}

/// #916: a press held on the channel (0..100, a page of 10, at 100
/// along). Windows paged at the press and then every 500 ms ("a real
/// press (SendInput) held at 100 along for 2.5 s": 10 at 16 ms, 20 at
/// 547, 30 at 1047, 40 at 1547, 50 at 2032), until the thumb reached
/// the pointer; a move of the pointer pages at once ("the pointer
/// moved to 40 along after 100 ms": 20 at 109 ms, where the thumb
/// then is); with the pointer off the control nothing pages until it
/// is back; the release says TB_ENDTRACK and NM_RELEASEDCAPTURE.
#[test]
fn a_held_press_pages_again() {
    let (ctx, mut m, hwnd) = track(0, 0, (150, 30));
    send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 10);
    let timer = |ctx: &ApiContext| ctx.shared.borrow().gui.timers.iter().find(|t| t.hwnd == hwnd).map(|t| (t.id, t.interval));
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(100, 15));
    assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10"]);
    assert_eq!(timer(&ctx), Some((TIMER_REPEAT, 500)));
    // The thumb's middle is at 13 + 123 * pos / 100: under the
    // pointer (within 5 of 100) at 70.
    for pos in [20, 30, 40, 50, 60, 70] {
        send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
        assert_eq!(m.take(), [format!("WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS {pos}")]);
    }
    send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
    assert_eq!(m.take(), [""; 0], "the thumb is under the pointer");
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(100, 15));
    assert_eq!(m.take(), ["WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 70", "NM_RELEASEDCAPTURE"]);
    assert_eq!(timer(&ctx), None);
    // The pointer moved to 40 along: one more page, to the thumb.
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0);
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(100, 15));
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(40, 15));
    send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 10", "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 20"]);
    // Off the control: nothing; back: again.
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(100, 80));
    send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
    assert_eq!(m.take(), [""; 0]);
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(100, 15));
    assert_eq!(m.take(), ["WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 30"]);
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(100, 15));
    // "held at 20 along from 100 (pages back)": 90, 80, ...
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 100);
    m.take();
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(20, 15));
    send(&ctx, &mut m, hwnd, 0x0113, TIMER_REPEAT as u32, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 2 pos 0 from it, TBM_GETPOS 90", "WM_HSCROLL code 2 pos 0 from it, TBM_GETPOS 80"]);
    // The control destroyed while held: its timer and the capture go.
    user::destroy_window(&ctx, &mut m, hwnd);
    assert_eq!((timer(&ctx), ctx.shared.borrow().gui.capture), (None, 0));
}

/// #916: buddies (TBM_SETBUDDY), as the probe placed them: the one
/// before 2 from the control's left (above a vertical one), the one
/// after 2 from its right (below), centred on the channel; they
/// follow the control when it is moved and sized; they outlive it. A
/// mirrored trackbar's are where Windows puts them.
#[test]
fn buddies_are_put_at_its_ends() {
    for (oracle, themed) in [(ORACLE, false), (ORACLE_V6, true)] {
        buddies_are_put_at_its_ends_in(oracle, themed);
    }
}

fn buddies_are_put_at_its_ends_in(oracle: &'static str, themed: bool) {
    let lines = section_of(oracle, "buddies");
    let mut blocks = 0;
    for (index, line) in lines.iter().enumerate() {
        let Some(rest) = line.strip_prefix("  buddies ") else { continue };
        let words: Vec<&str> = rest.split_whitespace().collect();
        let (bw, bh) = (number(words[0]), number(words[2]));
        let style = hex(after(rest, "style")[0]);
        let (x, y) = after(rest, "at")[0].split_once(',').map(|(x, y)| (number(x), number(y))).unwrap();
        let size = after(rest, "size");
        let (w, h) = (number(size[0]), number(size[1]));
        let ex_style = if rest.contains("WS_EX_LAYOUTRTL") { 0x40_0000 } else { 0 };
        let (ctx, mut m) = program(themed);
        let hwnd = track_at(&ctx, &mut m, ex_style, style, (x, y), (w, h));
        let buddy = |m: &mut Parent| user::create_window(&ctx, m, user::CreateParams { class: "Static".into(), style: 0x5000_0000, parent: PARENT, x: 5, y: 5, width: bw, height: bh, ..Default::default() });
        let (first, second) = (buddy(&mut m), buddy(&mut m));
        assert!(first != 0 && second != 0);
        let place = |hwnd: u32| ctx.shared.borrow().gui.window(hwnd).map(|w| format!("{} {} {} {}", w.x, w.y, w.x + w.width, w.y + w.height)).unwrap();
        let name = |buddy: i32| if buddy as u32 == first { "the first".to_string() } else if buddy as u32 == second { "the second".to_string() } else { format!("{buddy}") };
        let mut said = Vec::new();
        said.push(format!("TBM_SETBUDDY 1 answered {}", send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, first)));
        said.push(format!("the buddy before (wParam 1): {}", place(first)));
        said.push(format!("TBM_SETBUDDY 0 answered {}", send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 0, second)));
        said.push(format!("the buddy after (wParam 0): {}", place(second)));
        said.push(format!("the trackbar: {}", place(hwnd)));
        said.push(format!("TBM_GETBUDDY 1 {}, 0 {}", name(send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 1, 0)), name(send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 0, 0))));
        user::set_window_pos(&ctx, &mut m, hwnd, 0, 120, 100, w + 20, h + 10, 0x4);
        said.push(format!("after the trackbar moved to 120,100 and grew 20 x 10: the buddy before: {}", place(first)));
        said.push(format!("the buddy after: {}", place(second)));
        said.push(format!("TBM_SETBUDDY 1 with the second answered {}", name(send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, second))));
        said.push(format!("the first: {}", place(first)));
        said.push(format!("the second: {}", place(second)));
        let old = name(send(&ctx, &mut m, hwnd, TBM_SETBUDDY, 1, 0));
        said.push(format!("TBM_SETBUDDY 1 with 0 answered {old}; TBM_GETBUDDY 1 {}", send(&ctx, &mut m, hwnd, TBM_GETBUDDY, 1, 0)));
        user::destroy_window(&ctx, &mut m, hwnd);
        let live = ctx.shared.borrow().gui.window(first).is_some() && ctx.shared.borrow().gui.window(second).is_some();
        said.push(format!("the trackbar destroyed: the buddies {}", if live { "live" } else { "are destroyed" }));
        let expected: Vec<&str> = lines[index + 1..].iter().take_while(|l| l.starts_with("   ")).map(|l| l.trim()).collect();
        assert_eq!(said, expected, "{rest}");
        blocks += 1;
    }
    assert_eq!(blocks, 5);
}

/// #982: the wheel does not ask with TRBN_THUMBPOSCHANGING, in either
/// version, and a parent that would refuse changes nothing
/// (`track982.c`, "wheel": "WM_MOUSEWHEEL -120: WM_HSCROLL code 4 pos
/// 6"), replayed.
#[test]
fn the_wheel_moves_without_asking() {
    for (oracle, themed) in [(ORACLE_982, false), (ORACLE_982_V6, true)] {
        let lines = section_of(oracle, "wheel");
        let mut blocks = 0;
        let mut i = 0;
        while i < lines.len() {
            let Some(head) = lines[i].strip_prefix("  the wheel, style ") else {
                i += 1;
                continue;
            };
            blocks += 1;
            let style = hex(head.split(':').next().unwrap());
            let (ctx, mut m) = program(themed);
            m.refuse = head.contains("answering 1");
            let hwnd = track_at(&ctx, &mut m, 0, style, (10, 10), (150, 30));
            send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
            send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
            m.take();
            i += 1;
            while i < lines.len() && lines[i].starts_with("   WM_MOUSEWHEEL") {
                let words: Vec<&str> = lines[i].split_whitespace().collect();
                let delta: i32 = words[1].trim_end_matches(':').parse().unwrap();
                if lines[i].contains("at the end") {
                    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 10);
                    m.take();
                }
                i += 1;
                let expected: Vec<String> = lines[i..].iter().take_while(|l| l.starts_with("    ")).map(|l| l.trim().replace("from the trackbar", "from it")).collect();
                i += expected.len();
                let position = number(lines[i].trim().trim_start_matches("position "));
                i += 1;
                send(&ctx, &mut m, hwnd, 0x020A, ((delta as u32) & 0xFFFF) << 16, at(200, 200));
                assert_eq!(m.take(), expected, "themed {themed}, {head}: {delta}");
                assert_eq!(send(&ctx, &mut m, hwnd, TBM_GETPOS, 0, 0), position);
            }
        }
        assert_eq!(blocks, 3);
    }
}

/// #916, comctl32 version 6 (the same probe built with the version 6
/// manifest): a press on the thumb says nothing until it moves ("a
/// press on the thumb (75, 11): (capture it); WM_HSCROLL code 5 pos 6
/// from it" at the first move), and with TBS_NOTIFYBEFOREMOVE the
/// parent is asked before each move ("TRBN_THUMBPOSCHANGING pos 4
/// reason 0, TBM_GETPOS 5", then "WM_HSCROLL code 0 pos 0 from it,
/// TBM_GETPOS 4"); answered nonzero the move is not made and the
/// parent is told the key all the same ("TRBN_THUMBPOSCHANGING pos 4
/// reason 0, TBM_GETPOS 5 (refused)", "WM_HSCROLL code 0 pos 0 from
/// it, TBM_GETPOS 5"). Version 5 never asks (the keys' replay above).
#[test]
fn version_6_asks_before_a_move_and_is_silent_at_the_press() {
    let (ctx, mut m) = program(true);
    let hwnd = track_at(&ctx, &mut m, 0, TBS_NOTIFYBEFOREMOVE, (10, 10), (150, 30));
    send(&ctx, &mut m, hwnd, TBM_SETRANGE, 1, 10 << 16);
    send(&ctx, &mut m, hwnd, TBM_SETPAGESIZE, 0, 3);
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
    assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 4 reason 0, TBM_GETPOS 5", "WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 4"]);
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    // "a press past the thumb (at 130 along): TRBN_THUMBPOSCHANGING
    // pos 8 reason 3, TBM_GETPOS 5".
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(130, 15));
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(130, 15));
    assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 8 reason 3, TBM_GETPOS 5", "WM_HSCROLL code 3 pos 0 from it, TBM_GETPOS 8", "WM_HSCROLL code 8 pos 0 from it, TBM_GETPOS 8", "NM_RELEASEDCAPTURE"]);
    // The thumb: silent at the press, asked at the move.
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    send(&ctx, &mut m, hwnd, 0x0201, 1, at(75, 11));
    assert_eq!(m.take(), [""; 0]);
    send(&ctx, &mut m, hwnd, 0x0200, 1, at(81, 11));
    assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 6 reason 5, TBM_GETPOS 5", "WM_HSCROLL code 5 pos 6 from it, TBM_GETPOS 6"]);
    send(&ctx, &mut m, hwnd, 0x0202, 0, at(81, 11));
    m.take();
    // Refused.
    m.refuse = true;
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 5);
    send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
    assert_eq!(m.take(), ["TRBN_THUMBPOSCHANGING pos 4 reason 0, TBM_GETPOS 5 (refused)", "WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 5"]);
    // At the end there is no move to ask about.
    send(&ctx, &mut m, hwnd, TBM_SETPOS, 1, 0);
    send(&ctx, &mut m, hwnd, 0x0100, 0x25, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 0 pos 0 from it, TBM_GETPOS 0"]);
    // Without the style version 6 does not ask.
    let plain = track_at(&ctx, &mut m, 0, 0, (10, 60), (150, 30));
    send(&ctx, &mut m, plain, 0x0100, 0x27, 0);
    assert_eq!(m.take(), ["WM_HSCROLL code 1 pos 0 from it, TBM_GETPOS 1"]);
}

#[test]
fn the_notification_is_laid_out_as_windows_does() {
    assert_eq!((NMTRBTHUMBPOSCHANGING.size(false), NMTRBTHUMBPOSCHANGING.size(true)), (20, 32));
}
