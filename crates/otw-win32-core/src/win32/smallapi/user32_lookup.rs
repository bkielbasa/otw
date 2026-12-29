//! Functions programs look up with GetProcAddress and call (#2261):
//! USER32's GetCurrentInputMessageSource, GetMouseMovePointsEx,
//! LoadKeyboardLayoutEx, GetProcessDpiAwarenessInternal,
//! SetProcessDpiAwarenessInternal, GetDpiForMonitorInternal,
//! LogicalToPhysicalPointForPerMonitorDPI,
//! PhysicalToLogicalPointForPerMonitorDPI, InternalGetWindowIcon and
//! SetProcessLaunchForegroundPolicy, and GDI32's MirrorRgn. OTW lacked
//! them, so a program that found none called NULL. Each answers as
//! Windows answered `scripts/windows-oracle/gui2261b.c` (parts `input`,
//! `internal`, `dpi`, `dpiset`; Server 2025 and 2022; replayed by
//! `user32_lookup_tests` from win32/testdata/gui2261b-windows.txt). Half
//! of them are not documented: what is here is what the probe's calls
//! showed, no more.
//!
//! - GetCurrentInputMessageSource(&source): FALSE with
//!   ERROR_INVALID_PARAMETER for no place; else TRUE and
//!   IMDT_UNAVAILABLE, IMO_UNAVAILABLE (0, 0), as outside an input
//!   message and in a sent, posted or timer message. Windows says
//!   (keyboard 1, injected 2) in a SendInput key's WM_KEYDOWN and
//!   (unavailable 0, system 4) in SetCursorPos's WM_MOUSEMOVE; OTW does
//!   not tell a message's source yet, so those are (0, 0) too.
//! - GetMouseMovePointsEx(size, &point, &points, count, resolution): -1
//!   always but for a point in the history. A size other than a
//!   MOUSEMOVEPOINT's or a count outside 0..=64: ERROR_INVALID_PARAMETER;
//!   then no point given: ERROR_NOACCESS; then no place for the points
//!   and a count above 0: ERROR_NOACCESS; a point not in the history
//!   (any resolution): ERROR_POINT_NOT_FOUND. A 32-bit program's last
//!   error is left as it was by the first two. OTW's history is the
//!   cursor's place now: asked for it, one point is given.
//! - LoadKeyboardLayoutEx(layout, name, flags): NULL, the last error
//!   left, for no layout or a value that is none loaded; else what
//!   LoadKeyboardLayout(name, flags) gives. (Windows replaces the layout
//!   given by the one named; OTW loads the one named beside it.)
//! - GetProcessDpiAwarenessInternal(process, &value): TRUE and the
//!   awareness (0 unaware, 1 system, 2 per monitor) for NULL, the
//!   pseudo handle or a handle to a process; else FALSE, the value -1,
//!   ERROR_INVALID_PARAMETER.
//! - SetProcessDpiAwarenessInternal(value): TRUE the first time for 0, 1
//!   or 2; FALSE with ERROR_ACCESS_DENIED once it is set (the same value
//!   too); FALSE with ERROR_INVALID_PARAMETER for another value, which
//!   sets nothing.
//! - GetDpiForMonitorInternal(monitor, type, &x, &y): FALSE with
//!   ERROR_BAD_ARGUMENTS for a type above 2, checked first; then
//!   ERROR_INVALID_HANDLE for no monitor; then ERROR_INVALID_ADDRESS for
//!   no place for x or y; the raw DPI (type 2) FALSE with
//!   ERROR_NOT_SUPPORTED and 0 for both (the runners' display has no
//!   size, nor has OTW's); else TRUE and the DPI.
//! - LogicalToPhysicalPointForPerMonitorDPI and
//!   PhysicalToLogicalPointForPerMonitorDPI(window, &point): FALSE with
//!   ERROR_INVALID_WINDOW_HANDLE for a value that is no window (NULL is
//!   allowed); FALSE, the last error left, for a point off the screen;
//!   else TRUE, the point as it was (OTW's windows are not scaled apart
//!   from their monitor).
//! - MirrorRgn(window, region): FALSE with ERROR_INVALID_HANDLE for what
//!   is no region; else TRUE and every x of the region mirrored in the
//!   window's client width (x becomes width - x; a 10..50 rectangle in a
//!   200 wide window 150..190, twice gives it back). No window, or a
//!   value that is none: TRUE all the same, the last error
//!   ERROR_INVALID_WINDOW_HANDLE; for NULL the region is mirrored about
//!   0, for a value that is no window it is left as it was.
//! - InternalGetWindowIcon(window, type): NULL with
//!   ERROR_INVALID_PARAMETER for a type above ICON_SMALL2 (2), with
//!   ERROR_INVALID_WINDOW_HANDLE for no window; else a new icon, the
//!   caller's to destroy: a copy of the window's icon of that type, its
//!   class's, or the application icon (never the handle the window was
//!   given).
//! - SetProcessLaunchForegroundPolicy(process id, flags): FALSE: with
//!   ERROR_ACCESS_DENIED for the calling process and flags 0 to 2,
//!   ERROR_INVALID_PARAMETER otherwise (the runners granted nothing).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{
    gdi::GdiObject,
    gfx::{Rect, Region},
    ApiContext, GuestMemory, GuestMemoryAt,
};

