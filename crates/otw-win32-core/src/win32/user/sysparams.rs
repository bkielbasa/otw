//! SystemParametersInfoA (SystemParametersInfoW and
//! SystemParametersInfoForDpi come here too), and what its fWinIni tells
//! the windows (#1226), as measured on Windows Server 2025 and 2022
//! (`scripts/windows-oracle/spi1226.c`, kept as
//! `testdata/spi1226-windows.txt`):
//!
//! - Only SPIF_UPDATEINIFILE | SPIF_SENDCHANGE tells: SPIF_SENDCHANGE
//!   alone tells nobody, as fWinIni 0 and SPIF_UPDATEINIFILE alone do.
//!   A SET tells even when the value is the one there was.
//! - Every top-level window gets WM_SETTINGCHANGE, wParam the SET
//!   action, lParam a text: "WindowMetrics" for SPI_SETNONCLIENTMETRICS
//!   and SPI_SETICONMETRICS, "" for the others OTW keeps (the desk
//!   wallpaper, the icon spacings, title wrap and title font, full-window
//!   drags, the hover rectangle and time; the accessibility actions,
//!   `access`).
//! - The calling thread's own windows get it inside the call, as a
//!   message to the window itself (InSendMessageEx 0). The other threads'
//!   and processes' windows get it sent (ISMEX_SEND), the call waiting
//!   about 220 ms for each and going on without an answer; one that did
//!   not answer in time, or whose thread had stopped looking (hung or
//!   not), gets it again from its queue when it next looks (InSendMessageEx
//!   0), 20 s later for a thread that slept that long. The call never
//!   waited for a window that did not answer.
//! - OTW sends those windows the message as SendNotifyMessage does: each
//!   once, when its thread next looks, nobody waited for, so a window
//!   whose thread does not answer, or waits for the caller, holds nobody
//!   up. Microsoft's documentation of SendNotifyMessage: "If the window
//!   was created by the calling thread, SendNotifyMessage calls the window
//!   procedure for the window and does not return until the window
//!   procedure has processed the message. If the window was created by a
//!   different thread, SendNotifyMessage passes the message to the window
//!   procedure and returns immediately".

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

const SPIF_UPDATEINIFILE: u32 = 1;
const SPIF_SENDCHANGE: u32 = 2;
const SPI_SETNONCLIENTMETRICS: u32 = 0x2A;
const SPI_SETICONMETRICS: u32 = 0x2E;
const WM_THEMECHANGED: u32 = 0x031A;

/// Whether a SET with `flags` (fWinIni) tells the windows: SPIF_SENDCHANGE
/// with SPIF_UPDATEINIFILE.
pub fn spi_tells(flags: u32) -> bool {
    flags & (SPIF_UPDATEINIFILE | SPIF_SENDCHANGE) == SPIF_UPDATEINIFILE | SPIF_SENDCHANGE
}

/// WM_SETTINGCHANGE's lParam text for a change by the SET `action`.
pub fn setting_section(action: u32) -> &'static str {
    match action {
        SPI_SETNONCLIENTMETRICS | SPI_SETICONMETRICS => "WindowMetrics",
        _ => "",
    }
}

/// Whether SystemParametersInfoA's `action` (with `data`, pvParam) is a
/// SET that OTW keeps here (the accessibility ones tell for themselves):
/// SPI_SETDESKWALLPAPER, SPI_ICONHORIZONTALSPACING and
/// SPI_ICONVERTICALSPACING (without pvParam: with it they read),
/// SPI_SETICONTITLEWRAP, SPI_SETICONTITLELOGFONT, SPI_SETDRAGFULLWINDOWS,
/// SPI_SETNONCLIENTMETRICS, SPI_SETICONMETRICS and the hover ones.
pub fn spi_kept_set(action: u32, data: u32) -> bool {
    match action {
        0x0D | 0x18 => data == 0,
        0x14 | 0x1A | 0x22 | 0x25 | SPI_SETNONCLIENTMETRICS | SPI_SETICONMETRICS | 0x63 | 0x65 | 0x67 => true,
        _ => false,
    }
}

/// After SystemParametersInfoA (`args`) answered `answer`: tell the
/// windows of a SET it did, if fWinIni asks.
pub(super) fn tell_if_asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], answer: u32) {
    if answer != 0 && spi_kept_set(args[0], args[2]) && spi_tells(args[3]) {
        tell_setting_change(ctx, memory, &[args[0]]);
    }
}

/// A text of this process's for a message's lParam: the Unicode `text`,
/// made once (the windows of other threads read it later).
fn wide_text(ctx: &ApiContext, memory: &mut dyn GuestMemory, text: &str) -> u32 {
    let key = alloc::format!("setting change {text}");
    if let Some(&va) = ctx.shared.borrow().wide_strings.get(&key) {
        return va;
    }
    let bytes: Vec<u8> = text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    let va = ctx.shared.borrow_mut().heap.alloc(bytes.len() as u32).unwrap_or(0);
    if va != 0 {
        let _ = memory.write_bytes(va, &bytes);
        ctx.shared.borrow_mut().wide_strings.insert(key, va);
    }
    va
}

