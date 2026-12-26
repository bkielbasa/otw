//! The functions programs look up by name against Windows' answers to
//! `gui2261b.c`'s `lookup` parts (win32/testdata/gui2261b-windows.txt),
//! as a 32-bit and a 64-bit program call them.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::user32_lookup::{awareness_set, mirrored, monitor_dpi_check, move_points_check};
use crate::win32::gui2261b_lines::{api, both, c_hex, error_after, windows, windows_for, Sparse};
use crate::win32::{
    gdi::GdiObject,
    gfx::{Rect, Region},
    ApiContext, GuestMemory,
};

const U32: &str = "USER32.dll";
const G32: &str = "GDI32.dll";
const WS_POPUP: u32 = 0x8000_0000;
const WINDOW: u32 = 0x0002_2610;
const NO_WINDOW: u32 = 0x00AB_CDE0;
const IN: u32 = 0x2000;
const OUT: u32 = 0x3000;
const UNTOUCHED: u32 = 0xDEAD_BEEF;

/// A 200 by 100 window without a frame, as the probe's client area.
fn window(ctx: &ApiContext) {
    let mut shared = ctx.shared.borrow_mut();
    shared.gui.classes.push(crate::win32::GuestClass { name: "gui2261b".into(), atom: 0xC0DE, ..Default::default() });
    shared.gui.windows.push(crate::win32::GuestWindow { hwnd: WINDOW, class: "gui2261b".into(), x: 20, y: 20, width: 200, height: 100, style: WS_POPUP, ..Default::default() });
}

fn region(ctx: &ApiContext, rects: &[[i32; 4]]) -> u32 {
    let region = rects.iter().fold(Region::empty(), |all, r| all.union_rect(&Rect::new(r[0], r[1], r[2], r[3])));
    ctx.shared.borrow_mut().gdi.insert(GdiObject::Region(region))
}

/// A region as the probe prints it: GetRgnBox's kind and box.
fn boxed(ctx: &ApiContext, m: &mut Sparse, region: u32) -> String {
    let kind = api(ctx, m, G32, "GetRgnBox", &[region, OUT]);
    let at = |m: &mut Sparse, i: u32| m.read_u32(OUT + i * 4).unwrap() as i32;
    format!("kind={kind} box={},{},{},{}", at(m, 0), at(m, 1), at(m, 2), at(m, 3))
}

fn truth(ctx: &ApiContext, m: &mut Sparse, dll: &str, name: &str, args: &[u32], hex: bool) -> String {
    let (ok, error) = error_after(ctx, || api(ctx, m, dll, name, args));
    format!("ok={ok} err={}", if hex { c_hex(error) } else { error.to_string() })
}

#[test]
fn the_input_message_source_is_unavailable_outside_input() {
    for (ctx, mut m) in both() {
        let _ = m.write_bytes(OUT, &[0x5A; 8]);
        let line = truth(&ctx, &mut m, U32, "GetCurrentInputMessageSource", &[OUT], false);
        assert_eq!(format!("{line} deviceType={} originId={}", m.read_u32(OUT).unwrap(), m.read_u32(OUT + 4).unwrap()), windows("lookup GetCurrentInputMessageSource outside a message"));
        assert_eq!(truth(&ctx, &mut m, U32, "GetCurrentInputMessageSource", &[0], false), windows("lookup GetCurrentInputMessageSource NULL"));
    }
}

