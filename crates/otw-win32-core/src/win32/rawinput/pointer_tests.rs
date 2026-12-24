//! The pointer API for a mouse as `raw1612.c ptr` measured it on Windows
//! Server 2025 (runs 51596183513, 51596692433, 51597695332), replayed in
//! a 64-bit and a 32-bit process (`testdata/raw1612-ptr-*-windows.txt`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;
use crate::win32::rawinput::tests::{Process, WIN};
use crate::win32::GuestMemory;

const X64: &str = include_str!("../testdata/raw1612-ptr-x64-windows.txt");
const X86: &str = include_str!("../testdata/raw1612-ptr-x86-windows.txt");
const OUT: u32 = 0x5000;
const COUNT: u32 = 0x4F00;

fn field(line: &str, name: &str) -> i64 {
    let at = line.find(&format!(" {name}=")).unwrap_or_else(|| panic!("{name} in {line}")) + name.len() + 2;
    let text: String = line[at..].chars().take_while(|c| !c.is_whitespace()).collect();
    match text.strip_prefix("0x") {
        Some(hex) => i64::from_str_radix(hex, 16).unwrap(),
        None => text.parse().unwrap(),
    }
}

/// "msg 0x245 wparam=...": 0x245.
fn message_of(line: &str) -> u32 {
    let text = line.split_whitespace().nth(1).unwrap();
    u32::from_str_radix(text.trim_start_matches("0x"), 16).unwrap()
}

/// "px=(303,249)".
fn pair(line: &str, name: &str) -> (i32, i32) {
    let at = line.find(&format!(" {name}=(")).unwrap() + name.len() + 3;
    let inner: String = line[at..].chars().take_while(|&c| c != ')').collect();
    let mut parts = inner.split(',').map(|p| p.parse::<i32>().unwrap());
    (parts.next().unwrap(), parts.next().unwrap())
}

fn line<'a>(text: &'a str, start: &str) -> &'a str {
    text.lines().find(|l| l.starts_with(start)).unwrap_or_else(|| panic!("no line {start:?}"))
}

/// (ok, error) of a call.
fn answer(p: &mut Process, name: &str, args: &[u32]) -> (i64, i64) {
    p.clear_error();
    let ok = p.call(name, args);
    (i64::from(ok), i64::from(p.error()))
}

fn want(text: &str, label: &str) -> (i64, i64) {
    let l = line(text, label);
    (field(l, "ok"), field(l, "err"))
}

/// The pointer API outside any frame, as `pointer_api(tag)` printed it.
fn outside_a_frame(p: &mut Process, text: &str, tag: &str) {
    for id in 0..3u32 {
        assert_eq!(answer(p, "GetPointerType", &[id, OUT]), want(text, &format!("{tag} GetPointerType({id})")), "{tag} {id}");
        if tag != "after" || id != 1 {
            assert_eq!(answer(p, "GetPointerInfo", &[id, OUT]), want(text, &format!("{tag} GetPointerInfo({id})")), "{tag} {id}");
        }
    }
    assert_eq!(answer(p, "GetPointerType", &[1, 0]), want(text, &format!("{tag} GetPointerType(1,null)")));
    let _ = p.m.write_u32(COUNT, 8);
    assert_eq!(answer(p, "GetPointerDevices", &[COUNT, 0]), want(text, &format!("{tag} GetPointerDevices ok")));
    assert_eq!(p.m.read_u32(COUNT), Some(0));
    let _ = p.m.write_u32(COUNT, 8);
    assert_eq!(answer(p, "GetPointerDevices", &[COUNT, OUT]), want(text, &format!("{tag} GetPointerDevices buf")));
    assert_eq!(answer(p, "GetPointerDeviceRects", &[0, OUT, OUT + 16]), want(text, &format!("{tag} GetPointerDeviceRects(null)")));
    assert_eq!(answer(p, "GetPointerDevice", &[0, OUT]), want(text, &format!("{tag} GetPointerDevice(null)")));
    if tag != "after" {
        assert_eq!(answer(p, "SkipPointerFrameMessages", &[1]), want(text, &format!("{tag} SkipPointerFrameMessages(1)")));
    }
    let enabled = field(line(text, &format!("{tag} IsMouseInPointerEnabled")), "IsMouseInPointerEnabled");
    assert_eq!(i64::from(p.call("IsMouseInPointerEnabled", &[])), enabled, "{tag}");
}

