//! Set/GetWindowDisplayAffinity (#2042) and
//! DwmGetWindowAttribute(DWMWA_EXTENDED_FRAME_BOUNDS) (#2074) against
//! what Windows answered to scripts/windows-oracle/wda2042.c (Server
//! 2025, the same for x86 and x64): testdata/wda2042-windows.txt and
//! wda2042b-windows.txt, replayed for 32- and 64-bit callers.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;
use super::*;
use super::message_tests::Sparse;
use super::screen_tests::{end_process, process_with_window};

const ORACLE: &str = include_str!("testdata/wda2042-windows.txt");
const ORACLE_B: &str = include_str!("testdata/wda2042b-windows.txt");
const CLASS: &str = "OTW_Wda2042";
const WS_OVERLAPPEDWINDOW: u32 = 0x00CF_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const BUF: u32 = 0x6000;

fn memory(ctx: &ApiContext) -> Sparse {
    Sparse(Default::default(), crate::win32::tid::first_thread(ctx.shared.borrow().pid))
}

fn user(ctx: &ApiContext, m: &mut Sparse, name: &str, args: &[u32]) -> u32 {
    dispatch(ctx, m, &ImportName::ByName(name.into()), args, 0).unwrap_or_else(|| panic!("{name} not handled")).value
}

fn dwm(ctx: &ApiContext, m: &mut Sparse, args: &[u32]) -> u32 {
    crate::win32::modern::dispatch(ctx, m, "DwmGetWindowAttribute", args).unwrap().value
}

fn make(ctx: &ApiContext, m: &mut Sparse, style: u32, ex_style: u32, parent: u32, (x, y, w, h): (i32, i32, i32, i32)) -> u32 {
    let params = CreateParams { class: CLASS.into(), ex_style, style, parent, x, y, width: w, height: h, ..CreateParams::default() };
    let hwnd = create_window(ctx, m, params);
    assert_ne!(hwnd, 0);
    hwnd
}

/// The numbers of "L,T-R,B" (any of them negative) or "a b c".
fn numbers(text: &str) -> Vec<i32> {
    let mut out = Vec::new();
    let (mut current, mut sign, mut digits, mut last) = (0i64, 1i64, false, ' ');
    for c in text.chars().chain([' ']) {
        if let Some(d) = c.to_digit(10) {
            current = current * 10 + i64::from(d);
            digits = true;
        } else {
            if digits {
                out.push((sign * current) as i32);
            }
            sign = if c == '-' && !last.is_ascii_digit() { -1 } else { 1 };
            (current, digits) = (0, false);
        }
        last = c;
    }
    out
}

fn hex(text: &str) -> u32 {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(h) => u32::from_str_radix(h, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// "ret R err E" (and " value V") after a call's name.
fn answer(rest: &str) -> (u32, u32, Option<u32>) {
    let rest = rest.trim().strip_prefix("ret ").unwrap();
    let (ret, rest) = rest.split_once(" err ").unwrap();
    let (err, value) = match rest.split_once(" value ") {
        Some((e, v)) => (e, Some(hex(v))),
        None => (rest, None),
    };
    (ret.parse().unwrap(), err.parse().unwrap(), value)
}

/// One replayed line: Set or Get of `hwnd` as the line says, answered as
/// it says.
fn replay(ctx: &ApiContext, m: &mut Sparse, hwnd: u32, line: &str) {
    let line = line.trim();
    ctx.shared.borrow_mut().last_error = 0xDEAD;
    if let Some((_, rest)) = line.split_once(" get:") {
        let (ret, err, value) = answer(rest);
        let _ = m.write_u32(BUF, 0x7777_7777);
        assert_eq!(user(ctx, m, "GetWindowDisplayAffinity", &[hwnd, BUF]), ret, "{line}");
        assert_eq!(ctx.shared.borrow().last_error, err, "{line}");
        assert_eq!(m.read_u32(BUF), value, "{line}");
    } else if let Some((head, rest)) = line.split_once(": ret") {
        let value = hex(head.rsplit_once(" set ").unwrap().1);
        let (ret, err, _) = answer(&format!("ret{rest}"));
        assert_eq!(user(ctx, m, "SetWindowDisplayAffinity", &[hwnd, value]), ret, "{line}");
        assert_eq!(ctx.shared.borrow().last_error, err, "{line}");
    } else {
        panic!("not a call: {line}");
    }
}

fn section<'a>(text: &'a str, from: &str, to: &str) -> &'a str {
    let start = text.find(from).unwrap_or_else(|| panic!("{from}"));
    let end = text[start..].find(to).map_or(text.len(), |e| start + e);
    &text[start..end]
}