#[test]
fn mouse_move_points_checks_its_arguments_in_windows_order() {
    for (ctx, mut m) in both() {
        let size = if m.1 == 8 { 24 } else { 16 };
        ctx.shared.borrow_mut().gui.cursor = (300, 200);
        let _ = m.write_bytes(IN, &[0; 24]);
        let _ = m.write_u32(IN, 7);
        let _ = m.write_u32(IN + 4, 9);
        let mut ask = |case: &str, args: [u32; 5]| {
            let (ret, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "GetMouseMovePointsEx", &args));
            assert_eq!(format!("ret={} err={error}", ret as i32), windows_for(m.1, &format!("lookup GetMouseMovePointsEx {case}")), "{case} ({} bytes a pointer)", m.1);
        };
        ask("a point never seen", [size, IN, OUT, 1, 1]);
        ask("size 0", [0, IN, OUT, 1, 1]);
        ask("size one more", [size + 1, IN, OUT, 1, 1]);
        ask("NULL in", [size, 0, OUT, 1, 1]);
        ask("NULL out", [size, IN, 0, 1, 1]);
        ask("NULL out, count 0", [size, IN, 0, 0, 1]);
        ask("count -1", [size, IN, OUT, u32::MAX, 1]);
        ask("count 65", [size, IN, OUT, 65, 1]);
        ask("size wrong and NULL in", [size - 1, 0, OUT, 1, 1]);
        ask("count -1 and NULL in", [size, 0, OUT, u32::MAX, 1]);
        // The cursor's place is in the history.
        let _ = m.write_u32(IN, 300);
        let _ = m.write_u32(IN + 4, 200);
        let (found, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "GetMouseMovePointsEx", &[size, IN, OUT, 1, 1]));
        assert_eq!(format!("found={} err={error}", u32::from(found as i32 > 0)), windows("lookup GetMouseMovePointsEx the cursor's place after SetCursorPos"));
        assert_eq!((m.read_u32(OUT).unwrap(), m.read_u32(OUT + 4).unwrap()), (300, 200));
    }
    // The order itself.
    assert_eq!(move_points_check(16, 16, 1, 1, 64), None);
    assert_eq!(move_points_check(16, 16, 0, 0, 65), Some((87, false)));
    assert_eq!(move_points_check(16, 16, 0, 0, 1), Some((998, false)));
    assert_eq!(move_points_check(16, 16, 1, 0, 1), Some((998, true)));
    assert_eq!(move_points_check(16, 16, 1, 0, 0), None);
}

#[test]
fn load_keyboard_layout_ex_wants_a_loaded_layout() {
    for (ctx, mut m) in both() {
        let current = api(&ctx, &mut m, U32, "GetKeyboardLayout", &[0]);
        assert_ne!(current, 0);
        // (The name: the current layout's, as the probe's 00000409 was.)
        assert_eq!(api(&ctx, &mut m, U32, "GetKeyboardLayoutNameW", &[IN]), 1);
        let mut ask = |layout: u32| {
            let (got, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "LoadKeyboardLayoutEx", &[layout, IN, 0]));
            format!("{} err={error}", if got == 0 { "NULL" } else if got == current { "the current layout" } else { "another layout" })
        };
        assert_eq!(ask(0), windows("lookup LoadKeyboardLayoutEx NULL layout, 00000409"));
        assert_eq!(ask(0x1234_5678), windows("lookup LoadKeyboardLayoutEx a value that is no layout, 00000409"));
        assert_eq!(ask(current), windows("lookup LoadKeyboardLayoutEx the current layout, its name"));
    }
}

