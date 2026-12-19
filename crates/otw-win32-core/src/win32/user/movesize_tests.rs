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
    run_watched(full, edit_rects, heading, None)
}

/// `run`, and with `outlines` the outline on the screen at each message
/// probe999.c's `outline` prints it at.
fn run_watched(full: bool, edit_rects: bool, heading: &str, outlines: Option<&mut Vec<String>>) -> Vec<String> {
    let ctx = context(0x00CF_0000);
    ctx.shared.borrow_mut().gui.drag_outline = !full;
    let mut program: Logged<'_> = program(&ctx);
    program.all = true;
    program.edit_rects = edit_rects;
    if outlines.is_some() {
        program.outlines = Some(Vec::new());
    }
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
    if let Some(outlines) = outlines {
        *outlines = program.outlines.take().unwrap_or_default();
        outlines.push(format!("after: {}", super::capture_tests::outline_shown(&ctx)));
    }
    let mut lines = program.lines;
    lines.push(format!("then: window {x} {y} {} {}", x + w, y + h));
    lines
}

/// #1011: probe999.c's `outline` (`testdata/probe999-outline-windows.txt`,
/// run 50509892105): with SPI_GETDRAGFULLWINDOWS 0 the loop draws the
/// window's edge inverted, four wide, where the last step left it: none
/// until the rectangle first differs from the window's, moved at each
/// step that changes it, gone before WM_CAPTURECHANGED at the end, the
/// screen as it was after. Windows' outline is DWM's frame, 7 inside the
/// window's rectangle at the left, right and bottom; OTW's at the
/// rectangle's edge, where its frame is.
#[test]
fn the_outline_moves_with_each_step_as_on_windows() {
    let oracle = include_str!("../testdata/probe999-outline-windows.txt");
    let lines: Vec<&str> = oracle.lines().filter(|line| line.starts_with("  ")).collect();
    let mut index = 0;
    let mut steps = 0;
    while index < lines.len() {
        let heading = lines[index].trim();
        let windows: Vec<String> = lines[index + 1..]
            .iter()
            .take_while(|line| line.starts_with("    "))
            .map(|line| {
                let (what, outline) = line.trim().split_once(": ").unwrap();
                let Some(numbers) = outline.strip_prefix("outline ") else { return line.trim().to_string() };
                let n: Vec<i32> = numbers.split(' ').filter_map(|word| word.parse().ok()).collect();
                format!("{what}: outline {} {} {} {} width {} {} {} {}", n[0] - 7, n[1], n[2] + 7, n[3] + 7, n[4], n[5], n[6], n[7])
            })
            .collect();
        index += 1 + windows.len();
        if heading.starts_with("a WS_OVERLAPPEDWINDOW") {
            continue;
        }
        let mut ours = Vec::new();
        run_watched(false, false, heading, Some(&mut ours));
        assert_eq!(ours.pop().as_deref(), Some("after: none"), "{heading}");
        assert_eq!(ours, windows, "{heading}");
        steps += 1;
    }
    assert_eq!(steps, 5);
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

/// #996: user940.c's "996" sections: a child of six styles maximized
/// fills its parent's client area grown by its frame (OTW's frame: #883;
/// a child of none or a border the very numbers), is asked
/// WM_GETMINMAXINFO first and placed with SWP_FRAMECHANGED |
/// SWP_STATECHANGED, is zoomed with WS_MAXIMIZE and show state 3, and
/// GetWindowPlacement's normal place is where it was; it stays so as the
/// parent grows; SW_RESTORE puts it back; maximized again in the larger
/// parent, SetWindowPos changes its size and leaves it maximized.
#[test]
fn a_child_maximized_fills_its_parents_client_area() {
    let mut checked = 0;
    for heading in ORACLE.lines().filter(|line| line.starts_with("996 a ")) {
        let style_text = heading.strip_prefix("996 a ").unwrap().split(" child ").next().unwrap();
        let (styles, ex) = style_text.split_once(", ex ").unwrap_or((style_text, ""));
        let style = styles.split(" | ").fold(0, |all, name| {
            all | match name {
                "WS_CHILD" => WS_CHILD,
                "WS_BORDER" => WS_BORDER,
                "WS_CAPTION" => WS_CAPTION,
                "WS_THICKFRAME" => WS_THICKFRAME,
                "WS_OVERLAPPEDWINDOW" => 0x00CF_0000,
                other => panic!("{other}"),
            }
        });
        let ex_style = if ex == "WS_EX_CLIENTEDGE" { WS_EX_CLIENTEDGE } else { 0 };
        let ctx = context(0x00CF_0000);
        ctx.shared.borrow_mut().gui.classes.push(crate::win32::GuestClass { name: "Logged".into(), wndproc: super::capture_tests::PROC, ..Default::default() });
        let mut program = program(&ctx);
        let child = create_window(&ctx, &mut program, CreateParams { class: "Logged".into(), style: style | WS_VISIBLE, ex_style, x: 20, y: 20, width: 200, height: 150, parent: TOP, ..Default::default() });
        let frame = frame_width(style, ex_style);
        let (pw, ph) = ctx.shared.borrow().gui.window(TOP).map(client_size).unwrap();
        let windows = section(heading);
        // The messages by name (a WM_WINDOWPOSCHANGING with its flags, a
        // WM_SIZE with its kind), whose numbers follow the frame.
        let names = |lines: &[String]| -> Vec<String> {
            lines
                .iter()
                .filter(|line| !line.trim().starts_with("then"))
                .map(|line| {
                    let line = line.trim().replace(&format!("{child:#x}"), "a Logged window");
                    let (who, rest) = line.split_once(": ").unwrap();
                    let name = rest.split(' ').next().unwrap();
                    match name {
                        "WM_WINDOWPOSCHANGING" => format!("{who}: {name} {}", rest.rsplit(' ').next().unwrap()),
                        "WM_SIZE" => format!("{who}: {}", &rest[..9]),
                        "after" => format!("{who}: after DefWindowProc"),
                        _ => format!("{who}: {name}"),
                    }
                })
                .collect()
        };
        let state = |ctx: &ApiContext, program: &mut Logged<'_>| -> String {
            let w = ctx.shared.borrow().gui.window(child).cloned().unwrap();
            const PLACEMENT: u32 = 0x6000;
            super::capture_tests::call(program, "GetWindowPlacement", &[child, PLACEMENT]);
            let n: Vec<i32> = (0..11).map(|i| program.memory.read_u32(PLACEMENT + 4 * i).unwrap() as i32).collect();
            format!("{},{} {} x {}, zoomed {}, style has WS_MAXIMIZE {}, placement show {}, normal {} {} {} {}", w.x, w.y, w.width, w.height, w.maximized as u32, (full_style(&w) & WS_MAXIMIZE != 0) as u32, n[2], n[7], n[8], n[9], n[10])
        };
        // Windows' "then" line, its place and size made OTW's frame's.
        let expected = |line: &str, maximized_in: Option<(i32, i32)>| -> String {
            let rest = line.trim().strip_prefix("then at ").unwrap();
            let numbers: Vec<i32> = rest.split(|c: char| !c.is_ascii_digit() && c != '-').filter_map(|w| w.parse().ok()).collect();
            let (x, y, w, h) = match maximized_in {
                Some((pw, ph)) => (-frame, -frame, pw + 2 * frame, ph + 2 * frame),
                None => (numbers[0], numbers[1], numbers[2], numbers[3]),
            };
            let tail = rest.split_once(", zoomed").unwrap().1;
            let tail: Vec<&str> = tail.split(", ").collect();
            format!("{x},{y} {w} x {h}, zoomed{}, {}, {}, {}", tail[0], tail[1], tail[2], tail[3])
        };
        // SW_MAXIMIZE.
        program.lines.clear();
        super::capture_tests::call(&mut program, "ShowWindow", &[child, 3]);
        let step: Vec<String> = windows.iter().take_while(|line| !line.starts_with("   then")).map(|line| line.to_string()).collect();
        assert_eq!(names(&program.lines), names(&step), "{heading}: SW_MAXIMIZE");
        let then = windows.iter().find(|line| line.starts_with("   then")).unwrap();
        assert_eq!(state(&ctx, &mut program), expected(then, Some((pw, ph))), "{heading}: maximized");
        // The parent made 500 x 400: the child stays as it was.
        set_window_pos(&ctx, &mut program, TOP, 0, 0, 0, 500, 400, 0x6);
        let at = windows.iter().position(|line| *line == "  the parent made 500 x 400:").unwrap();
        let then = windows[at..].iter().find(|line| line.starts_with("   then")).unwrap();
        assert_eq!(state(&ctx, &mut program), expected(then, Some((pw, ph))), "{heading}: the parent grown");
        // SW_RESTORE.
        program.lines.clear();
        super::capture_tests::call(&mut program, "ShowWindow", &[child, 9]);
        let at = windows.iter().position(|line| *line == "  SW_RESTORE:").unwrap();
        let step: Vec<String> = windows[at + 1..].iter().take_while(|line| !line.starts_with("   then")).map(|line| line.to_string()).collect();
        // (Windows' DefWindowProc asks a sizable window WM_GETMINMAXINFO
        // at its WM_WINDOWPOSCHANGING.)
        let without = |lines: Vec<String>| -> Vec<String> { lines.into_iter().filter(|line| !line.ends_with("WM_GETMINMAXINFO")).collect() };
        assert_eq!(without(names(&program.lines)), without(names(&step)), "{heading}: SW_RESTORE");
        let then = windows[at..].iter().find(|line| line.starts_with("   then")).unwrap();
        assert_eq!(state(&ctx, &mut program), expected(then, None), "{heading}: restored");
        // Maximized again, in the parent grown, then 100 x 80.
        let (pw, ph) = ctx.shared.borrow().gui.window(TOP).map(client_size).unwrap();
        super::capture_tests::call(&mut program, "ShowWindow", &[child, 3]);
        assert_eq!(ctx.shared.borrow().gui.window(child).map(|w| (w.x, w.y, w.width, w.height)), Some((-frame, -frame, pw + 2 * frame, ph + 2 * frame)), "{heading}");
        set_window_pos(&ctx, &mut program, child, 0, 0, 0, 100, 80, 0x6);
        let at = windows.iter().position(|line| line.starts_with("  SW_MAXIMIZE again")).unwrap();
        let then = windows[at..].iter().find(|line| line.starts_with("   then")).unwrap();
        assert!(then.contains("zoomed 1, style has WS_MAXIMIZE 1, placement show 3, normal 20 20 220 170"), "{then}");
        let w = ctx.shared.borrow().gui.window(child).cloned().unwrap();
        assert!(w.maximized && (w.x, w.y) == (-frame, -frame), "{heading}: still maximized, where it was");
        assert_eq!(w.height, 80, "{heading}");
        checked += 1;
    }
    assert_eq!(checked, 6);
}