#[test]
fn each_window_takes_and_gives_back_its_affinity_as_on_windows() {
    for x64 in [true, false] {
        let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW, 0, "top");
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = memory(&ctx);
        let child = make(&ctx, &mut m, WS_CHILD | WS_VISIBLE, 0, top, (10, 10, 50, 50));
        let owned = make(&ctx, &mut m, WS_POPUP | WS_CAPTION | WS_VISIBLE, 0, top, (150, 150, 100, 80));
        let message = make(&ctx, &mut m, 0, 0, HWND_MESSAGE, (0, 0, 10, 10));
        let layered = make(&ctx, &mut m, WS_POPUP | WS_VISIBLE, WS_EX_LAYERED, 0, (400, 100, 100, 80));
        let gone = make(&ctx, &mut m, WS_OVERLAPPEDWINDOW, 0, 0, (0, 0, 50, 50));
        user(&ctx, &mut m, "DestroyWindow", &[gone]);
        let mut calls = 0;
        for line in section(ORACLE, "== wda", "Get with a null pointer").lines().filter(|l| l.starts_with("  ")) {
            let name = line.trim().split([' ', ':']).next().unwrap();
            let hwnd = match name {
                "hidden" => top,
                "shown" => {
                    if ctx.shared.borrow().gui.window(top).is_some_and(|w| !w.visible) {
                        user(&ctx, &mut m, "ShowWindow", &[top, 1]);
                    }
                    top
                }
                "child" => child,
                "owned" => owned,
                "message" => message,
                "layered" => layered,
                "desktop" => DESKTOP_HWND,
                "null" => 0,
                "bogus" => 0x12340,
                "destroyed" => gone,
                _ => panic!("{line}"),
            };
            replay(&ctx, &mut m, hwnd, line);
            calls += 1;
        }
        assert_eq!(calls, 78, "x64 {x64}");
        // Nowhere to write: ERROR_NOACCESS.
        let line = section(ORACLE, "null pointer get:", "\n");
        let (ret, err, _) = answer(line.split_once(':').unwrap().1);
        assert_eq!(user(&ctx, &mut m, "GetWindowDisplayAffinity", &[top, 0]), ret);
        assert_eq!(ctx.shared.borrow().last_error, err);
        end_process(&ctx);
    }
}

#[test]
fn set_takes_zero_and_the_values_with_bit_0_or_4() {
    let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "top");
    let mut m = memory(&ctx);
    let mut calls = 0;
    for line in section(ORACLE_B, "== b values", "== b order").lines().filter(|l| l.starts_with("  ")) {
        replay(&ctx, &mut m, top, line);
        calls += 1;
    }
    assert!(calls > 60, "{calls}");
    end_process(&ctx);
}

#[test]
fn another_processs_window_is_read_but_not_set() {
    let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "top");
    let (other, theirs) = process_with_window("OTW_Wda2042Other", WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "other");
    let (mut m, mut om) = (memory(&ctx), memory(&other));
    // (A process publishes its windows when it looks for messages.)
    crate::win32::xmsg::take(&other);
    let part = section(ORACLE, "other process's window: found", "Get from another process");
    let lines: Vec<&str> = part.lines().filter(|l| l.starts_with("  ")).collect();
    assert_eq!(lines.len(), 7);
    for line in lines {
        replay(&ctx, &mut m, theirs, line);
    }
    // What this process set, read from the other one.
    assert_eq!(user(&ctx, &mut m, "SetWindowDisplayAffinity", &[top, 0x11]), 1);
    let line = section(ORACLE, "  from another process get:", "\n");
    replay(&other, &mut om, top, line);
    end_process(&other);
    end_process(&ctx);
}