#[test]
fn mirror_rgn_mirrors_in_the_windows_client_width() {
    for (ctx, mut m) in both() {
        window(&ctx);
        const CASE: &str = "lookup MirrorRgn";
        let one = region(&ctx, &[[10, 10, 50, 40]]);
        assert_eq!(api(&ctx, &mut m, G32, "MirrorRgn", &[WINDOW, one]), 1);
        assert_eq!(boxed(&ctx, &mut m, one), windows(&format!("{CASE} a rectangle in a 200 wide window, after")));
        assert_eq!(api(&ctx, &mut m, G32, "MirrorRgn", &[WINDOW, one]), 1);
        assert_eq!(boxed(&ctx, &mut m, one), windows(&format!("{CASE} the same again, after")));
        // (The probe's two rectangles: 0..130 by 0..30 and 100..130 by 30..60.)
        let two = region(&ctx, &[[0, 0, 130, 30], [100, 30, 130, 60]]);
        assert_eq!(api(&ctx, &mut m, G32, "MirrorRgn", &[WINDOW, two]), 1);
        assert_eq!(boxed(&ctx, &mut m, two), windows(&format!("{CASE} two rectangles, after")));
        // No window: mirrored about 0; a value that is none: left.
        assert_eq!(truth(&ctx, &mut m, G32, "MirrorRgn", &[0, one], true), windows(&format!("{CASE} no window")));
        assert_eq!(boxed(&ctx, &mut m, one), windows(&format!("{CASE} no window, after")));
        let kept = region(&ctx, &[[10, 10, 50, 40]]);
        assert_eq!(truth(&ctx, &mut m, G32, "MirrorRgn", &[NO_WINDOW, kept], true), windows(&format!("{CASE} a value that is no window")));
        assert_eq!(boxed(&ctx, &mut m, kept), windows(&format!("{CASE} a value that is no window, after")));
        // What is no region.
        assert_eq!(truth(&ctx, &mut m, G32, "MirrorRgn", &[WINDOW, 0], true), windows(&format!("{CASE} no region")));
        let brush = api(&ctx, &mut m, G32, "CreateSolidBrush", &[0x00FF_00FF]);
        assert_eq!(truth(&ctx, &mut m, G32, "MirrorRgn", &[WINDOW, brush], true), windows(&format!("{CASE} a brush for the region")));
    }
    let turned = mirrored(&Region::from_rect(Rect::new(10, 10, 50, 40)), 200);
    assert_eq!(turned.bounds(), Rect::new(150, 10, 190, 40));
    assert!(mirrored(&Region::empty(), 200).is_empty());
}

#[test]
fn the_window_icon_and_the_foreground_policy_answer_as_measured() {
    for (ctx, mut m) in both() {
        window(&ctx);
        let mut icon = |window: u32, kind: u32, hex: bool| {
            let (got, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "InternalGetWindowIcon", &[window, kind]));
            format!("{} err={}", if got == 0 { "NULL" } else { "another icon" }, if hex { c_hex(error) } else { error.to_string() })
        };
        assert_eq!(icon(WINDOW, 0, false), windows("lookup InternalGetWindowIcon a window with no icon, type 0"));
        assert_eq!(icon(WINDOW, 3, true), windows("lookup InternalGetWindowIcon a window with no icon, type 3"));
        assert_eq!(icon(0, 0, false), windows("lookup InternalGetWindowIcon no window"));
        const CASE: &str = "lookup SetProcessLaunchForegroundPolicy";
        let drawn = crate::win32::tid::next_id();
        ctx.shared.borrow_mut().pid = drawn;
        let own = api(&ctx, &mut m, "KERNEL32.dll", "GetCurrentProcessId", &[]);
        assert_eq!(own, drawn);
        for flags in [0, 2, 3] {
            assert_eq!(truth(&ctx, &mut m, U32, "SetProcessLaunchForegroundPolicy", &[own, flags], false), windows(&format!("{CASE} own process, {flags}")));
        }
        assert_eq!(truth(&ctx, &mut m, U32, "SetProcessLaunchForegroundPolicy", &[0, 0], false), windows(&format!("{CASE} process 0, 0")));
    }
}

