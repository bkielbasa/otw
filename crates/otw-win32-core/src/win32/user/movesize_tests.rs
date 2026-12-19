//! The move/size loop's messages (#994), held against Windows:
//! scripts/windows-oracle/user940.c run as `user940.exe 994` on Windows
//! Server 2025 (run 50504955567; Server 2022 printed the same but for an
//! extra WM_WINDOWPOSCHANGING of SWP_FRAMECHANGED as a drag is cancelled,
//! and without Server 2025's undocumented 0x80000 in the flags of the
//! placements during a drag), kept as testdata/user940-994-windows.txt.
//! The probe's window procedure is `capture_tests::Logged`, printing every
//! message the sections print; the tests type what the probe typed and
//! compare the lines, but for what depends on the frame's width, which is
//! OTW's own (#883): WM_GETMINMAXINFO's numbers, WM_MOVE's and WM_SIZE's.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::capture_tests::{context, program, Logged, TOP};
use super::*;

pub(super) const ORACLE: &str = include_str!("../testdata/user940-994-windows.txt");

/// The lines of the section that begins with `heading`, up to the next
/// line indented as little.
pub(super) fn section(heading: &str) -> Vec<&'static str> {
    let depth = heading.len() - heading.trim_start().len();
    let mut lines = ORACLE.lines().skip_while(|line| !line.starts_with(heading));
    assert!(lines.next().is_some(), "no {heading:?}");
    lines.take_while(|line| line.len() - line.trim_start().len() > depth).collect()
}

/// A line as both sides are compared: WM_GETMINMAXINFO, WM_MOVE and
/// WM_SIZE by name alone, the placement's flags without Server 2025's
/// 0x80000, the final placement's rectangle alone.
fn compared(line: &str) -> String {
    let line = line.trim();
    for name in ["WM_GETMINMAXINFO", "WM_MOVE", "WM_SIZE"] {
        if let Some((who, rest)) = line.split_once(": ") {
            if rest.starts_with(&format!("{name} ")) || rest == name {
                return format!("{who}: {name}");
            }
        }
    }
    if let Some(rest) = line.strip_prefix("then: window ") {
        return format!("then: window {}", rest.split(',').next().unwrap());
    }
    line.replace("flags 80214", "flags 0214")
}

