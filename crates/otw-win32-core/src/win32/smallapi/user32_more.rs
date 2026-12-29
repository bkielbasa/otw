//! USER32's PackDDElParam, FreeDDElParam, DdeCmpStringHandles,
//! DdeQueryConvInfo, GetListBoxInfo, OemKeyScan, the four
//! BroadcastSystemMessage functions, and IMM32's ImmDisableIME and
//! ImmSetCompositionStringA (#2261), as Windows answered `gui2261.c`
//! (testdata/gui2261-windows-x64.txt):
//!
//! - PackDDElParam and FreeDDElParam: `user::ddepack`.
//! - DdeCmpStringHandles: -1, 0 or 1 by the two handles' values (a NULL
//!   one is below every other); the same text in another case has the
//!   same handle. DdeQueryConvInfo of no conversation: 0.
//! - GetListBoxInfo: a multi-column list box's items in a column (its
//!   client height by its item height, at least 1, whatever it holds);
//!   any other list box's count of items; 0 for a window that is no list
//!   box or no window, the last error left.
//! - OemKeyScan(OEM character): the scan code of the key that types it
//!   and, in the high word, the shift state (1 Shift, 2 Ctrl), as
//!   VkKeyScan and MapVirtualKey give them for the character; -1 where no
//!   key types it and for the OEM code page's pictures at 0x01-0x1F.
//!   Only the low byte is read.
//! - BroadcastSystemMessage: 0 with ERROR_INVALID_PARAMETER for flags or
//!   recipients it does not know and for a BSMINFO of another size; -1
//!   when the recipients name no applications; no recipients (NULL or
//!   BSM_ALLCOMPONENTS) are all, written back as 0xF. BSF_QUERY stops at
//!   the first window that answers BROADCAST_QUERY_DENY: 0, the window
//!   in the BSMINFO. BSF_IGNORECURRENTTASK leaves the caller's windows
//!   out. Else 1. The runner's desktop refused the probe's sends
//!   (ERROR_ACCESS_DENIED from a window of another program), so "1 when
//!   nobody refuses" is what its WM_NULL and posted cases show.
//!   As Windows answered `tell2438.c` (testdata/tell2438-windows.txt,
//!   #2438): the message goes to every top-level window of every
//!   process, another process's first; BSF_POSTMESSAGE posts it,
//!   BSF_SENDNOTIFYMESSAGE sends it without waiting, any other flags
//!   send it and wait; a query is waited for whatever else is asked.
//! - SetWindowsHook(kind, procedure): a hook of the calling thread's, as
//!   SetWindowsHookEx with no module makes it; what comes back is the
//!   handle of the hook of that kind the thread had before (NULL for the
//!   first), and -1 when it is refused (the last error
//!   SetWindowsHookEx's). UnhookWindowsHook(kind, procedure): TRUE and
//!   that hook gone; FALSE with ERROR_HOOK_NOT_INSTALLED when the thread
//!   has no such hook.
//! - ImmDisableIME: TRUE for the calling thread, 0 and -1 (every
//!   thread); FALSE for a thread there is not.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use crate::win32::{unicode, user::ddepack, ApiContext, GuestMemory};

use super::{api, api_whole, set_error, whole_all};

const U32: &str = "USER32.dll";
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_HOOK_NOT_INSTALLED: u32 = 1431;
const LBS_MULTICOLUMN: u32 = 0x0200;
const LB_GETCOUNT: u32 = 0x018B;
const LB_GETITEMHEIGHT: u32 = 0x01A1;
/// Every BSF_ flag there is.
const BSF_KNOWN: u32 = 0x7FF;
const BSF_QUERY: u32 = 0x1;
const BSF_IGNORECURRENTTASK: u32 = 0x2;
const BSF_POSTMESSAGE: u32 = 0x10;
const BSF_SENDNOTIFYMESSAGE: u32 = 0x100;/// Every BSM_ recipient there is, and the applications among them.
const BSM_KNOWN: u32 = 0x1F;
const BSM_APPLICATIONS: u32 = 0x8;
const BSM_EVERYONE: u32 = 0xF;
const BROADCAST_QUERY_DENY: u32 = 0x424D_5144;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GetListBoxInfo" | "OemKeyScan" | "ImmDisableIME" => 1,
        "DdeCmpStringHandles" | "FreeDDElParam" | "SetWindowsHookA" | "SetWindowsHookW" | "UnhookWindowsHook" => 2,
        "PackDDElParam" | "DdeQueryConvInfo" => 3,
        "BroadcastSystemMessageA" | "BroadcastSystemMessageW" => 5,
        "BroadcastSystemMessageExA" | "BroadcastSystemMessageExW" | "ImmSetCompositionStringA" => 6,
        _ => return None,
    })
}