#[test]
fn enable_mouse_in_pointer_settles_once() {
    let mut p = Process::new(true);
    assert_eq!(answer(&mut p, "EnableMouseInPointer", &[1]), want(X64, "EnableMouseInPointer(TRUE) ok"));
    assert_eq!(answer(&mut p, "EnableMouseInPointer", &[1]), want(X64, "EnableMouseInPointer(TRUE) again"));
    assert_eq!(answer(&mut p, "EnableMouseInPointer", &[0]), want(X64, "EnableMouseInPointer(FALSE) after"));
    // FALSE first settles it too (run 51596183513): TRUE is refused.
    let mut p = Process::new(false);
    assert_eq!(answer(&mut p, "EnableMouseInPointer", &[0]), (1, 0));
    assert_eq!(answer(&mut p, "EnableMouseInPointer", &[1]), (0, 5));
    assert_eq!(p.call("IsMouseInPointerEnabled", &[]), 0);
}

#[test]
fn the_mouse_is_pointer_1_with_no_frame_outside_its_messages() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        outside_a_frame(&mut p, text, "before");
        p.call("EnableMouseInPointer", &[1]);
        outside_a_frame(&mut p, text, "enabled");
        let _ = p.m.write_u32(OUT, 0xCC);
        p.call("GetPointerType", &[1, OUT]);
        assert_eq!(p.m.read_u32(OUT), Some(PT_MOUSE));
    }
}

#[test]
fn himetric_is_rounded_as_windows_rounds_it() {
    for (pixels, hm) in [(303, 8017), (249, 6588), (307, 8123), (252, 6668), (304, 8043), (248, 6562), (1024, 27093), (768, 20320)] {
        assert_eq!(himetric(pixels), hm, "{pixels}");
    }
}

/// POINTER_INFO's fields at their offsets in the process's layout.
fn info_fields(p: &mut Process, at: u32) -> Vec<i64> {
    let x64 = p.x64;
    let (src, pt, rest) = if x64 { (16, 32, 64) } else { (16, 24, 56) };
    let r = |p: &mut Process, o: u32| i64::from(p.m.read_u32(at + o).unwrap() as i32);
    vec![
        r(p, 0),
        r(p, 4),
        r(p, 12),
        r(p, src),
        r(p, if x64 { 24 } else { 20 }),
        r(p, pt),
        r(p, pt + 4),
        r(p, pt + 8),
        r(p, pt + 12),
        r(p, pt + 16),
        r(p, pt + 20),
        r(p, rest + 4),
        r(p, rest + 8),
        r(p, rest + 12),
        r(p, if x64 { 88 } else { 80 }),
    ]
}