/// The numbers of a heading such as "a press on the left edge at
/// 102,250, moved to 150,250, 230,250, Escape, let go:".
fn points(text: &str) -> Vec<(i32, i32)> {
    text.split(|c: char| c == ' ' || c == ':')
        .filter_map(|word| {
            let (x, y) = word.trim_end_matches(',').split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect()
}

fn key(name: &str) -> u32 {
    match name {
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Enter" => 0x0D,
        "Escape" => 0x1B,
        other => panic!("{other}"),
    }
}

/// One step of the probe's: a drag typed, or SC_MOVE or SC_SIZE sent
/// with keys typed; OTW's lines and the window's rectangle then.
fn run(full: bool, edit_rects: bool, heading: &str) -> Vec<String> {
    let ctx = context(0x00CF_0000);
    ctx.shared.borrow_mut().gui.drag_outline = !full;
    let mut program: Logged<'_> = program(&ctx);
    program.all = true;
    program.edit_rects = edit_rects;
    let push = |event: RawInput| ctx.shared.borrow_mut().gui.push_input(event);
    let typed = |vk: u32| {
        for down in [true, false] {
            push(RawInput::Key { vk, down, ch: None, origin: None, given: None });
        }
    };
    if let Some(keys) = heading.split_once("sent, typed: ").map(|(_, keys)| keys.trim_end_matches(':')) {
        for name in keys.split(' ') {
            typed(key(name));
        }
        let command = if heading.contains("SC_MOVE") { 0xF010 } else { 0xF000 };
        send(&ctx, &mut program, TOP, WM_SYSCOMMAND, command, 0);
    } else {
        let mut at = points(heading).into_iter();
        let (x, y) = at.next().unwrap();
        let hit = {
            let shared = ctx.shared.borrow();
            let window = shared.gui.window(TOP).unwrap();
            nc_hit_test(window, x - window.x, y - window.y)
        };
        ctx.shared.borrow_mut().gui.keys[0x01] = 0x80;
        let mut last = (x, y);
        for (x, y) in at {
            push(RawInput::Move { x, y });
            last = (x, y);
        }
        if heading.contains("Escape") {
            typed(0x1B);
        }
        push(RawInput::Button { x: last.0, y: last.1, button: 0, down: false });
        send(&ctx, &mut program, TOP, WM_NCLBUTTONDOWN, hit as u32, make_long(x, y));
    }
    ctx.shared.borrow_mut().gui.input.clear();
    let (x, y, w, h) = ctx.shared.borrow().gui.window(TOP).map(|w| (w.x, w.y, w.width, w.height)).unwrap();
    let mut lines = program.lines;
    lines.push(format!("then: window {x} {y} {} {}", x + w, y + h));
    lines
}

/// #994: every drag and every key of user940.c's `994` sections, with
/// SPI_GETDRAGFULLWINDOWS 0 and 1, with a window procedure that leaves
/// WM_MOVING and WM_SIZING alone and one that changes them: WM_SYSCOMMAND
/// (SC_MOVE | HTCAPTION, SC_SIZE | the edge) from the press, a caption's
/// WM_CAPTURECHANGED, WM_GETMINMAXINFO, WM_ENTERSIZEMOVE, WM_MOVING or
/// WM_SIZING for each step (two for a key), with the full drag the
/// window placed at once where they left it, WM_CAPTURECHANGED, the
/// last placement (where the window began, cancelled) and
/// WM_EXITSIZEMOVE; a move goes on from where the window left its last
/// step, a size from where the loop began.
#[test]
fn the_move_size_loop_says_each_step_as_windows_does() {
    let mut steps = 0;
    for full in [false, true] {
        for edit_rects in [false, true] {
            let heading = format!(
                "994 the move/size loop: a WS_OVERLAPPEDWINDOW window at 100,100, 400 x 300; SPI_GETDRAGFULLWINDOWS {}{}",
                full as u32,
                if edit_rects { "; the procedure" } else { "\n" }
            );
            let heading = heading.trim_end();
            let lines = section(heading);
            let mut index = 0;
            while index < lines.len() {
                let step = lines[index];
                let windows: Vec<String> = lines[index + 1..].iter().take_while(|line| line.starts_with("    ") || line.starts_with("   then")).map(|line| compared(line)).collect();
                index += 1 + windows.len();
                let ours: Vec<String> = run(full, edit_rects, step.trim()).iter().map(|line| compared(line)).collect();
                // (Windows sends WM_MOVE only when the window moved, and
                // WM_SIZE when it changed size: so does OTW, which this
                // compares too.)
                assert_eq!(ours, windows, "SPI_GETDRAGFULLWINDOWS {}, {}changed: {step}", full as u32, if edit_rects { "" } else { "not " });
                steps += 1;
            }
        }
    }
    assert_eq!(steps, 8 + 5 + 5 + 5);
}

/// #994: SPI_GETDRAGFULLWINDOWS says whether the loop moves the window
/// with the pointer: yes, as on a Windows desktop, until
/// SPI_SETDRAGFULLWINDOWS FALSE.
#[test]
fn drag_full_windows_is_a_setting() {
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    const OUT: u32 = 0x5000;
    let get = |program: &mut Logged<'_>| {
        super::capture_tests::call(program, "SystemParametersInfoA", &[0x26, 0, OUT, 0]);
        program.memory.read_u32(OUT).unwrap()
    };
    assert_eq!(get(&mut program), 1);
    super::capture_tests::call(&mut program, "SystemParametersInfoA", &[0x25, 0, 0, 0]);
    assert_eq!(get(&mut program), 0);
    assert!(ctx.shared.borrow().gui.drag_outline);
    super::capture_tests::call(&mut program, "SystemParametersInfoA", &[0x25, 1, 0, 0]);
    assert_eq!(get(&mut program), 1);
}

/// #998: user940.c's "998" section: the wheel typed over A, B, the
/// window's client area and the desktop while A, the window or nobody
/// has the mouse captured goes to the window under the pointer, and
/// DefWindowProc hands a child's to its parent; over the desktop the
/// program's windows get nothing.
#[test]
fn the_wheel_goes_under_the_pointer_whoever_has_the_capture() {
    let lines = section("998 the wheel typed while a window has the capture");
    let ctx = context(0x00CF_0000);
    let mut program = program(&ctx);
    program.all = true;
    let mut steps = 0;
    for (index, heading) in lines.iter().enumerate().filter(|(_, line)| line.starts_with("  GetCapture ")) {
        let holder = match heading.trim_start().strip_prefix("GetCapture ").unwrap().split(',').next().unwrap() {
            "A" => super::capture_tests::A,
            "the window" => TOP,
            _ => 0,
        };
        super::capture_tests::call(&mut program, "SetCapture", &[holder]);
        ctx.shared.borrow_mut().gui.focus_hwnd = TOP;
        let (x, y) = points(heading)[0];
        let windows: Vec<String> = lines[index + 1..].iter().take_while(|line| line.starts_with("    ")).map(|line| line.trim().to_string()).collect();
        program.lines.clear();
        if route_input(&ctx, &mut program, RawInput::Wheel { x, y, delta: -120, horizontal: false }) {
            let message = ctx.shared.borrow_mut().gui.queue.pop_back().unwrap();
            send(&ctx, &mut program, message.hwnd, message.message, message.wparam, message.lparam);
        }
        assert_eq!(program.lines, windows, "{heading}");
        steps += 1;
    }
    assert_eq!(steps, 12);
}