/// A window of a block of the probe's "frame" part, made here as there:
/// (its GetWindowRect, its bounds' HRESULT and rectangle).
fn frame_block(ctx: &ApiContext, m: &mut Sparse, base: u32, head: &str, body: &[&str]) {
    let (name, rest) = head.split_once(": style ").unwrap();
    let (style, rest) = rest.split_once(" ex ").unwrap();
    let (ex, rest) = rest.split_once(" dpi ").unwrap();
    let show: u32 = rest.rsplit_once("show ").unwrap().1.parse().unwrap();
    let (style, ex) = (hex(style), hex(ex));
    let field = |key: &str| body.iter().find_map(|l| l.trim().strip_prefix(key)).unwrap_or_else(|| panic!("{head}: {key}"));
    let window = numbers(field("window: "));
    let client = numbers(field("client: "));
    let bounds = field("bounds: hr ");
    let (hr, rect) = bounds.split_once(' ').unwrap();
    let (hr, rect) = (hex(hr), numbers(rect));
    let place = (window[0], window[1], window[2] - window[0], window[3] - window[1]);
    if style & WS_CHILD != 0 {
        // E_HANDLE, the buffer untouched.
        let hwnd = make(ctx, m, style, ex, base, (20, 20, place.2, place.3));
        let _ = m.write_bytes(BUF, &[0x77; 16]);
        assert_eq!(dwm(ctx, m, &[hwnd, 9, BUF, 16]), hr, "{head}");
        let got: Vec<i32> = (0..4).map(|i| m.read_u32(BUF + 4 * i).unwrap() as i32).collect();
        assert_eq!(got, rect, "{head}");
        user(ctx, m, "DestroyWindow", &[hwnd]);
        return;
    }
    const WS_MINIMIZE: u32 = 0x2000_0000;
    const WS_MAXIMIZE: u32 = 0x0100_0000;
    let hwnd = make(ctx, m, style & !(WS_VISIBLE | WS_MINIMIZE | WS_MAXIMIZE), ex, 0, if show == 3 { (120, 140, 400, 300) } else { place });
    if style & WS_VISIBLE != 0 {
        user(ctx, m, "ShowWindow", &[hwnd, show]);
    }
    if show == 2 {
        // (OTW keeps a minimized window where it was, and makes none
        // under its smallest tracking size: given Windows' place of it.)
        let mut shared = ctx.shared.borrow_mut();
        let w = shared.gui.window_mut(hwnd).unwrap();
        (w.x, w.y, w.width, w.height) = place;
    }
    if name.contains("custom") {
        let insets = (client[0] - window[0], client[1] - window[1], window[2] - client[2], window[3] - client[3]);
        ctx.shared.borrow_mut().gui.window_mut(hwnd).unwrap().nc_override = Some(insets);
    }
    user(ctx, m, "GetWindowRect", &[hwnd, BUF]);
    let got: Vec<i32> = (0..4).map(|i| m.read_u32(BUF + 4 * i).unwrap() as i32).collect();
    assert_eq!(got, window, "{head}: GetWindowRect");
    let _ = m.write_bytes(BUF, &[0x77; 16]);
    assert_eq!(dwm(ctx, m, &[hwnd, 9, BUF, 16]), hr, "{head}");
    let got: Vec<i32> = (0..4).map(|i| m.read_u32(BUF + 4 * i).unwrap() as i32).collect();
    assert_eq!(got, rect, "{head}: DWMWA_EXTENDED_FRAME_BOUNDS");
    user(ctx, m, "DestroyWindow", &[hwnd]);
}

fn frame_blocks(text: &str) -> Vec<(&str, Vec<&str>)> {
    let mut blocks: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in text.lines() {
        if line.contains(": style ") {
            blocks.push((line, Vec::new()));
        } else if let Some(last) = blocks.last_mut().filter(|_| line.starts_with("  ")) {
            last.1.push(line);
        }
    }
    blocks
}

#[test]
fn extended_frame_bounds_are_what_of_each_window_shows_as_on_windows() {
    for x64 in [true, false] {
        let (ctx, base) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "base");
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = memory(&ctx);
        let mut blocks = frame_blocks(section(ORACLE, "== frame", "== sizes"));
        blocks.extend(frame_blocks(section(ORACLE_B, "== b frames", "== b capture")));
        // (The moved, restored and minimized-after windows are the first
        // one again.)
        let n = blocks.len();
        for (head, body) in blocks.iter().filter(|(h, _)| !h.contains(" after:") && !h.contains(" restored:") && !h.contains(" moved:")) {
            frame_block(&ctx, &mut m, base, head, body);
        }
        assert_eq!(n, 2 * 18 + 8, "x64 {x64}");
        end_process(&ctx);
    }
}

#[test]
fn a_moved_window_s_bounds_move_with_it() {
    let (ctx, hwnd) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "moved");
    let mut m = memory(&ctx);
    let (head, body) = frame_blocks(ORACLE).into_iter().find(|(h, _)| h.starts_with("unaware overlapped moved:")).unwrap();
    let window = numbers(body[0].trim().strip_prefix("window: ").unwrap());
    user(&ctx, &mut m, "MoveWindow", &[hwnd, window[0] as u32, window[1] as u32, (window[2] - window[0]) as u32, (window[3] - window[1]) as u32, 0]);
    assert_eq!(dwm(&ctx, &mut m, &[hwnd, 9, BUF, 16]), 0);
    let got: Vec<i32> = (0..4).map(|i| m.read_u32(BUF + 4 * i).unwrap() as i32).collect();
    assert_eq!(got, numbers(body[2].trim().rsplit_once(' ').unwrap().1), "{head}");
    end_process(&ctx);
}