/// OemKeyScan's answer for a character VkKeyScan gives `vk_and_shift`
/// for and whose key's scan code is `scan`.
pub fn oem_key(vk_and_shift: u32, scan: u32) -> u32 {
    if vk_and_shift & 0xFFFF == 0xFFFF {
        return u32::MAX;
    }
    (scan & 0xFFFF) | ((vk_and_shift >> 8) & 0xFF) << 16
}

/// BroadcastSystemMessage's check of its flags and recipients: the
/// answer when it sends nothing (0 with ERROR_INVALID_PARAMETER set, or
/// -1), else the recipients to write back.
pub fn broadcast_check(flags: u32, recipients: Option<u32>) -> Result<u32, (u32, Option<u32>)> {
    let named = recipients.unwrap_or(0);
    if flags & !BSF_KNOWN != 0 || named & !BSM_KNOWN != 0 {
        return Err((0, Some(ERROR_INVALID_PARAMETER)));
    }
    if named == 0 {
        return Ok(BSM_EVERYONE);
    }
    if named & BSM_APPLICATIONS == 0 {
        return Err((u32::MAX, None));
    }
    Ok(named)
}

/// The items in a column of a multi-column list box whose client area is
/// `height` high and whose items are `item` high.
pub fn per_column(height: i32, item: u32) -> u32 {
    (height.max(0) as u32 / item.max(1)).max(1)
}

