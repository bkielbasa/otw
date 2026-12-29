//! USER32, GDI32, DWMAPI, IMM32 and WTSAPI32: the display's mode, input
//! times, touch, power and session notifications, device contexts' modes
//! and regions, colour profiles, the DWM frame and input methods.
//!
//! OTW has one display (the screen GetDeviceCaps describes, at 60 Hz), no
//! touch digitizer, no input-method editors, and a power and session state
//! that never change: registrations for their notifications succeed and
//! nothing is ever sent.

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::{fail, new_handle, set_error, win32};
use crate::win32::{adapter, ApiContext, GuestMemory, GuestMemoryAt};

const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_INVALID_FLAGS: u32 = 1004;
const ERROR_INVALID_HANDLE: u32 = 6;
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const ERROR_INVALID_WINDOW_HANDLE: u32 = 1400;

const S_OK: u64 = 0;
const E_INVALIDARG: u64 = 0x8007_0057;
/// HRESULT_FROM_WIN32(ERROR_INVALID_WINDOW_HANDLE).
const E_INVALID_WINDOW: u64 = 0x8007_0578;
const DWM_E_COMPOSITIONDISABLED: u64 = 0x8026_3001;

/// ENUM_CURRENT_SETTINGS, ENUM_REGISTRY_SETTINGS.
const ENUM_CURRENT: u32 = u32::MAX;
const ENUM_REGISTRY: u32 = u32::MAX - 1;
/// The display's refresh rate.
pub const REFRESH_HZ: u32 = 60;

pub fn arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "GdiFlush" | "GetMessageExtraInfo" => 0,
        "GetLastInputInfo" | "SetMessageExtraInfo" | "InSendMessageEx" | "UnregisterTouchWindow" | "UnregisterPowerSettingNotification"
        | "WTSUnRegisterSessionNotification" | "GetGraphicsMode" | "ImmIsIME" | "ImmGetDefaultIMEWnd" | "IsGUIThread" | "DwmInvalidateIconicBitmaps" => 1,
        "RegisterTouchWindow" | "IsTouchWindow" | "WTSRegisterSessionNotification" | "GetGUIThreadInfo" | "WTSUnRegisterSessionNotificationEx"
        | "DwmExtendFrameIntoClientArea" => 2,
        "RegisterPowerSettingNotification"
        | "WTSRegisterSessionNotificationEx" | "GetRandomRgn" | "GetICMProfileW" | "GetICMProfileA" | "ImmGetDescriptionW"
        | "ImmGetDescriptionA" | "ImmGetIMEFileNameW" | "ImmGetIMEFileNameA" => 3,
        "WTSQuerySessionInformationW" | "WTSQuerySessionInformationA" => 5,
        "WTSFreeMemory" => 1,
        name => return modes_arg_count(name),
    })
}

fn is_window(ctx: &ApiContext, memory: &mut dyn GuestMemory, hwnd: u32) -> bool {
    hwnd != 0 && win32(ctx, memory, "USER32.dll", "IsWindow", &[hwnd]) != 0
}

/// The arguments EnumDisplaySettings(Ex) and ChangeDisplaySettings(Ex)
/// take (USER32's, for 32-bit programs as for 64-bit ones).
pub fn modes_arg_count(name: &str) -> Option<usize> {
    Some(match name {
        "EnumDisplaySettingsW" | "EnumDisplaySettingsA" => 3,
        "EnumDisplaySettingsExW" | "EnumDisplaySettingsExA" => 4,
        "ChangeDisplaySettingsW" | "ChangeDisplaySettingsA" => 2,
        "ChangeDisplaySettingsExW" | "ChangeDisplaySettingsExA" => 5,
        _ => return None,
    })
}

/// A device's name at a whole address: a 64-bit program's may be above
/// 4 GiB (#2007).
fn text_at(memory: &mut dyn GuestMemory, va: u64, wide: bool) -> String {
    if va == 0 {
        return String::new();
    }
    if wide {
        String::from_utf16_lossy(&crate::win32::unicode::read_wstr_at(memory, va))
    } else if let Ok(low) = u32::try_from(va) {
        String::from_utf8_lossy(&crate::win32::read_ansi(memory, low, 260)).into_owned()
    } else {
        let mut bytes = crate::win32::read_cstr_at(memory, va);
        bytes.truncate(260);
        crate::win32::unicode::ansi_to_string(&bytes)
    }
}

/// EnumDisplaySettings(Ex) and ChangeDisplaySettings(Ex): the display
/// adapter's modes (`adapter`), for programs of either width.
pub fn modes_api(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    let fail = |ctx: &ApiContext, code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0u64
    };
    Some(match name {
        // (device, mode, DEVMODE[, flags]): the display adapter's modes
        // (`adapter`), the one on the screen, or the one kept for the next
        // start (ENUM_REGISTRY_SETTINGS).
        "EnumDisplaySettingsW" | "EnumDisplaySettingsA" | "EnumDisplaySettingsExW" | "EnumDisplaySettingsExA" => {
            let wide = name.ends_with('W');
            let device = text_at(memory, a[0], wide);
            if !is_display(&device) || a[2] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            // (The display's mode: physical, also for a DPI-unaware
            // program, #1771.)
            let screen = crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui);
            let current = adapter::current(screen);
            let chosen = match p(1) {
                ENUM_CURRENT => Some(current),
                ENUM_REGISTRY => Some(adapter::registry().unwrap_or(current)),
                index => adapter::modes(screen).get(index as usize).copied(),
            };
            let Some(chosen) = chosen else {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            };
            let size = memory.read_u16_at(a[2] + if wide { 68 } else { 36 }).unwrap_or(0);
            let mode = DisplayMode { width: chosen.width, height: chosen.height, bits: adapter::BITS, frequency: REFRESH_HZ };
            let mut bytes = mode.devmode(wide);
            // Fields past the size the caller has are not written.
            let keep = (size as usize).max(if wide { 188 } else { 124 }).min(bytes.len());
            bytes.truncate(keep);
            bytes[if wide { 68 } else { 36 }..][..2].copy_from_slice(&size.to_le_bytes());
            let _ = memory.write_bytes_at(a[2], &bytes);
            1
        }
        // ([device,] DEVMODE, [hwnd,] flags[, lparam]): show one of the
        // adapter's modes, with Windows' DISP_CHANGE_* answers.
        "ChangeDisplaySettingsW" | "ChangeDisplaySettingsA" | "ChangeDisplaySettingsExW" | "ChangeDisplaySettingsExA" => {
            let wide = name.ends_with('W');
            let ex = name.contains("Ex");
            let (device, devmode, flags) = if ex { (text_at(memory, a[0], wide), a[1], p(3)) } else { (String::new(), a[0], p(1)) };
            change_display(ctx, memory, &device, devmode, flags, wide) as u32 as u64
        }
        _ => return None,
    })
}