/// "WHAT: hr H first B" and "size N: hr H bytes ..." lines of the
/// probe's size and order checks.
#[test]
fn the_attribute_checks_its_buffer_then_its_size_then_its_window() {
    for x64 in [true, false] {
        let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "sizes");
        ctx.shared.borrow_mut().x64 = x64;
        let mut m = memory(&ctx);
        user(&ctx, &mut m, "MoveWindow", &[top, 120, 140, 400, 300, 0]);
        let child = make(&ctx, &mut m, WS_CHILD | WS_VISIBLE, 0, top, (20, 20, 150, 100));
        let mut checked = 0;
        for line in section(ORACLE, "== sizes", "done").lines().chain(section(ORACLE_B, "== b order", "== b frames").lines()) {
            let Some((what, rest)) = line.split_once(": hr ") else { continue };
            let (hr, rest) = rest.split_once(' ').unwrap_or((rest, ""));
            let hr = hex(hr);
            let window = if what.contains("null window") {
                0
            } else if what.contains("bogus") {
                0x12340
            } else if what.contains("desktop") {
                DESKTOP_HWND
            } else if what.contains("child") {
                child
            } else {
                top
            };
            let attribute = if what.contains("caption buttons") {
                5
            } else if let Some(a) = what.split("attribute ").nth(1) {
                a.split(' ').next().unwrap().parse::<u64>().unwrap() as u32
            } else {
                9
            };
            let size = match what.strip_prefix("size ") {
                Some(n) => n.parse().unwrap(),
                None => what.split("size ").nth(1).map_or(16, |n| n.parse().unwrap()),
            };
            let buffer = if what.contains("null buffer") { 0 } else { BUF };
            let _ = m.write_bytes(BUF, &[0x77; 64]);
            assert_eq!(dwm(&ctx, &mut m, &[window, attribute, buffer, size]), hr, "{line} (x64 {x64})");
            if let Some(bytes) = rest.strip_prefix("bytes ") {
                let want: Vec<u8> = bytes.split(' ').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
                assert_eq!(m.read_bytes(BUF, want.len()).unwrap(), want, "{line}");
            } else if let Some(first) = rest.strip_prefix("first ") {
                assert_eq!(m.read_bytes(BUF, 1).unwrap()[0], u8::from_str_radix(first, 16).unwrap(), "{line}");
            }
            checked += 1;
        }
        assert_eq!(checked, 8 + 9 + 12, "x64 {x64}");
        end_process(&ctx);
    }
}

#[test]
fn a_program_reading_the_screen_sees_its_window_with_an_affinity_black() {
    // wda2042b's capture: a WS_OVERLAPPEDWINDOW 300 x 200 at 100,100; with
    // WDA_MONITOR or WDA_EXCLUDEFROMCAPTURE the screen there is black
    // from 108,101 (inside the line of the frame that shows), the desktop
    // and the frame's line outside it; so under any value with bit 0 set,
    // and 0x10 hides nothing (`dda2754.c`, GetPixel at 350,300).
    let (ctx, top) = process_with_window(CLASS, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, "top");
    let mut m = memory(&ctx);
    user(&ctx, &mut m, "MoveWindow", &[top, 100, 100, 300, 200, 0]);
    let corner = section(ORACLE_B, "  exclude corner", "  exclude, a green");
    let rows: Vec<&str> = corner.lines().skip(1).map(str::trim).collect();
    let screen = |ctx: &ApiContext, capture: bool| {
        let mut s = crate::win32::gfx::Surface::new(1024, 768, 24);
        crate::win32::gdi::screen::compose_area(&ctx.shared.borrow(), Rect::new(0, 0, 1024, 768), &mut s, capture);
        s
    };
    for value in [0, 1, 0x11, 3, 0x10, 0xFFFF_FFFF] {
        assert_eq!(user(&ctx, &mut m, "SetWindowDisplayAffinity", &[top, value]), 1);
        let s = screen(&ctx, true);
        for (y, row) in rows.iter().enumerate() {
            for (x, c) in row.chars().enumerate() {
                let (sx, sy) = (96 + x as i32, 96 + y as i32);
                let black = s.get(sx, sy) == Some(0);
                assert_eq!(black, c == '#' && value & 1 != 0, "{value:#x} at {sx},{sy}");
            }
        }
        assert_eq!(s.get(250, 200) == Some(0), value & 1 != 0, "{value:#x}");
        // (The runner's own screenshot shows it.)
        assert_ne!(screen(&ctx, false).get(250, 200), Some(0));
    }
    end_process(&ctx);
}