/// A program's SET by each of `changes` (SET actions) told to every
/// top-level window (`access::messages_for`: WM_SETTINGCHANGE, and what
/// high contrast adds): the other processes' through their inboxes, this
/// process's as SendNotifyMessage sends (the calling thread's at once,
/// the other threads' when they look). Nobody is waited for.
pub fn tell_setting_change(ctx: &ApiContext, memory: &mut dyn GuestMemory, changes: &[u32]) {
    use crate::win32::{access, xmsg};
    #[cfg(any(test, feature = "testing"))]
    access::note_told(changes);
    let me = ctx.shared.borrow().pid;
    let others = xmsg::broadcast_reach(me);
    // (Another crate's unit tests share the system's windows with each
    // other and have no say in whose a broadcast reaches: none.)
    #[cfg(all(not(test), feature = "testing"))]
    let others = if crate::unit_tests() { Vec::new() } else { others };
    for (pid, message) in access::change_messages(changes, &others) {
        xmsg::deliver_to(pid, message);
    }
    for &action in changes {
        for (message, wparam, text) in access::messages_for(action) {
            let lparam = match text {
                Some(text) => wide_text(ctx, memory, text),
                None => u32::from(message == WM_THEMECHANGED),
            };
            let own = broadcast_windows(&ctx.shared.borrow().gui, false);
            for hwnd in own {
                if !is_window(ctx, hwnd) {
                    continue;
                }
                let one = [hwnd, message, wparam, lparam];
                if !notify_across_threads(ctx, memory, true, &one) {
                    send_to_own(ctx, memory, true, one, (u64::from(wparam), u64::from(lparam)));
                }
            }
        }
    }
}

/// SystemParametersInfoA(uiAction, uiParam, pvParam, fWinIni): its answer.
pub(super) fn system_parameters_info_a(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    if let Some(answer) = hover_parameter(&mut ctx.shared.borrow_mut().gui, memory, args[0], args[1], args[2]) {
        return answer;
    }
    // High contrast, sticky keys, animations, notices' time (#553).
    if let Some(answer) = crate::win32::access::system_parameter(ctx, memory, args[0], args[2], args[3], false) {
        return answer;
    }
    // The icon metrics: spacing, title wrap and title font (#1201).
    if let Some(answer) = icon_parameter(&mut ctx.shared.borrow_mut().gui, memory, args[0], args[1], args[2]) {
        return answer;
    }
    match args[0] {
        0x30 => {
            let (sw, sh) = ctx.shared.borrow().gui.screen;
            let _ = write_rect(memory, args[2], Rect::new(0, 0, sw, sh - TASKBAR_HEIGHT));
        }
        // SPI_GETNONCLIENTMETRICS: the frame's sizes as the system
        // metrics say them, with Windows 10's fonts: Segoe UI 9
        // (#883, #896: border 1, scroll 17 x 17, caption buttons
        // 36 x 22, a tool window's 22 x 22, the menu bar's 19 x
        // 19, padded border 4 in Vista's longer structure).
        0x29 => {
            let mut metrics = Vec::with_capacity(344);
            metrics.extend_from_slice(&340u32.to_le_bytes());
            for value in [1, SCROLL_SIZE, SCROLL_SIZE, CAPTION_BUTTON.0, CAPTION_BUTTON.1] {
                metrics.extend_from_slice(&value.to_le_bytes());
            }
            metrics.extend(system_logfont());
            for value in [SMALL_CAPTION_BUTTON.0, SMALL_CAPTION_BUTTON.1] {
                metrics.extend_from_slice(&value.to_le_bytes());
            }
            metrics.extend(system_logfont());
            for value in [MENU_BUTTON, MENU_BUTTON] {
                metrics.extend_from_slice(&value.to_le_bytes());
            }
            for _ in 0..3 {
                metrics.extend(system_logfont());
            }
            if args[2] != 0 {
                let size = memory.read_u32(args[2]).unwrap_or(340);
                if size >= 344 {
                    metrics[..4].copy_from_slice(&size.to_le_bytes());
                    metrics.extend_from_slice(&PADDED_BORDER.to_le_bytes());
                }
                let _ = memory.write_bytes(args[2], &metrics);
            }
        }
        0x05 => {
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], 1);
            }
        }
        // SPI_GETDRAGFULLWINDOWS: whether the move/size loop
        // moves the window with the pointer (#994);
        // SPI_SETDRAGFULLWINDOWS (uiParam) says.
        0x26 => {
            if args[2] != 0 {
                let full = !ctx.shared.borrow().gui.drag_outline;
                let _ = memory.write_u32(args[2], u32::from(full));
            }
        }
        0x25 => ctx.shared.borrow_mut().gui.drag_outline = args[1] == 0,
        0x2A => {
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], 0);
            }
        }
        // SPI_GETWHEELSCROLLLINES, SPI_GETWHEELSCROLLCHARS: three a
        // notch, as Windows has them (0 would mean no scrolling).
        SPI_GETWHEELSCROLLLINES | SPI_GETWHEELSCROLLCHARS => {
            if args[2] != 0 {
                let _ = memory.write_u32(args[2], 3);
            }
        }
        SPI_SETDESKWALLPAPER => return set_desk_wallpaper(ctx, memory, args[2], args[3]),
        SPI_GETDESKWALLPAPER => {
            if args[2] == 0 || args[1] == 0 {
                return 0;
            }
            // In the code page for the program (best fits), in
            // UTF-8 for OTW's own call: a W caller's path whole
            // (#782).
            let image = crate::win32::crt::path_out(ctx, memory, desk_wallpaper(ctx).image.as_bytes());
            let copied = image.len().min(args[1] as usize - 1);
            let _ = write_cstr(memory, args[2], &image[..copied]);
            return 1;
        }
        _ => {
            if args[2] != 0 && args[0] & 0x1 == 0 && args[0] < 0x1000 {
                let _ = memory.write_u32(args[2], 0);
            }
        }
    }
    1
}