#[test]
fn the_dpi_functions_answer_as_measured() {
    for (ctx, mut m) in both() {
        window(&ctx);
        // (The one monitor's handle, `user32_monitor`.)
        let monitor = 0x0001_0001;
        const DPI: &str = "lookup GetDpiForMonitorInternal";
        let mut dpi = |monitor: u32, kind: u32, x: u32, y: u32, case: &str, values: bool, hex: bool| {
            let _ = m.write_u32(OUT, UNTOUCHED);
            let _ = m.write_u32(OUT + 4, UNTOUCHED);
            let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, "GetDpiForMonitorInternal", &[monitor, kind, x, y]));
            let error = if hex { c_hex(error) } else { error.to_string() };
            let line = if values { format!("ok={ok} x={} y={} err={error}", m.read_u32(OUT).unwrap() as i32, m.read_u32(OUT + 4).unwrap() as i32) } else { format!("ok={ok} err={error}") };
            assert_eq!(line, windows(&format!("{DPI} {case}")), "{case}");
        };
        dpi(monitor, 0, OUT, OUT + 4, "the primary monitor, type 0", true, false);
        dpi(monitor, 2, OUT, OUT + 4, "the primary monitor, type 2", true, false);
        dpi(monitor, 3, OUT, OUT + 4, "the primary monitor, type 3", true, false);
        dpi(0, 0, OUT, OUT + 4, "no monitor", true, false);
        dpi(0, 3, OUT, OUT + 4, "no monitor, type 3", false, false);
        dpi(0, 0, 0, OUT + 4, "no place for x, no monitor", false, true);
        dpi(monitor, 0, 0, OUT + 4, "no place for x", false, true);
        dpi(monitor, 0, OUT, 0, "no place for y", false, true);
        // The points of a window that is not scaled apart: as they were.
        const POINT: &str = "lookup LogicalToPhysicalPointForPerMonitorDPI";
        for name in ["LogicalToPhysicalPointForPerMonitorDPI", "PhysicalToLogicalPointForPerMonitorDPI"] {
            let mut point = |window: u32, x: i32, y: i32| {
                let _ = m.write_u32(IN, x as u32);
                let _ = m.write_u32(IN + 4, y as u32);
                let (ok, error) = error_after(&ctx, || api(&ctx, &mut m, U32, name, &[window, IN]));
                format!("ok={ok} point={},{} err={error}", m.read_u32(IN).unwrap() as i32, m.read_u32(IN + 4).unwrap() as i32)
            };
            assert_eq!(point(WINDOW, 30, 40), windows(&format!("{POINT} a window")));
            assert_eq!(point(0, 30, 40), windows(&format!("{POINT} no window")));
            assert_eq!(point(NO_WINDOW, 30, 40), windows(&format!("{POINT} a value that is no window")));
            assert_eq!(point(WINDOW, -5000, 90000), windows(&format!("{POINT} a window, a point off the screen")));
        }
    }
    assert_eq!(monitor_dpi_check(0, 3, 0, 0), Some(160));
    assert_eq!(monitor_dpi_check(0x0001_0001, 1, 1, 1), None);
}

#[test]
fn the_process_awareness_is_set_once() {
    const GET: &str = "lookup GetProcessDpiAwarenessInternal";
    const SET: &str = "lookup SetProcessDpiAwarenessInternal";
    for (first, second, cases) in [(1, 2, ["first 1", "2 after 1"]), (1, 1, ["first 1", "1 after 1"]), (3, 1, ["first 3", "1 after 3"])] {
        for (ctx, mut m) in both() {
            let get = |m: &mut Sparse, process: u32, hex: bool| {
                let _ = m.write_u32(OUT, UNTOUCHED);
                let (ok, error) = error_after(&ctx, || api(&ctx, m, U32, "GetProcessDpiAwarenessInternal", &[process, OUT]));
                format!("ok={ok} value={} err={}", m.read_u32(OUT).unwrap(), if hex { c_hex(error) } else { error.to_string() })
            };
            assert_eq!(get(&mut m, 0, false), windows(&format!("{GET} NULL")));
            assert_eq!(get(&mut m, NO_WINDOW, true), windows(&format!("{GET} a value that is no handle")));
            assert_eq!(truth(&ctx, &mut m, U32, "SetProcessDpiAwarenessInternal", &[first], false), windows(&format!("{SET} {}", cases[0])));
            if first == 1 {
                assert_eq!(get(&mut m, 0, false), windows(&format!("{GET} after the first 1")));
            }
            assert_eq!(truth(&ctx, &mut m, U32, "SetProcessDpiAwarenessInternal", &[second], false), windows(&format!("{SET} {}", cases[1])));
        }
    }
    assert_eq!(awareness_set(0), Ok(()));
    assert_eq!(awareness_set(crate::win32::dpi::E_INVALIDARG), Err(87));
    assert_eq!(awareness_set(0x8007_0005), Err(5));
}