/// GetMessage or PeekMessage(PM_REMOVE) took a message off the thread's
/// queue: the thread's extra information is now the message's, and no
/// message OTW queues carries any (posted ones have none on Windows
/// either; input has what SendInput gave, which OTW's input never sets).
pub fn message_taken(ctx: &ApiContext, thread: u32) {
    let mut shared = ctx.shared.borrow_mut();
    if !shared.nt6.message_extra.is_empty() {
        shared.nt6.message_extra.remove(&thread);
    }
}

pub fn call(ctx: &ApiContext, memory: &mut dyn GuestMemory, name: &str, a: &[u64]) -> Option<u64> {
    let p = |i: usize| a[i] as u32;
    if let Some(value) = modes_api(ctx, memory, name, a) {
        return Some(value);
    }
    Some(match name {
        // LASTINPUTINFO: cbSize, dwTime (GetTickCount's).
        // (Each structure, buffer and out at its whole address, `a[N]`: a
        // 64-bit program's may be above 4 GiB, #2007.)
        "GetLastInputInfo" => {
            if memory.read_u32_at(a[0]) != Some(8) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let time = ctx.shared.borrow().gui.last_input;
            let _ = memory.write_u32_at(a[0] + 4, time as u32);
            1
        }
        // A touch digitizer would send these windows WM_TOUCH; OTW has none
        // (GetSystemMetrics(SM_DIGITIZER) is 0), so they get mouse input.
        "RegisterTouchWindow" => {
            // (The desktop window, another process's: ERROR_ACCESS_DENIED;
            // flags beyond TWF_FINETOUCH and TWF_WANTPALM:
            // ERROR_INVALID_FLAGS. raw1612.c, #1612.)
            if p(0) != 0 && p(0) == win32(ctx, memory, "USER32.dll", "GetDesktopWindow", &[]) {
                return Some(fail(ctx, ERROR_ACCESS_DENIED));
            }
            if !is_window(ctx, memory, p(0)) {
                return Some(fail(ctx, ERROR_INVALID_WINDOW_HANDLE));
            }
            if p(1) & !3 != 0 {
                return Some(fail(ctx, ERROR_INVALID_FLAGS));
            }
            ctx.shared.borrow_mut().nt6.touch.insert(p(0), p(1));
            1
        }
        "UnregisterTouchWindow" => {
            if !is_window(ctx, memory, p(0)) {
                return Some(fail(ctx, ERROR_INVALID_WINDOW_HANDLE));
            }
            ctx.shared.borrow_mut().nt6.touch.remove(&p(0));
            1
        }
        "IsTouchWindow" => {
            let flags = ctx.shared.borrow().nt6.touch.get(&p(0)).copied();
            if let (Some(flags), true) = (flags, a[1] != 0) {
                let _ = memory.write_u32_at(a[1], flags);
            }
            u64::from(flags.is_some())
        }
        // InSendMessageEx(reserved): how the message being carried out
        // was sent, if another thread sent it (#847).
        "InSendMessageEx" => u64::from(crate::win32::user::in_send_message_ex(ctx, memory.current_thread())),
        // (convert): every thread can make windows and has a message
        // queue, so each is a GUI thread already. Firefox's GPU process
        // asserts IsGUIThread(TRUE) and crashed on the stub's 0 (#192).
        "IsGUIThread" => 1,
        // The thread's message extra information: what it set last
        // (SetMessageExtraInfo), or that of the last message it took
        // (`message_taken`). OTW's input carries none (0), so mouse
        // messages are the mouse's, not a pen's or touch's (those carry
        // 0xFF515700 in Windows).
        "GetMessageExtraInfo" => {
            let thread = memory.current_thread();
            ctx.shared.borrow().nt6.message_extra.get(&thread).copied().unwrap_or(0)
        }
        // (LPARAM): the thread's from now on (all 64 bits in a 64-bit
        // process), the one it replaces returned. WPF's dispatcher sets it
        // as it processes its queue (#460).
        "SetMessageExtraInfo" => {
            let thread = memory.current_thread();
            let mut shared = ctx.shared.borrow_mut();
            let before = if a[0] != 0 { shared.nt6.message_extra.insert(thread, a[0]) } else { shared.nt6.message_extra.remove(&thread) };
            before.unwrap_or(0)
        }
        // (thread, GUITHREADINFO): the active, focus and capture windows
        // and the caret, which OTW keeps for the whole process. cbSize is
        // 72 in a 64-bit process (handles are 8 bytes), 48 in a 32-bit one.
        "GetGUIThreadInfo" => {
            let wide = memory.ptr_size() == 8;
            let (size, handle) = if wide { (72, 8) } else { (48, 4) };
            if a[1] == 0 || memory.read_u32_at(a[1]) != Some(size) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            // A thread that ended or never was (#873).
            if crate::win32::user::no_such_thread(ctx, p(0), memory.current_thread()) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let (active, focus, capture, caret, menu) = {
                let shared = ctx.shared.borrow();
                let gui = &shared.gui;
                (gui.active_hwnd, gui.focus_hwnd, gui.capture, gui.caret, gui.modal)
            };
            // GUI_CARETBLINKING 1, GUI_INMENUMODE 4.
            let flags: u32 = (if caret.0 != 0 && caret.5 { 1 } else { 0 }) | if menu != 0 { 4 } else { 0 };
            let mut info = vec![0u8; size as usize];
            info[0..4].copy_from_slice(&size.to_le_bytes());
            info[4..8].copy_from_slice(&flags.to_le_bytes());
            for (i, hwnd) in [active, focus, capture, 0, 0, caret.0].into_iter().enumerate() {
                let at = 8 + i * handle;
                info[at..at + 4].copy_from_slice(&hwnd.to_le_bytes());
            }
            let rect = 8 + 6 * handle;
            if caret.0 != 0 {
                for (i, v) in [caret.1, caret.2, caret.1 + caret.3, caret.2 + caret.4].into_iter().enumerate() {
                    info[rect + i * 4..rect + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            let _ = memory.write_bytes_at(a[1], &info);
            1
        }
        // (recipient, setting, flags): DEVICE_NOTIFY_WINDOW_HANDLE 0 takes a
        // window, DEVICE_NOTIFY_CALLBACK 2 a subscription; services (1)
        // OTW has none of.
        "RegisterPowerSettingNotification" => {
            if a[1] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            match p(2) {
                0 if !is_window(ctx, memory, p(0)) => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
                0 => {}
                2 if a[0] == 0 => return Some(fail(ctx, ERROR_INVALID_PARAMETER)),
                2 => {}
                1 => return Some(fail(ctx, ERROR_INVALID_HANDLE)),
                _ => return Some(fail(ctx, ERROR_INVALID_PARAMETER)),
            }
            let handle = new_handle(ctx);
            ctx.shared.borrow_mut().nt6.notifications.insert(handle);
            handle as u64
        }
        "UnregisterPowerSettingNotification" => {
            if !u32::try_from(a[0]).is_ok_and(|h| ctx.shared.borrow_mut().nt6.notifications.remove(&h)) {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            1
        }
        // ([server,] window, flags): NOTIFY_FOR_THIS_SESSION 0,
        // NOTIFY_FOR_ALL_SESSIONS 1. One session; the shell locks it and
        // opens it again (`tell::session`, #2438).
        "WTSRegisterSessionNotification" | "WTSRegisterSessionNotificationEx" => {
            let (hwnd, flags) = if name.ends_with("Ex") { (p(1), p(2)) } else { (p(0), p(1)) };
            match crate::win32::tell::session::register(ctx, hwnd, flags) {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // (server, session, class, buffer*, bytes*): what one asks of the
        // one session, the console's, in a buffer WTSFreeMemory gives
        // back. WPF asks whether it is a remote session (#58).
        "WTSQuerySessionInformationW" | "WTSQuerySessionInformationA" => {
            const WTS_SESSION_ID: u32 = 4;
            const WTS_USER_NAME: u32 = 5;
            const WTS_WIN_STATION_NAME: u32 = 6;
            const WTS_DOMAIN_NAME: u32 = 7;
            const WTS_CONNECT_STATE: u32 = 8;
            const WTS_CLIENT_NAME: u32 = 10;
            const WTS_CLIENT_PROTOCOL_TYPE: u32 = 16;
            const WTS_IS_REMOTE_SESSION: u32 = 29;
            let wide = name.ends_with('W');
            let string = |text: &str| -> Vec<u8> {
                if wide {
                    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
                } else {
                    text.bytes().chain([0]).collect()
                }
            };
            let value: Vec<u8> = match p(2) {
                WTS_SESSION_ID => 1u32.to_le_bytes().to_vec(),
                WTS_CONNECT_STATE => 0u32.to_le_bytes().to_vec(), // WTSActive
                WTS_CLIENT_PROTOCOL_TYPE => 0u16.to_le_bytes().to_vec(), // the console
                WTS_IS_REMOTE_SESSION => 0u32.to_le_bytes().to_vec(),
                WTS_WIN_STATION_NAME => string("Console"),
                WTS_USER_NAME | WTS_DOMAIN_NAME | WTS_CLIENT_NAME => string(""),
                _ => return Some(fail(ctx, ERROR_INVALID_PARAMETER)),
            };
            if a[3] == 0 || a[4] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let Some(block) = ctx.shared.borrow_mut().heap.alloc(value.len() as u32) else {
                return Some(fail(ctx, 8)); // ERROR_NOT_ENOUGH_MEMORY
            };
            let _ = memory.write_bytes(block, &value);
            let _ = memory.write_ptr_at(a[3], block as u64);
            let _ = memory.write_u32_at(a[4], value.len() as u32);
            1
        }
        "WTSFreeMemory" => {
            // (OTW's blocks are below 4 GiB: one above is none of them,
            // though its low half may be another, #2028.)
            if let Ok(block @ 1..) = u32::try_from(a[0]) {
                ctx.shared.borrow_mut().heap.free(block);
            }
            0
        }
        "WTSUnRegisterSessionNotification" | "WTSUnRegisterSessionNotificationEx" => {
            let hwnd = if name.ends_with("Ex") { p(1) } else { p(0) };
            match crate::win32::tell::session::unregister(ctx, hwnd) {
                Ok(()) => 1,
                Err(code) => fail(ctx, code),
            }
        }
        // ── GDI32 ──
        "GetGraphicsMode" => {
            let mode = ctx.shared.borrow().gdi.dcs.get(&p(0)).map(|dc| if dc.attrs.advanced { 2 } else { 1 });
            match mode {
                Some(mode) => mode,
                None => fail(ctx, ERROR_INVALID_PARAMETER),
            }
        }
        // (dc, region, which): CLIPRGN 1, METARGN 2 (SetMetaRgn's,
        // #2261), APIRGN 3 (the two together), SYSRGN 4. 1 with the
        // region copied, 0 when there is none, -1 on error.
        "GetRandomRgn" => {
            let region = {
                let shared = ctx.shared.borrow();
                let Some(dc) = shared.gdi.dcs.get(&p(0)) else {
                    drop(shared);
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    return Some(u32::MAX as u64);
                };
                match p(2) {
                    1 => dc.attrs.own_clip(),
                    2 => dc.attrs.more.meta.clone(),
                    3 => dc.attrs.clip_and_meta(),
                    4 => crate::win32::gdi::system_region(&shared, p(0)),
                    _ => {
                        drop(shared);
                        set_error(ctx, ERROR_INVALID_PARAMETER);
                        return Some(u32::MAX as u64);
                    }
                }
            };
            let Some(region) = region else { return Some(0) };
            let mut shared = ctx.shared.borrow_mut();
            match shared.gdi.objects.get_mut(&p(1)) {
                Some(crate::win32::gdi::GdiObject::Region(target)) => {
                    *target = region;
                    1
                }
                _ => {
                    drop(shared);
                    set_error(ctx, ERROR_INVALID_HANDLE);
                    u32::MAX as u64
                }
            }
        }
        // (dc, &length, file): the display's colour profile, sRGB, when the
        // system has its file.
        "GetICMProfileW" | "GetICMProfileA" => {
            let wide = name.ends_with('W');
            if !ctx.shared.borrow().gdi.dcs.contains_key(&p(0)) || a[1] == 0 {
                return Some(fail(ctx, ERROR_INVALID_PARAMETER));
            }
            let Some(path) = srgb_profile(ctx, memory) else {
                return Some(fail(ctx, ERROR_FILE_NOT_FOUND));
            };
            let needed = super::text_units(&path, wide) + 1;
            let room = memory.read_u32_at(a[1]).unwrap_or(0);
            let _ = memory.write_u32_at(a[1], needed);
            if a[2] == 0 || room < needed {
                return Some(fail(ctx, ERROR_INSUFFICIENT_BUFFER));
            }
            super::write_text_at(memory, a[2], &path, wide);
            1
        }
        // OTW draws at once: nothing is batched.
        "GdiFlush" => 1,
        // ── DWMAPI ──
        // The window's own thumbnail and preview are out of date: OTW asks
        // no window for them. Any window of the process is taken (a child
        // or a hidden one too), another process's, none, the desktop and
        // no window are E_INVALIDARG, the last with the error 1400
        // (Windows, `dwm2847.c`, run 52584478658; #2847).
        "DwmInvalidateIconicBitmaps" => {
            if ctx.shared.borrow().gui.window(p(0)).is_some() {
                return Some(S_OK);
            }
            if p(0) != 0 && !is_window(ctx, memory, p(0)) {
                set_error(ctx, ERROR_INVALID_WINDOW_HANDLE);
            }
            E_INVALIDARG
        }
        // (window, MARGINS): the DWM composes 64-bit programs' windows
        // (DwmIsCompositionEnabled). Negative margins make the client
        // area a sheet of glass: composed with its pixels' alpha, so
        // what GDI paints black there shows what is behind (Firefox's
        // popups, #288). Positive margins make bands of glass along the
        // client area's edges (#338). A window with a frame has its glass
        // over the frame's colour, as Windows 10 draws it.
        "DwmExtendFrameIntoClientArea" => {
            if !ctx.shared.borrow().x64 {
                return Some(DWM_E_COMPOSITIONDISABLED);
            }
            if a[1] == 0 {
                return Some(E_INVALIDARG);
            }
            if !is_window(ctx, memory, p(0)) {
                return Some(E_INVALID_WINDOW);
            }
            let margins: Vec<i32> = (0..4).map(|i| memory.read_u32_at(a[1] + 4 * i).unwrap_or(0) as i32).collect();
            if std::env::var_os("OTW_TRACE_EMBED").is_some() {
                let w = ctx.shared.borrow().gui.window(p(0)).map(|w| (w.class.clone(), w.style, w.ex_style, w.width, w.height));
                eprintln!("[layered] DwmExtendFrameIntoClientArea {:#x} margins {margins:?} window {w:x?}", p(0));
            }
            let mut shared = ctx.shared.borrow_mut();
            let shared = &mut *shared;
            if let Some(window) = shared.gui.window_mut(p(0)) {
                let glass = crate::win32::see_through::Glass::from_margins([margins[0], margins[1], margins[2], margins[3]]);
                if window.glass != glass {
                    window.glass = glass;
                    crate::win32::user::sync_surface_alpha(shared, p(0));
                    shared.gui.mark_dirty();
                }
            }
            S_OK
        }
        // ── IMM32: keyboard layouts, no input-method editors ──
        "ImmIsIME" => 0,
        "ImmGetDefaultIMEWnd" => u64::from(crate::win32::user::default_ime_window(ctx, memory, p(0))),
        "ImmGetDescriptionW" | "ImmGetDescriptionA" | "ImmGetIMEFileNameW" | "ImmGetIMEFileNameA" => 0,
        _ => return None,
    })
}

/// SetGraphicsMode(dc, mode): GM_COMPATIBLE 1 or GM_ADVANCED 2; the mode
/// before, or 0.
pub fn set_graphics_mode(ctx: &ApiContext, hdc: u32, mode: u32) -> u64 {
    if !matches!(mode, 1 | 2) {
        return fail(ctx, ERROR_INVALID_PARAMETER);
    }
    let mut shared = ctx.shared.borrow_mut();
    match shared.gdi.dcs.get_mut(&hdc) {
        // Back to GM_COMPATIBLE only once the world transform is reset.
        Some(dc) if mode == 1 && dc.attrs.world != crate::win32::gdi::IDENTITY => {
            drop(shared);
            fail(ctx, ERROR_INVALID_PARAMETER)
        }
        Some(dc) => {
            let before = if dc.attrs.advanced { 2 } else { 1 };
            dc.attrs.advanced = mode == 2;
            before
        }
        None => {
            drop(shared);
            fail(ctx, ERROR_INVALID_PARAMETER)
        }
    }
}

/// The sRGB profile in the system's colour folder, if it is there.
fn srgb_profile(ctx: &ApiContext, memory: &mut dyn GuestMemory) -> Option<String> {
    let scratch = super::alloc(ctx, 600);
    let length = win32(ctx, memory, "KERNEL32.dll", "GetSystemDirectoryA", &[scratch, 260]);
    let system = String::from_utf8_lossy(&memory.read_bytes(scratch, length.min(260) as usize).unwrap_or_default()).into_owned();
    let path = format!(r"{system}\spool\drivers\color\sRGB Color Space Profile.icm");
    let mut bytes = path.as_bytes().to_vec();
    bytes.push(0);
    let _ = memory.write_bytes(scratch, &bytes);
    let attributes = win32(ctx, memory, "KERNEL32.dll", "GetFileAttributesA", &[scratch]);
    ctx.shared.borrow_mut().heap.free(scratch);
    (length != 0 && attributes != u32::MAX && attributes & 0x10 == 0).then_some(path)
}

/// DISP_CHANGE_*: what ChangeDisplaySettings answers.
pub const DISP_CHANGE_SUCCESSFUL: i32 = 0;
pub const DISP_CHANGE_RESTART: i32 = 1;
pub const DISP_CHANGE_FAILED: i32 = -1;
pub const DISP_CHANGE_BADMODE: i32 = -2;
pub const DISP_CHANGE_BADFLAGS: i32 = -4;
pub const DISP_CHANGE_BADPARAM: i32 = -5;
/// CDS_*: how ChangeDisplaySettings changes the mode.
pub const CDS_UPDATEREGISTRY: u32 = 0x1;
pub const CDS_TEST: u32 = 0x2;
const CDS_KNOWN: u32 = 0x1 | 0x2 | 0x4 | 0x8 | 0x10 | 0x20 | 0x40 | 0x80 | 0x100 | 0x200 | 0x0800_0000 | 0x1000_0000 | 0x2000_0000 | 0x4000_0000;
/// DEVMODE's dmFields: which of its fields are set.
const DM_BITSPERPEL: u32 = 0x4_0000;
const DM_PELSWIDTH: u32 = 0x8_0000;
const DM_PELSHEIGHT: u32 = 0x10_0000;
const DM_DISPLAYFREQUENCY: u32 = 0x40_0000;

/// The one display's names: none (the primary one) or \\.\DISPLAY1.
fn is_display(device: &str) -> bool {
    device.is_empty() || device.eq_ignore_ascii_case(r"\\.\DISPLAY1")
}

/// The mode a DEVMODE asks for: its fields that are set, the others as
/// `current` has them. None: a depth or refresh rate OTW has no mode with.
pub fn requested_mode(devmode: &[u8], wide: bool, current: adapter::Mode) -> Option<adapter::Mode> {
    let names = if wide { 64 } else { 32 };
    let u32_at = |at: usize| devmode.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).unwrap_or(0);
    let fields = u32_at(names + 8);
    let pixels = names + 12 + 16 + 10 + names + 2;
    // One depth is drawn; programs may ask for any Windows has (16, 24,
    // 32 bits: since Vista there are no others).
    if fields & DM_BITSPERPEL != 0 && !matches!(u32_at(pixels), 16 | 24 | 32) {
        return None;
    }
    // 0 and 1 are "the hardware's default" rates.
    if fields & DM_DISPLAYFREQUENCY != 0 && !matches!(u32_at(pixels + 16), 0 | 1 | REFRESH_HZ) {
        return None;
    }
    let width = if fields & DM_PELSWIDTH != 0 { u32_at(pixels + 4) } else { current.width };
    let height = if fields & DM_PELSHEIGHT != 0 { u32_at(pixels + 8) } else { current.height };
    Some(adapter::Mode::new(width, height))
}

/// ChangeDisplaySettings(Ex): check the request as Windows does, then
/// show the mode (and tell this program's windows, through
/// `user::screen_changed`; the host tells the others).
fn change_display(ctx: &ApiContext, memory: &mut dyn GuestMemory, device: &str, devmode: u64, flags: u32, wide: bool) -> i32 {
    if flags & !CDS_KNOWN != 0 {
        return DISP_CHANGE_BADFLAGS;
    }
    if !is_display(device) {
        return DISP_CHANGE_BADPARAM;
    }
    let screen = crate::win32::virtualized::host_screen(&ctx.shared.borrow().gui);
    let current = adapter::current(screen);
    let wanted = if devmode == 0 {
        // Back to the registry's mode: the one kept, else the start's.
        Some(adapter::registry().unwrap_or(current))
    } else {
        let total = if wide { 220 } else { 156 };
        let Some(bytes) = memory.read_bytes_at(devmode, total) else {
            return DISP_CHANGE_BADPARAM;
        };
        requested_mode(&bytes, wide, current)
    };
    let Some(wanted) = wanted else {
        return DISP_CHANGE_BADMODE;
    };
    if !adapter::modes(screen).contains(&wanted) {
        return DISP_CHANGE_BADMODE;
    }
    if flags & CDS_TEST != 0 {
        return DISP_CHANGE_SUCCESSFUL;
    }
    let keep = flags & CDS_UPDATEREGISTRY != 0;
    if wanted == current && !keep {
        return DISP_CHANGE_SUCCESSFUL;
    }
    // An adapter that changes only at the next start: only a change kept
    // for it can be made.
    if adapter::takes() == adapter::Takes::NextStart && !keep {
        return if wanted == current { DISP_CHANGE_SUCCESSFUL } else { DISP_CHANGE_FAILED };
    }
    let pid = ctx.shared.borrow().pid;
    match adapter::change_for(pid, wanted, keep) {
        adapter::Changed::Now => {
            crate::win32::user::screen_changed(&mut ctx.shared.borrow_mut().gui, wanted.width as i32, wanted.height as i32);
            DISP_CHANGE_SUCCESSFUL
        }
        adapter::Changed::Same => DISP_CHANGE_SUCCESSFUL,
        adapter::Changed::NextStart => DISP_CHANGE_RESTART,
        adapter::Changed::BadMode => DISP_CHANGE_BADMODE,
        adapter::Changed::Failed(_) => DISP_CHANGE_FAILED,
    }
}


/// A display mode, as a DEVMODE describes it.
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub bits: u32,
    pub frequency: u32,
}

impl DisplayMode {
    /// DEVMODEW (220 bytes) or DEVMODEA (156): the display's name, the
    /// specification version, its position, orientation, depth, size and
    /// refresh rate.
    pub fn devmode(&self, wide: bool) -> Vec<u8> {
        let (names, total) = if wide { (64, 220) } else { (32, 156) };
        let mut bytes = vec![0u8; total];
        let name = "OTW Display";
        if wide {
            for (index, unit) in name.encode_utf16().enumerate() {
                bytes[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
        } else {
            bytes[..name.len()].copy_from_slice(name.as_bytes());
        }
        let put16 = |bytes: &mut Vec<u8>, at: usize, value: u16| bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
        let put32 = |bytes: &mut Vec<u8>, at: usize, value: u32| bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
        put16(&mut bytes, names, 0x0401); // dmSpecVersion (DM_SPECVERSION)
        put16(&mut bytes, names + 4, total as u16); // dmSize
        // DM_POSITION, DM_DISPLAYORIENTATION, DM_BITSPERPEL, DM_PELSWIDTH,
        // DM_PELSHEIGHT, DM_DISPLAYFLAGS, DM_DISPLAYFREQUENCY,
        // DM_DISPLAYFIXEDOUTPUT.
        put32(&mut bytes, names + 8, 0x20 | 0x80 | 0x4_0000 | 0x8_0000 | 0x10_0000 | 0x20_0000 | 0x40_0000 | 0x2000_0000);
        // dmPosition (0, 0), dmDisplayOrientation DMDO_DEFAULT and
        // dmDisplayFixedOutput DMDFO_DEFAULT are zeros.
        let pixels = names + 12 + 16 + 10 + names; // past the union, the five shorts, dmFormName
        put16(&mut bytes, pixels, 96); // dmLogPixels
        put32(&mut bytes, pixels + 2, self.bits);
        put32(&mut bytes, pixels + 6, self.width);
        put32(&mut bytes, pixels + 10, self.height);
        put32(&mut bytes, pixels + 14, 0); // dmDisplayFlags
        put32(&mut bytes, pixels + 18, self.frequency);
        bytes
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use crate::platform as std;
    #[allow(unused_imports)]
    use crate::platform::prelude::*;
    use super::super::testing::{call, last_error, x64};
    use super::*;

    #[test]
    fn mouse_messages_carry_no_pen_or_touch_signature() {
        let (ctx, mut memory) = x64();
        assert_eq!(super::arg_count("GetMessageExtraInfo"), Some(0));
        assert_eq!(call(&ctx, &mut memory, "GetMessageExtraInfo", &[]) & 0xFFFF_FF00, 0);
    }

    /// Sparse memory as seen from thread `.1`.
    struct OnThread<'a>(&'a mut crate::win32::nt6::testing::Sparse, u32);
    impl GuestMemory for OnThread<'_> {
        fn read_bytes(&mut self, va: u32, len: usize) -> Option<Vec<u8>> {
            self.0.read_bytes(va, len)
        }
        fn write_bytes(&mut self, va: u32, bytes: &[u8]) -> Option<()> {
            self.0.write_bytes(va, bytes)
        }
        fn write_u32(&mut self, va: u32, value: u32) -> Option<()> {
            self.0.write_u32(va, value)
        }
        fn ptr_size(&self) -> u32 {
            self.0.ptr_size()
        }
        fn current_thread(&self) -> u32 {
            self.1
        }
    }

    #[test]
    fn message_extra_info_is_each_threads_own_and_set_returns_the_one_before() {
        // WPF's dispatcher calls SetMessageExtraInfo as it processes its
        // queue (#460). Windows 10.0.26100 (scripts/windows-oracle/
        // wpfuser.cpp, 64-bit): Get 0 at first; Set(0x1234) -> 0, Get
        // 0x1234; Set(0x0123456789abcdef) -> 0x1234, Get all 64 bits; a
        // second thread: Get 0, Set(7) -> 0, Get 7; the first's unchanged.
        let (ctx, mut memory) = x64();
        let set = |memory: &mut OnThread, value: u64| super::call(&ctx, memory, "SetMessageExtraInfo", &[value]).unwrap();
        let get = |memory: &mut OnThread| super::call(&ctx, memory, "GetMessageExtraInfo", &[]).unwrap();
        assert_eq!(super::arg_count("SetMessageExtraInfo"), Some(1));
        let mut first = OnThread(&mut memory, 1);
        assert_eq!(get(&mut first), 0);
        assert_eq!(set(&mut first, 0x1234), 0);
        assert_eq!(get(&mut first), 0x1234);
        assert_eq!(set(&mut first, 0x0123_4567_89AB_CDEF), 0x1234);
        assert_eq!(get(&mut first), 0x0123_4567_89AB_CDEF);
        let mut second = OnThread(first.0, 2);
        assert_eq!(get(&mut second), 0);
        assert_eq!(set(&mut second, 7), 0);
        assert_eq!(get(&mut second), 7);
        let mut first = OnThread(second.0, 1);
        assert_eq!(get(&mut first), 0x0123_4567_89AB_CDEF);
        // A message taken off the first thread's queue is its extra
        // information now (a posted one's: 0); the second's stays.
        super::message_taken(&ctx, 1);
        assert_eq!(get(&mut first), 0);
        assert_eq!(get(&mut OnThread(first.0, 2)), 7);
    }

    #[test]
    fn the_session_is_the_console_and_not_remote() {
        // WPF: WTSQuerySessionInformation(WTS_CURRENT_SERVER_HANDLE,
        // WTS_CURRENT_SESSION, WTSIsRemoteSession, ...) (#58).
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "WTSQuerySessionInformationW", &[0, u32::MAX as u64, 29, 0x100, 0x110]), 1);
        let buffer = memory.read_u32(0x100).unwrap();
        assert_ne!(buffer, 0);
        assert_eq!(memory.read_u32(0x110), Some(4));
        assert_eq!(memory.read_u32(buffer), Some(0), "not a remote session");
        assert_eq!(call(&ctx, &mut memory, "WTSQuerySessionInformationW", &[0, u32::MAX as u64, 6, 0x100, 0x110]), 1);
        let station = memory.read_u32(0x100).unwrap();
        assert_eq!(memory.read_bytes(station, 16), Some("Console\0".encode_utf16().flat_map(u16::to_le_bytes).collect()));
        assert_eq!(call(&ctx, &mut memory, "WTSFreeMemory", &[station as u64]), 0);
        assert_eq!(call(&ctx, &mut memory, "WTSQuerySessionInformationW", &[0, u32::MAX as u64, 99, 0x100, 0x110]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    }

    #[test]
    fn every_thread_is_a_gui_thread() {
        // Firefox's GPU process: IsGUIThread(TRUE) must be TRUE (#192).
        let (ctx, mut memory) = x64();
        assert_eq!(super::arg_count("IsGUIThread"), Some(1));
        assert_eq!(call(&ctx, &mut memory, "IsGUIThread", &[1]), 1);
        assert_eq!(call(&ctx, &mut memory, "IsGUIThread", &[0]), 1);
    }

    #[test]
    fn gui_thread_info_reports_focus_and_caret_in_64_bit_layout() {
        let (ctx, mut memory) = x64();
        {
            let mut shared = ctx.shared.borrow_mut();
            shared.gui.active_hwnd = 0x10;
            shared.gui.focus_hwnd = 0x20;
            shared.gui.caret = (0x20, 5, 6, 2, 14, true);
        }
        let _ = memory.write_u32(0x100, 72);
        assert_eq!(call(&ctx, &mut memory, "GetGUIThreadInfo", &[0, 0x100]), 1);
        assert_eq!(memory.read_u32(0x104), Some(1)); // GUI_CARETBLINKING
        assert_eq!(memory.read_u32(0x108), Some(0x10)); // hwndActive
        assert_eq!(memory.read_u32(0x110), Some(0x20)); // hwndFocus
        assert_eq!(memory.read_u32(0x130), Some(0x20)); // hwndCaret
        assert_eq!(memory.read_u32(0x138), Some(5)); // rcCaret.left
        assert_eq!(memory.read_u32(0x144), Some(20)); // rcCaret.bottom
        let _ = memory.write_u32(0x100, 48);
        assert_eq!(call(&ctx, &mut memory, "GetGUIThreadInfo", &[0, 0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
    }

    #[test]
    fn devmode_fields_are_where_windows_has_them() {
        let mode = DisplayMode { width: 1024, height: 700, bits: 24, frequency: 60 };
        let w = mode.devmode(true);
        assert_eq!(w.len(), 220);
        let u32_at = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
        assert_eq!(&w[0..6], &[b'O', 0, b'T', 0, b'W', 0]);
        assert_eq!(u16::from_le_bytes([w[68], w[69]]), 220);
        assert_eq!(u32_at(&w, 168), 24); // dmBitsPerPel
        assert_eq!(u32_at(&w, 172), 1024); // dmPelsWidth
        assert_eq!(u32_at(&w, 176), 700); // dmPelsHeight
        assert_eq!(u32_at(&w, 184), 60); // dmDisplayFrequency
        assert_ne!(u32_at(&w, 72) & 0x40_0000, 0);
        let a = mode.devmode(false);
        assert_eq!(a.len(), 156);
        assert_eq!(u32_at(&a, 104), 24);
        assert_eq!(u32_at(&a, 108), 1024);
        assert_eq!(u32_at(&a, 112), 700);
        assert_eq!(u32_at(&a, 120), 60);
    }

    #[test]
    fn one_display_one_mode() {
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().gui.screen = (800, 600);
        let _ = memory.write_bytes(0x1000 + 68, &220u16.to_le_bytes());
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsW", &[0, u32::MAX as u64, 0x1000]), 1);
        assert_eq!(memory.read_u32(0x1000 + 172), Some(800));
        assert_eq!(memory.read_u32(0x1000 + 184), Some(60));
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsExW", &[0, 0, 0x1000, 0]), 1);
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsW", &[0, 1, 0x1000]), 0);
        let _ = memory.write_bytes(0x2000, &super::super::testing::wide(r"\\.\DISPLAY2"));
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsW", &[0x2000, u32::MAX as u64, 0x1000]), 0);
    }

    /// A DEVMODEW at `at` asking for `fields` (width, height, bits).
    fn devmode(memory: &mut super::super::testing::Sparse, at: u32, fields: u32, width: u32, height: u32, bits: u32) {
        let mut bytes = vec![0u8; 220];
        bytes[68..70].copy_from_slice(&220u16.to_le_bytes());
        bytes[72..76].copy_from_slice(&fields.to_le_bytes());
        bytes[168..172].copy_from_slice(&bits.to_le_bytes());
        bytes[172..176].copy_from_slice(&width.to_le_bytes());
        bytes[176..180].copy_from_slice(&height.to_le_bytes());
        let _ = memory.write_bytes(at, &bytes);
    }

    const SIZE: u32 = DM_PELSWIDTH | DM_PELSHEIGHT;

    fn as_result(value: u64) -> i32 {
        value as u32 as i32
    }

    #[test]
    fn the_adapters_modes_are_enumerated() {
        use crate::win32::adapter::{tests::install_memory, Mode, Takes};
        let (ctx, mut memory) = x64();
        install_memory(Takes::Now, Mode::new(1024, 768));
        let _ = memory.write_bytes(0x1000 + 68, &220u16.to_le_bytes());
        let mut widths = Vec::new();
        let mut index = 0;
        while call(&ctx, &mut memory, "EnumDisplaySettingsW", &[0, index, 0x1000]) == 1 {
            widths.push(memory.read_u32(0x1000 + 172).unwrap());
            assert_eq!(memory.read_u32(0x1000 + 168), Some(32), "dmBitsPerPel: the display is 32 bits a pixel (#268)");
            index += 1;
        }
        assert_eq!(widths, vec![800, 1024, 1280]);
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsExW", &[0, u32::MAX as u64, 0x1000, 0]), 1);
        assert_eq!(memory.read_u32(0x1000 + 176), Some(768));
    }

    #[test]
    fn change_display_settings_shows_a_listed_mode_and_answers_as_windows() {
        use crate::win32::adapter::{self, tests::install_memory, Mode, Takes};
        let (ctx, mut memory) = x64();
        install_memory(Takes::Now, Mode::new(1024, 768));
        ctx.shared.borrow_mut().gui.screen = (1024, 768);
        let change = |ctx: &ApiContext, memory: &mut super::super::testing::Sparse, flags: u64| as_result(call(ctx, memory, "ChangeDisplaySettingsW", &[0x1000, flags]));
        // Not a mode the adapter has, nor a depth or rate OTW shows.
        devmode(&mut memory, 0x1000, SIZE, 640, 480, 0);
        assert_eq!(change(&ctx, &mut memory, 0), DISP_CHANGE_BADMODE);
        devmode(&mut memory, 0x1000, SIZE | DM_BITSPERPEL, 1280, 1024, 8);
        assert_eq!(change(&ctx, &mut memory, 0), DISP_CHANGE_BADMODE);
        // 32 (or 16) bits, as programs ask: drawn at the one depth there is.
        devmode(&mut memory, 0x1000, SIZE | DM_BITSPERPEL, 1024, 768, 32);
        assert_eq!(change(&ctx, &mut memory, CDS_TEST as u64), DISP_CHANGE_SUCCESSFUL);
        devmode(&mut memory, 0x1000, SIZE | DM_BITSPERPEL, 1024, 768, 16);
        assert_eq!(change(&ctx, &mut memory, CDS_TEST as u64), DISP_CHANGE_SUCCESSFUL);
        devmode(&mut memory, 0x1000, SIZE, 1280, 1024, 0);
        assert_eq!(change(&ctx, &mut memory, 0x8000), DISP_CHANGE_BADFLAGS);
        // CDS_TEST checks only.
        assert_eq!(change(&ctx, &mut memory, CDS_TEST as u64), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
        // The change: the program sees the new size at once.
        assert_eq!(change(&ctx, &mut memory, 0), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
        assert_eq!(ctx.shared.borrow().gui.screen, (1280, 1024));
        assert_eq!(adapter::saved(), None);
        // Only the height given: the width stays.
        devmode(&mut memory, 0x1000, DM_PELSHEIGHT, 0, 1024, 0);
        assert_eq!(change(&ctx, &mut memory, 0), DISP_CHANGE_SUCCESSFUL);
        // CDS_UPDATEREGISTRY keeps it; NULL goes back to what is kept.
        devmode(&mut memory, 0x1000, SIZE, 800, 600, 0);
        assert_eq!(change(&ctx, &mut memory, CDS_UPDATEREGISTRY as u64), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::saved(), Some(Mode::new(800, 600)));
        devmode(&mut memory, 0x1000, SIZE, 1024, 768, 0);
        assert_eq!(change(&ctx, &mut memory, 0), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0, 0])), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::current((0, 0)), Mode::new(800, 600));
        assert_eq!(ctx.shared.borrow().gui.screen, (800, 600));
        // Another display's name is a bad parameter (the Ex form).
        let _ = memory.write_bytes(0x2000, &super::super::testing::wide(r"\\.\DISPLAY2"));
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsExW", &[0x2000, 0x1000, 0, 0, 0])), DISP_CHANGE_BADPARAM);
        let _ = memory.write_bytes(0x2000, &super::super::testing::wide(r"\\.\DISPLAY1"));
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsExW", &[0x2000, 0x1000, 0, 0, 0])), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
    }

    #[test]
    fn null_goes_back_to_the_mode_before_the_programs_change() {
        use crate::win32::adapter::{self, tests::install_memory, Mode, Takes};
        let (ctx, mut memory) = x64();
        install_memory(Takes::Now, Mode::new(1280, 1024));
        devmode(&mut memory, 0x1000, SIZE, 800, 600, 0);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 4])), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0, 0])), DISP_CHANGE_SUCCESSFUL);
        assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024), "the start's mode, nothing being kept");
        // Changed again, and the program ends without undoing it.
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 4])), DISP_CHANGE_SUCCESSFUL);
        adapter::process_ended(ctx.shared.borrow().pid);
        assert_eq!(adapter::current((0, 0)), Mode::new(1280, 1024));
    }

    #[test]
    fn a_firmware_display_changes_at_the_next_start_only_when_kept() {
        use crate::win32::adapter::{self, tests::install_memory, Mode, Takes};
        let (ctx, mut memory) = x64();
        install_memory(Takes::NextStart, Mode::new(1024, 768));
        devmode(&mut memory, 0x1000, SIZE, 1280, 1024, 0);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 0])), DISP_CHANGE_FAILED);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, CDS_UPDATEREGISTRY as u64])), DISP_CHANGE_RESTART);
        assert_eq!(adapter::saved(), Some(Mode::new(1280, 1024)));
        assert_eq!(adapter::current((0, 0)), Mode::new(1024, 768));
        // ENUM_REGISTRY_SETTINGS is the mode kept.
        let _ = memory.write_bytes(0x3000 + 68, &220u16.to_le_bytes());
        assert_eq!(call(&ctx, &mut memory, "EnumDisplaySettingsW", &[0, (u32::MAX - 1) as u64, 0x3000]), 1);
        assert_eq!(memory.read_u32(0x3000 + 172), Some(1280));
    }

    #[test]
    fn the_size_on_the_screen_needs_no_adapter() {
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().gui.screen = (1024, 700);
        devmode(&mut memory, 0x1000, SIZE, 1024, 700, 0);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 0])), DISP_CHANGE_SUCCESSFUL);
        devmode(&mut memory, 0x1000, SIZE, 800, 600, 0);
        assert_eq!(as_result(call(&ctx, &mut memory, "ChangeDisplaySettingsW", &[0x1000, 0])), DISP_CHANGE_BADMODE);
    }

    #[test]
    fn last_input_is_when_input_was_taken() {
        let (ctx, mut memory) = x64();
        ctx.shared.borrow_mut().gui.last_input = 1234;
        let _ = memory.write_u32(0x100, 8);
        assert_eq!(call(&ctx, &mut memory, "GetLastInputInfo", &[0x100]), 1);
        assert_eq!(memory.read_u32(0x104), Some(1234));
        let _ = memory.write_u32(0x100, 12);
        assert_eq!(call(&ctx, &mut memory, "GetLastInputInfo", &[0x100]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        // Taking an event stamps the tick count of then. (Not "at least
        // 1": the tick count starts at the process's first reading, and
        // when this test is the first to read it, it is still 0; #347.)
        // Nothing taken, nothing stamped.
        ctx.shared.borrow_mut().gui.last_input = u64::MAX;
        assert!(crate::win32::user::take_input(&ctx).is_none());
        assert_eq!(ctx.shared.borrow().gui.last_input, u64::MAX);
        ctx.shared.borrow_mut().gui.input.push_back(crate::win32::RawInput::Move { x: 1, y: 1 });
        let before = ctx.shared.borrow().ticks();
        assert!(crate::win32::user::take_input(&ctx).is_some());
        let after = ctx.shared.borrow().ticks();
        let stamped = ctx.shared.borrow().gui.last_input;
        assert!((before..=after).contains(&stamped), "{before} <= {stamped} <= {after}");
    }

    #[test]
    fn graphics_mode_follows_set_graphics_mode_and_save_dc() {
        let (ctx, mut memory) = x64();
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Info);
        assert_eq!(call(&ctx, &mut memory, "GetGraphicsMode", &[hdc as u64]), 1);
        assert_eq!(set_graphics_mode(&ctx, hdc, 2), 1);
        assert_eq!(call(&ctx, &mut memory, "GetGraphicsMode", &[hdc as u64]), 2);
        assert_eq!(set_graphics_mode(&ctx, hdc, 3), 0);
        assert_eq!(call(&ctx, &mut memory, "GetGraphicsMode", &[0x1234]), 0);
    }

    #[test]
    fn random_region_of_a_memory_dc_is_its_bitmap() {
        let (ctx, mut memory) = x64();
        let hdc = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Info);
        // An information context has no surface; no clip region either.
        let region = ctx.shared.borrow_mut().gdi.insert(crate::win32::gdi::GdiObject::Region(crate::win32::gfx::Region::empty()));
        assert_eq!(call(&ctx, &mut memory, "GetRandomRgn", &[hdc as u64, region as u64, 4]), 0);
        assert_eq!(call(&ctx, &mut memory, "GetRandomRgn", &[hdc as u64, region as u64, 2]), 0);
        assert_eq!(call(&ctx, &mut memory, "GetRandomRgn", &[hdc as u64, region as u64, 9]), u32::MAX as u64);
        let screen = ctx.shared.borrow_mut().gdi.new_dc(crate::win32::gdi::DcTarget::Screen);
        assert_eq!(call(&ctx, &mut memory, "GetRandomRgn", &[screen as u64, region as u64, 4]), 1);
        let bounds = match ctx.shared.borrow().gdi.objects.get(&region) {
            Some(crate::win32::gdi::GdiObject::Region(r)) => r.bounds(),
            _ => unreachable!(),
        };
        assert_eq!((bounds.left, bounds.top), (0, 0));
        assert!(bounds.right > 0);
    }

    #[test]
    fn touch_needs_a_window_and_remembers_flags() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "RegisterTouchWindow", &[0, 0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_WINDOW_HANDLE);
        ctx.shared.borrow_mut().nt6.touch.insert(0x10, 1);
        assert_eq!(call(&ctx, &mut memory, "IsTouchWindow", &[0x10, 0x100]), 1);
        assert_eq!(memory.read_u32(0x100), Some(1));
        assert_eq!(call(&ctx, &mut memory, "IsTouchWindow", &[0x20, 0x100]), 0);
    }

    #[test]
    fn power_notifications_are_handles() {
        let (ctx, mut memory) = x64();
        // A callback subscription needs no window.
        let handle = call(&ctx, &mut memory, "RegisterPowerSettingNotification", &[0x100, 0x200, 2]);
        assert_ne!(handle, 0);
        // A 64-bit value above 4 GiB with the handle's low half is not the handle.
        assert_eq!(call(&ctx, &mut memory, "UnregisterPowerSettingNotification", &[(1u64 << 35) | handle]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "UnregisterPowerSettingNotification", &[handle]), 1);
        assert_eq!(call(&ctx, &mut memory, "UnregisterPowerSettingNotification", &[handle]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        assert_eq!(call(&ctx, &mut memory, "UnregisterPowerSettingNotification", &[0]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_PARAMETER);
        // No such window; services OTW has none of.
        assert_eq!(call(&ctx, &mut memory, "RegisterPowerSettingNotification", &[0x77, 0x200, 0]), 0);
        assert_eq!(call(&ctx, &mut memory, "RegisterPowerSettingNotification", &[0x77, 0x200, 1]), 0);
        assert_eq!(last_error(&ctx), ERROR_INVALID_HANDLE);
    }

    /// #2847, as Windows (`dwm2847.c`).
    #[test]
    fn dwm_takes_the_thumbnails_of_the_programs_own_windows() {
        for ptr in [8, 4] {
            let (ctx, mut memory) = if ptr == 8 { x64() } else { crate::win32::nt6::testing::x86() };
            ctx.shared.borrow_mut().gui.windows.push(crate::win32::GuestWindow { hwnd: 0x1_0010, ..Default::default() });
            for (hwnd, answer, error) in [(0x1_0010, S_OK, 12345), (0, E_INVALIDARG, 12345), (0x1234_5678, E_INVALIDARG, 1400)] {
                set_error(&ctx, 12345);
                let got = if ptr == 8 {
                    call(&ctx, &mut memory, "DwmInvalidateIconicBitmaps", &[hwnd])
                } else {
                    crate::win32::nt6::testing::call32(&ctx, &mut memory, "dwmapi.dll", "DwmInvalidateIconicBitmaps", &[hwnd as u32])
                };
                assert_eq!((got, last_error(&ctx)), (answer, error), "{ptr} {hwnd:#x}");
            }
        }
    }

    #[test]
    fn dwm_frame_needs_margins_and_composition() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "DwmExtendFrameIntoClientArea", &[0x10, 0]), E_INVALIDARG);
        ctx.shared.borrow_mut().x64 = false;
        assert_eq!(call(&ctx, &mut memory, "DwmExtendFrameIntoClientArea", &[0x10, 0x100]), DWM_E_COMPOSITIONDISABLED);
    }

    #[test]
    fn no_input_method_editors_no_batching() {
        let (ctx, mut memory) = x64();
        assert_eq!(call(&ctx, &mut memory, "ImmGetDescriptionW", &[0x0409_0409, 0x100, 64]), 0);
        assert_eq!(call(&ctx, &mut memory, "ImmIsIME", &[0x0409_0409]), 0);
        assert_eq!(call(&ctx, &mut memory, "InSendMessageEx", &[0]), 0);
        assert_eq!(call(&ctx, &mut memory, "GdiFlush", &[]), 1);
    }
}