#[test]
fn mouse_messages_come_as_pointer_messages_with_windows_frames() {
    for (x64, text) in [(true, X64), (false, X86)] {
        let mut p = Process::new(x64);
        p.call("EnableMouseInPointer", &[1]);
        let thread = p.m.current_thread();
        let start = text.find("== pointer move").unwrap();
        let end = text.find("== pointer leave").unwrap();
        let lines: Vec<&str> = text[start..end].lines().collect();
        let mut cases = 0;
        for (i, l) in lines.iter().enumerate() {
            if !l.starts_with("msg 0x24") {
                continue;
            }
            let (message, wparam, lparam) = (message_of(l), field(l, "wparam") as u32, field(l, "lparam") as u32);
            let info = lines[i + 1..].iter().find(|l| l.starts_with("  GetPointerInfo ok=")).unwrap();
            // The mouse message DefWindowProc made of it, next.
            let legacy = lines[i + 1..].iter().find(|l| l.starts_with("msg 0x2") && !l.starts_with("msg 0x24")).unwrap();
            let (lmsg, lwparam, llparam) = (message_of(legacy), field(legacy, "wparam") as u32, field(legacy, "lparam") as u32);
            let at = pair(info, "px");
            let made = {
                let mut shared = p.ctx.shared.borrow_mut();
                messages(&mut shared, GuestMessage { hwnd: WIN, message: lmsg, wparam: lwparam, lparam: llparam }, at, true)
            };
            let pointer = *made.last().unwrap();
            assert_eq!((pointer.hwnd, pointer.message, pointer.wparam, pointer.lparam), (WIN, message, wparam, lparam), "{l} x64={x64}");
            taken(&p.ctx, thread, &pointer);
            assert_eq!(p.call("GetPointerInfo", &[1, OUT]), 1);
            let fields = info_fields(&mut p, OUT);
            let (hm, raw) = (pair(info, "hm"), pair(info, "raw"));
            let measured = vec![
                field(info, "type"),
                field(info, "id"),
                field(info, "flags"),
                -1,
                i64::from(WIN as i32),
                i64::from(at.0),
                i64::from(at.1),
                i64::from(hm.0),
                i64::from(hm.1),
                i64::from(raw.0),
                i64::from(raw.1),
                field(info, "hist"),
                field(info, "in"),
                field(info, "keys"),
                field(info, "btn"),
            ];
            assert_eq!(fields, measured, "{info} x64={x64}");
            for (name, args) in [
                ("GetPointerPenInfo", vec![1, OUT]),
                ("GetPointerTouchInfo", vec![1, OUT]),
                ("SkipPointerFrameMessages", vec![1]),
                ("GetPointerInputTransform", vec![1, 1, OUT]),
                ("GetPointerDevice(src)", vec![MOUSE_SOURCE, OUT]),
            ] {
                let function = name.split('(').next().unwrap();
                let label = format!("  {name} ok=");
                assert_eq!(answer(&mut p, function, &args), want(text, &label), "{name}");
            }
            let _ = p.m.write_u32(COUNT, 4);
            assert_eq!(answer(&mut p, "GetPointerFrameInfo", &[1, COUNT, 0]), want(text, "  GetPointerFrameInfo(null)"));
            assert_eq!(p.m.read_u32(COUNT), Some(1));
            let _ = p.m.write_u32(COUNT, 0);
            assert_eq!(answer(&mut p, "GetPointerFrameInfo", &[1, COUNT, OUT]), want(text, "  GetPointerFrameInfo(0)"));
            // (The screen in HIMETRIC and in pixels.)
            assert_eq!(p.call("GetPointerDeviceRects", &[MOUSE_SOURCE, OUT, OUT + 16]), 1);
            let rects: Vec<i32> = (0..8).map(|i| p.m.read_u32(OUT + i * 4).unwrap() as i32).collect();
            let r = line(text, "  GetPointerDeviceRects(src)");
            let quad = |name: &str| {
                let at = r.find(&format!(" {name}=(")).unwrap() + name.len() + 3;
                r[at..].split(')').next().unwrap().split(',').map(|v| v.parse::<i32>().unwrap()).collect::<Vec<_>>()
            };
            assert_eq!(rects, [quad("dev"), quad("disp")].concat());
            // DefWindowProc: the mouse message, next in the queue.
            p.ctx.shared.borrow_mut().gui.queue.clear();
            crate::win32::user::def_window_proc(&p.ctx, &mut p.m, WIN, pointer.message, pointer.wparam, pointer.lparam);
            let next = p.ctx.shared.borrow().gui.queue.front().copied().unwrap();
            assert_eq!((next.message, next.wparam, next.lparam), (lmsg, lwparam, llparam));
            cases += 1;
        }
        assert_eq!(cases, 7, "move, press, move pressed, release, right press and release, wheel");
        // The pointer left the window: WM_POINTERLEAVE.
        let l = line(&text[end..], "msg 0x24a");
        left(&mut p.ctx.shared.borrow_mut());
        let last = p.ctx.shared.borrow().gui.queue.back().copied().unwrap();
        assert_eq!((last.message, last.wparam, last.lparam), (WM_POINTERLEAVE, field(l, "wparam") as u32, field(l, "lparam") as u32));
        // Its frame stays the thread's: GetPointerInfo(1) answers after.
        assert_eq!(answer(&mut p, "GetPointerInfo", &[1, OUT]), want(text, "after GetPointerInfo(1)"));
    }
}

#[test]
fn without_enable_mouse_in_pointer_mouse_messages_stay() {
    let mut p = Process::new(true);
    let legacy = GuestMessage { hwnd: WIN, message: 0x200, wparam: 0, lparam: 0 };
    assert_eq!(messages(&mut p.ctx.shared.borrow_mut(), legacy, (1, 1), true), [legacy]);
    p.call("EnableMouseInPointer", &[1]);
    // (A non-client one, too: OTW keeps WM_NC* as they are.)
    let nc = GuestMessage { message: 0xA0, ..legacy };
    assert_eq!(messages(&mut p.ctx.shared.borrow_mut(), nc, (1, 1), false), [nc]);
}
