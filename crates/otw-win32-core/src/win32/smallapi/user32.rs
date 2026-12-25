//! USER32's small functions (#1941): the `Ex`, `Buff` and A forms of
//! functions OTW has, and queries it can answer. As Windows answered
//! `api1941.c` (testdata/api1941-windows.txt): GetClassWord(GCW_ATOM) is
//! the class's atom, an index past the class's extra bytes 0;
//! RealGetWindowClass names a window's class as GetClassName does
//! ("Static" for a STATIC, cut to what fits); GetWindowModuleFileName is
//! GetModuleFileName of the window's instance (cut to the buffer with
//! ERROR_INSUFFICIENT_BUFFER).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, ApiContext, GuestMemory};

use super::{api, forward, forward_all, set_error, whole_all};

const U32: &str = "USER32.dll";
const GCW_ATOM: i32 = -32;
const GWLP_HINSTANCE: u32 = -6i32 as u32;
/// QS_KEY | QS_MOUSEBUTTON: what GetInputState asks the queue for.
const INPUT: u32 = 0x1 | 0x4;
const ERROR_NOACCESS: u32 = 998;
const SM_XVIRTUALSCREEN: u32 = 76;
const SM_YVIRTUALSCREEN: u32 = 77;
const SM_CXVIRTUALSCREEN: u32 = 78;
const SM_CYVIRTUALSCREEN: u32 = 79;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetInputState" | "DisableProcessWindowsGhosting" | "IsWow64Message" => 0,
        "IsCharAlphaA" | "IsCharAlphaNumericA" | "IsCharLowerA" | "IsCharUpperA" | "GetPhysicalCursorPos" | "GetSystemDpiForProcess"
        | "GetClipCursor" => 1,
        "GetClassWord" | "LookupIconIdFromDirectory" | "WindowFromPhysicalPoint" => 2,
        "CharToOemBuffA" | "CharToOemBuffW" | "OemToCharBuffA" | "OemToCharBuffW" | "GetWindowModuleFileNameA"
        | "GetWindowModuleFileNameW" | "RealGetWindowClassA" | "RealGetWindowClassW" | "EnumDesktopWindows" => 3,
        "MessageBoxExA" | "MessageBoxExW" => 5,
        _ => return None,
    })
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    Some(match name {
        // (window, text, caption, type, language): the language picks the
        // buttons' text, which OTW has in one language.
        // (Every pointer handed on whole, #2028.)
        "MessageBoxExA" | "MessageBoxExW" => forward_all(ctx, memory, U32, &name.replace("Ex", ""), &whole_all(ctx, args)[..4]),
        // (source, destination, length): `length` characters, no NUL; the
        // texts whole (#2028).
        "CharToOemBuffA" | "CharToOemBuffW" | "OemToCharBuffA" | "OemToCharBuffW" => {
            let a = whole_all(ctx, args);
            let (from, to, length) = (a[0], a[1], args[2] as usize);
            let wide_in = name == "CharToOemBuffW";
            let bytes = memory.read_bytes_at(from, length * if wide_in { 2 } else { 1 }).unwrap_or_default();
            match name {
                "CharToOemBuffA" => {
                    let _ = memory.write_bytes_at(to, &unicode::ansi_to_oem(&bytes));
                }
                "CharToOemBuffW" => {
                    let units: Vec<u16> = bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
                    let _ = memory.write_bytes_at(to, &unicode::wide_to_oem(&units));
                }
                "OemToCharBuffA" => {
                    let _ = memory.write_bytes_at(to, &unicode::oem_to_ansi(&bytes));
                }
                _ => unicode::write_wide_at(memory, to, &unicode::oem_to_wide(&bytes), false),
            }
            1
        }
        // (character): the W function of the code page's character.
        "IsCharAlphaA" | "IsCharAlphaNumericA" | "IsCharLowerA" | "IsCharUpperA" => {
            let unit = unicode::cp_unit(unicode::ACP, args[0] as u8);
            let w = match name {
                "IsCharAlphaA" => "IsCharAlphaW",
                "IsCharAlphaNumericA" => "IsCharAlphaNumericW",
                "IsCharLowerA" => "IsCharLowerW",
                _ => "IsCharUpperW",
            };
            api(ctx, memory,U32, w, &[u32::from(unit)])
        }
        // (window, index)
        "GetClassWord" => match args[1] as i32 {
            GCW_ATOM => api(ctx, memory,U32, "GetClassLongW", &[args[0], GCW_ATOM as u32]) & 0xFFFF,
            index if index >= 0 => crate::win32::user::class_extra(ctx, args[0], index as u32, 2, None).unwrap_or(0) as u32,
            // (Another negative index: ERROR_INVALID_INDEX, gui2261.c.)
            _ => {
                set_error(ctx, if ctx.shared.borrow().gui.window(args[0]).is_some() { 1413 } else { 1400 });
                0
            }
        },
        // (window, buffer, size in characters)
        "GetWindowModuleFileNameA" | "GetWindowModuleFileNameW" => {
            let a = whole_all(ctx, args);
            let instance = api(ctx, memory,U32, "GetWindowLongW", &[args[0], GWLP_HINSTANCE]);
            let k = if name.ends_with('W') { "GetModuleFileNameW" } else { "GetModuleFileNameA" };
            forward_all(ctx, memory, "KERNEL32.dll", k, &[u64::from(instance), a[1], a[2]])
        }
        "RealGetWindowClassA" | "RealGetWindowClassW" => {
            let w = if name.ends_with('W') { "GetClassNameW" } else { "GetClassNameA" };
            forward_all(ctx, memory, U32, w, &whole_all(ctx, args)[..3])
        }
        "GetInputState" => u32::from(api(ctx, memory,U32, "GetQueueStatus", &[INPUT]) >> 16 != 0),
        // (directory, icon): the best image for the display's own size.
        "LookupIconIdFromDirectory" => {
            let a = whole_all(ctx, args);
            forward_all(ctx, memory, U32, "LookupIconIdFromDirectoryEx", &[a[0], a[1], 0, 0, 0])
        }
        // The cursor where the program sees it: OTW does not scale a
        // program's coordinates.
        "GetPhysicalCursorPos" => forward(ctx, memory, U32, "GetCursorPos", &args[..1]),
        // (point by value): the window there, as WindowFromPoint finds it.
        // winit's egui programs ask on each click (#2010).
        "WindowFromPhysicalPoint" => forward(ctx, memory, U32, "WindowFromPoint", &args[..2]),
        // (rect): where the cursor is confined. OTW's ClipCursor confines
        // it nowhere, so it is the whole virtual screen, as Windows
        // answers when the cursor is not confined (cursor2010.c: TRUE, the
        // last error untouched; no rectangle: FALSE, ERROR_NOACCESS).
        // winit asks on each click and focus change to know whether to
        // free it (#2010).
        "GetClipCursor" => {
            // (The RECT whole: one whose low half is 0 is no NULL, #2028.)
            let rect_at = whole_all(ctx, args)[0];
            if rect_at == 0 {
                set_error(ctx, ERROR_NOACCESS);
                return Some(0);
            }
            let mut metric = |index: u32| api(ctx, memory, U32, "GetSystemMetrics", &[index]) as i32;
            let (x, y) = (metric(SM_XVIRTUALSCREEN), metric(SM_YVIRTUALSCREEN));
            let (cx, cy) = (metric(SM_CXVIRTUALSCREEN), metric(SM_CYVIRTUALSCREEN));
            let rect: Vec<u8> = [x, y, x + cx, y + cy].iter().flat_map(|v| v.to_le_bytes()).collect();
            if memory.write_bytes_at(rect_at, &rect).is_none() {
                set_error(ctx, ERROR_NOACCESS);
                return Some(0);
            }
            1
        }
        "DisableProcessWindowsGhosting" => 0,
        // No 32-bit program sends a 64-bit one's messages through WOW64.
        "IsWow64Message" => 0,
        "GetSystemDpiForProcess" => api(ctx, memory,U32, "GetDpiForSystem", &[]),
        // (desktop, function, parameter): the one desktop's windows.
        "EnumDesktopWindows" => forward(ctx, memory, U32, "EnumWindows", &args[1..3]),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "user32_tests.rs"]
mod tests;