use super::{api, release, scratch, set_error, whole};

const U32: &str = "USER32.dll";
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_NOT_SUPPORTED: u32 = 50;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_BAD_ARGUMENTS: u32 = 160;
const ERROR_INVALID_ADDRESS: u32 = 487;
const ERROR_NOACCESS: u32 = 998;
const ERROR_POINT_NOT_FOUND: u32 = 1171;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;
/// The one monitor's handle (`user32_monitor`).
const MONITOR: u64 = 0x0001_0001;
const WM_GETICON: u32 = 0x007F;
const GCLP_HICON: u32 = -14i32 as u32;
const GCLP_HICONSM: u32 = -34i32 as u32;
const IDI_APPLICATION: u32 = 32512;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetCurrentInputMessageSource" | "SetProcessDpiAwarenessInternal" => 1,
        "GetProcessDpiAwarenessInternal"
        | "LogicalToPhysicalPointForPerMonitorDPI"
        | "PhysicalToLogicalPointForPerMonitorDPI"
        | "MirrorRgn"
        | "InternalGetWindowIcon"
        | "SetProcessLaunchForegroundPolicy" => 2,
        "LoadKeyboardLayoutEx" => 3,
        "GetDpiForMonitorInternal" => 4,
        "GetMouseMovePointsEx" => 5,
        _ => return None,
    })
}

/// GetMouseMovePointsEx's check of its arguments, before the history is
/// looked at: the error it fails with and whether a 32-bit program's
/// last error is set by it too. `size` against a MOUSEMOVEPOINT's
/// `point_size`.
pub fn move_points_check(size: u32, point_size: u32, point: u64, points: u64, count: i32) -> Option<(u32, bool)> {
    if size != point_size || !(0..=64).contains(&count) {
        return Some((ERROR_INVALID_PARAMETER, false));
    }
    if point == 0 {
        return Some((ERROR_NOACCESS, false));
    }
    if points == 0 && count > 0 {
        return Some((ERROR_NOACCESS, true));
    }
    None
}

/// GetDpiForMonitorInternal's check: the error it fails with, or None
/// when it gives the DPI.
pub fn monitor_dpi_check(monitor: u64, kind: u32, x: u64, y: u64) -> Option<u32> {
    if kind > 2 {
        Some(ERROR_BAD_ARGUMENTS)
    } else if monitor != MONITOR {
        Some(ERROR_INVALID_HANDLE)
    } else if x == 0 || y == 0 {
        Some(ERROR_INVALID_ADDRESS)
    } else if kind == 2 {
        Some(ERROR_NOT_SUPPORTED)
    } else {
        None
    }
}

/// `region` with every x mirrored in `width`.
pub fn mirrored(region: &Region, width: i32) -> Region {
    region
        .rects
        .iter()
        .filter(|r| !r.is_empty())
        .fold(Region::empty(), |all, r| all.union_rect(&Rect::new(width - r.right, r.top, width - r.left, r.bottom)))
}