/// A BSMINFO's size and where its window is.
fn bsm_info(pointer: u32) -> (u32, u64) {
    if pointer == 8 { (32, 16) } else { (20, 8) }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, args: &[u32]) -> Option<u32> {
    arg_count(name)?;
    Some(match name {
        // (message, low, high)
        "PackDDElParam" => {
            let a = whole_all(ctx, args);
            let lparam = ddepack::pack(ctx, memory, args[0], a[1], a[2]);
            crate::win32::x64::give_back(ctx, lparam)
        }
        // (message, lParam)
        "FreeDDElParam" => {
            let a = whole_all(ctx, args);
            ddepack::free(ctx, memory, args[0], a[1]);
            1
        }
        "DdeCmpStringHandles" => {
            let a = whole_all(ctx, args);
            match a[0].cmp(&a[1]) {
                core::cmp::Ordering::Less => u32::MAX,
                core::cmp::Ordering::Equal => 0,
                core::cmp::Ordering::Greater => 1,
            }
        }
        // (conversation, transaction, CONVINFO out): OTW's DDEML makes
        // no conversations.
        "DdeQueryConvInfo" => 0,
        "GetListBoxInfo" => {
            let style = {
                let shared = ctx.shared.borrow();
                let Some(window) = shared.gui.window(args[0]) else { return Some(0) };
                if !window.class.eq_ignore_ascii_case("LISTBOX") && !window.class.eq_ignore_ascii_case("ComboLBox") {
                    return Some(0);
                }
                window.style
            };
            if style & LBS_MULTICOLUMN == 0 {
                return Some(api(ctx, memory, U32, "SendMessageW", &[args[0], LB_GETCOUNT, 0, 0])); // guard: values (a window: 32 bits on Windows too)
            }
            let item = api(ctx, memory, U32, "SendMessageW", &[args[0], LB_GETITEMHEIGHT, 0, 0]).max(1); // guard: values (the window)
            let scratch = crate::win32::user::scratch(ctx, 16);
            if scratch == 0 {
                return Some(0);
            }
            api(ctx, memory, U32, "GetClientRect", &[args[0], scratch]); // guard: values (the window)
            let height = memory.read_u32(scratch + 12).unwrap_or(0) as i32;
            crate::win32::user::free_scratch(ctx, scratch);
            per_column(height, item)
        }
        "OemKeyScan" => {
            let oem = args[0] as u8;
            if (0x01..=0x1F).contains(&oem) {
                return Some(u32::MAX);
            }
            let unit = unicode::oem_to_wide(&[oem]).first().copied().unwrap_or(0);
            let layout = crate::win32::kbdapi::layout(ctx);
            // (NUL is Ctrl with the key of '@', shifted as '@' is.)
            let key = if unit == 0 {
                let at = crate::win32::kbdapi::vk_key_scan(u32::from(b'@'), layout);
                if at & 0xFFFF == 0xFFFF { at } else { at | 0x200 }
            } else {
                crate::win32::kbdapi::vk_key_scan(u32::from(unit), layout)
            };
            if key & 0xFFFF == 0xFFFF {
                return Some(u32::MAX);
            }
            let scan = api(ctx, memory, U32, "MapVirtualKeyW", &[key & 0xFF, 0]);
            oem_key(key, scan)
        }
        // (flags, recipients in and out, message, wParam, lParam[, BSMINFO])
        "BroadcastSystemMessageA" | "BroadcastSystemMessageW" | "BroadcastSystemMessageExA" | "BroadcastSystemMessageExW" => {
            let a = whole_all(ctx, args);
            let (flags, recipients_at, message) = (args[0], a[1], args[2]);
            let info_at = a.get(5).copied().unwrap_or(0);
            let (info_size, window_at) = bsm_info(memory.ptr_size());
            let recipients = if recipients_at == 0 { None } else { memory.read_bytes_at(recipients_at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) };
            let named = match broadcast_check(flags, recipients) {
                Ok(named) => named,
                Err((answer, error)) => {
                    if let Some(code) = error {
                        set_error(ctx, code);
                    }
                    return Some(answer);
                }
            };
            if info_at != 0 && memory.read_bytes_at(info_at, 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])) != Some(info_size) {
                set_error(ctx, ERROR_INVALID_PARAMETER);
                return Some(0);
            }
            if recipients_at != 0 {
                let _ = memory.write_bytes_at(recipients_at, &named.to_le_bytes());
            }
            // Every other process's top-level windows first (tell2438.c,
            // #2438: shown or not, owned or not, no message-only one),
            // then the caller's unless BSF_IGNORECURRENTTASK.
            let own = flags & BSF_IGNORECURRENTTASK == 0;
            let wide = name.ends_with('W');
            let query = flags & BSF_QUERY != 0;
            let one = [u64::from(crate::win32::xmsg::BROADCAST), u64::from(message), a[3], a[4]];
            let narrow = [crate::win32::xmsg::BROADCAST, message, args[3], args[4]];
            // Sent and waited for, a query whatever else is asked: one
            // window after another, stopping at the one that denies.
            if query || flags & (BSF_POSTMESSAGE | BSF_SENDNOTIFYMESSAGE) == 0 {
                let deny = query.then_some(BROADCAST_QUERY_DENY);
                // (None: the thread came off the CPU and calls again.)
                let Some(denied) = crate::win32::x64::as_call(ctx, &one, || crate::win32::user::broadcast_system(ctx, memory, wide, &narrow, own, deny)) else { return Some(0) };
                let Some(hwnd) = denied else { return Some(1) };
                if info_at != 0 {
                    let pointer = memory.ptr_size() as usize;
                    let _ = memory.write_bytes_at(info_at + window_at, &u64::from(hwnd).to_le_bytes()[..pointer]);
                }
                return Some(0);
            }
            // Posted, or sent without waiting (BSF_SENDNOTIFYMESSAGE).
            let mut windows: Vec<u32> = crate::win32::tell::others(ctx).into_iter().map(|(hwnd, _)| hwnd).collect();
            if own {
                windows.extend(crate::win32::user::broadcast_windows(&ctx.shared.borrow().gui, false));
            }
            let function = match (flags & BSF_POSTMESSAGE != 0, wide) {
                (true, true) => "PostMessageW",
                (true, false) => "PostMessageA",
                (false, true) => "SendNotifyMessageW",
                (false, false) => "SendNotifyMessageA",
            };
            for hwnd in windows {
                api_whole(ctx, memory, U32, function, &[u64::from(hwnd), u64::from(message), a[3], a[4]]);
            }
            1
        }
        // (kind, procedure): a hook of the calling thread's.
        "SetWindowsHookA" | "SetWindowsHookW" => {
            let thread = memory.current_thread();
            let before = ctx.shared.borrow().gui.hooks.iter().rev().find(|h| h.kind == args[0] as i32 && h.owner == thread && h.thread == thread && h.proc_va != 0).map_or(0, |h| h.handle);
            let ex = if name.ends_with('W') { "SetWindowsHookExW" } else { "SetWindowsHookExA" };
            if api(ctx, memory, U32, ex, &[args[0], args[1], 0, thread]) == 0 {
                return Some(u32::MAX);
            }
            before
        }
        // (kind, procedure)
        "UnhookWindowsHook" => {
            let thread = memory.current_thread();
            let hook = ctx.shared.borrow().gui.hooks.iter().rev().find(|h| h.kind == args[0] as i32 && h.owner == thread && h.proc_va == args[1] && h.proc_va != 0).map(|h| h.handle);
            match hook {
                Some(handle) => api(ctx, memory, U32, "UnhookWindowsHookEx", &[handle]),
                None => {
                    set_error(ctx, ERROR_HOOK_NOT_INSTALLED);
                    0
                }
            }
        }
        "ImmDisableIME" => {
            let thread = args[0];
            u32::from(thread == 0 || thread == u32::MAX || thread == memory.current_thread() || crate::win32::tid::process_of(thread).is_some())
        }
        // (context, what, composition, its size, reading, its size): as
        // the W function, which takes any text.
        "ImmSetCompositionStringA" => api(ctx, memory, "IMM32.dll", "ImmSetCompositionStringW", args),
        _ => return None,
    })
}

#[cfg(test)]
#[path = "user32_more_tests.rs"]
mod tests;