/// SetProcessDpiAwarenessInternal's answer from SetProcessDpiAwareness's
/// HRESULT: TRUE, or FALSE and the error.
pub fn awareness_set(hresult: u32) -> Result<(), u32> {
    match hresult {
        0 => Ok(()),
        crate::win32::dpi::E_INVALIDARG => Err(ERROR_INVALID_PARAMETER),
        _ => Err(ERROR_ACCESS_DENIED),
    }
}

fn is_window(ctx: &ApiContext, hwnd: u32) -> bool {
    ctx.shared.borrow().gui.window(hwnd).is_some()
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    let fail = |code: u32| {
        set_error(ctx, code);
        0
    };
    Some(match name {
        "GetCurrentInputMessageSource" => {
            let out = whole(ctx, args, 0);
            if out == 0 {
                return Some(fail(ERROR_INVALID_PARAMETER));
            }
            // INPUT_MESSAGE_SOURCE: deviceType, originId.
            let _ = memory.write_bytes_at(out, &[0; 8]);
            1
        }
        // (size, &point, &points, count, resolution)
        "GetMouseMovePointsEx" => {
            let (point, points) = (whole(ctx, args, 1), whole(ctx, args, 2));
            let wide = memory.ptr_size() == 8;
            let point_size = if wide { 24 } else { 16 };
            let count = args[3] as i32;
            if let Some((error, always)) = move_points_check(args[0], point_size, point, points, count) {
                if wide || always {
                    set_error(ctx, error);
                }
                return Some(u32::MAX);
            }
            // The history: where the cursor is now. (Display points
            // are compared by their low 16 bits.)
            let (x, y) = ctx.shared.borrow().gui.cursor;
            let asked = (memory.read_u32_at(point).unwrap_or(0), memory.read_u32_at(point + 4).unwrap_or(0));
            if asked.0 & 0xFFFF != x as u32 & 0xFFFF || asked.1 & 0xFFFF != y as u32 & 0xFFFF {
                set_error(ctx, ERROR_POINT_NOT_FOUND);
                return Some(u32::MAX);
            }
            if count == 0 {
                return Some(0);
            }
            let time = api(ctx, memory, "KERNEL32.dll", "GetTickCount", &[]);
            let _ = memory.write_bytes_at(points, &vec![0; point_size as usize]);
            let _ = memory.write_u32_at(points, x as u32);
            let _ = memory.write_u32_at(points + 4, y as u32);
            let _ = memory.write_u32_at(points + 8, time);
            1
        }
        // (layout, name, flags)
        "LoadKeyboardLayoutEx" => {
            if args[0] == 0 {
                return Some(0);
            }
            let list = scratch(ctx, memory, 64 * 8);
            let loaded = api(ctx, memory, U32, "GetKeyboardLayoutList", &[64, list]);
            let ptr = u64::from(memory.ptr_size());
            let known = (0..u64::from(loaded.min(64))).any(|i| memory.read_u32_at(u64::from(list) + i * ptr) == Some(args[0]));
            release(ctx, list);
            if !known {
                return Some(0);
            }
            super::api_whole(ctx, memory, U32, "LoadKeyboardLayoutW", &[whole(ctx, args, 1), u64::from(args[2])])
        }
        // (process, &value)
        "GetProcessDpiAwarenessInternal" => {
            let out = whole(ctx, args, 1);
            let process = args[0];
            let ours = process == 0 || process == u32::MAX || api(ctx, memory, "KERNEL32.dll", "GetProcessId", &[process]) != 0;
            if !ours {
                let _ = memory.write_u32_at(out, u32::MAX);
                return Some(fail(ERROR_INVALID_PARAMETER));
            }
            let context = crate::win32::dpi::thread_context(&ctx.shared.borrow(), memory.current_thread());
            let _ = memory.write_u32_at(out, crate::win32::dpi::awareness_of(context));
            1
        }
        "SetProcessDpiAwarenessInternal" => match awareness_set(api(ctx, memory, "SHCORE.dll", "SetProcessDpiAwareness", &[args[0]])) {
            Ok(()) => 1,
            Err(code) => fail(code),
        },
        // (monitor, type, &x, &y)
        "GetDpiForMonitorInternal" => {
            let (x, y) = (whole(ctx, args, 2), whole(ctx, args, 3));
            match monitor_dpi_check(u64::from(args[0]), args[1], x, y) {
                Some(code) => {
                    if code == ERROR_NOT_SUPPORTED {
                        let _ = memory.write_u32_at(x, 0);
                        let _ = memory.write_u32_at(y, 0);
                    }
                    fail(code)
                }
                None => {
                    let dpi = crate::win32::dpi::thread_dpi(&ctx.shared.borrow(), memory.current_thread());
                    let _ = memory.write_u32_at(x, dpi);
                    let _ = memory.write_u32_at(y, dpi);
                    1
                }
            }
        }
        // (window, &point)
        "LogicalToPhysicalPointForPerMonitorDPI" | "PhysicalToLogicalPointForPerMonitorDPI" => {
            if args[0] != 0 && !is_window(ctx, args[0]) {
                return Some(fail(ERROR_INVALID_WINDOW_HANDLE));
            }
            let at = whole(ctx, args, 1);
            let (x, y) = (memory.read_u32_at(at).unwrap_or(0) as i32, memory.read_u32_at(at + 4).unwrap_or(0) as i32);
            let (width, height) = ctx.shared.borrow().gui.screen;
            u32::from((0..width).contains(&x) && (0..height).contains(&y))
        }
        // (window, region)
        "MirrorRgn" => {
            let found = match ctx.shared.borrow().gdi.objects.get(&args[1]) {
                Some(GdiObject::Region(region)) => Some(region.clone()),
                _ => None,
            };
            let Some(region) = found else { return Some(fail(ERROR_INVALID_HANDLE)) };
            let width = if is_window(ctx, args[0]) {
                let rect = scratch(ctx, memory, 16);
                api(ctx, memory, U32, "GetClientRect", &[args[0], rect]); // guard: values (a window: 32 bits on Windows too)
                let width = memory.read_u32(rect + 8).unwrap_or(0) as i32;
                release(ctx, rect);
                width
            } else {
                set_error(ctx, ERROR_INVALID_WINDOW_HANDLE);
                if args[0] != 0 {
                    return Some(1);
                }
                0
            };
            let turned = mirrored(&region, width);
            if let Some(GdiObject::Region(region)) = ctx.shared.borrow_mut().gdi.objects.get_mut(&args[1]) {
                *region = turned;
            }
            1
        }
        // (window, type)
        "InternalGetWindowIcon" => {
            if args[1] > 2 {
                return Some(fail(ERROR_INVALID_PARAMETER));
            }
            if !is_window(ctx, args[0]) {
                return Some(fail(ERROR_INVALID_WINDOW_HANDLE));
            }
            let class_index = if args[1] == 1 { GCLP_HICON } else { GCLP_HICONSM };
            let mut icon = api(ctx, memory, U32, "DefWindowProcW", &[args[0], WM_GETICON, args[1], 0]); // guard: values (a window: 32 bits on Windows too; the type, 0 to 2)
            for index in [class_index, GCLP_HICON] {
                if icon == 0 {
                    icon = api(ctx, memory, U32, "GetClassLongPtrW", &[args[0], index]);
                }
            }
            if icon == 0 {
                icon = api(ctx, memory, U32, "LoadIconW", &[0, IDI_APPLICATION]);
            }
            api(ctx, memory, U32, "CopyIcon", &[icon])
        }
        // (process id, flags)
        "SetProcessLaunchForegroundPolicy" => {
            let own = api(ctx, memory, "KERNEL32.dll", "GetCurrentProcessId", &[]);
            fail(if args[0] == own && args[0] != 0 && args[1] <= 2 { ERROR_ACCESS_DENIED } else { ERROR_INVALID_PARAMETER })
        }
        _ => return None,
    })
}
