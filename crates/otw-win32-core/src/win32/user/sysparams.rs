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
//! - SPI_SETNONCLIENTMETRICS, SPI_SETWHEELSCROLLLINES and SPI_SETWORKAREA
//!   keep what the GETs then answer (#1523, `KeptParameters`; round r1522
//!   of the probe, `testdata/spi1522-windows.txt`), in every process of
//!   the session (#1583, `sessionparams`).

#[allow(unused_imports)]
use crate::platform as std;
#[allow(unused_imports)]
use crate::platform::prelude::*;

use super::*;

#[cfg(test)]
#[path = "workarea_tests.rs"]
pub(super) mod workarea_tests;

const SPIF_UPDATEINIFILE: u32 = 1;
const SPIF_SENDCHANGE: u32 = 2;
const SPI_SETNONCLIENTMETRICS: u32 = 0x2A;
const SPI_SETICONMETRICS: u32 = 0x2E;
const WM_THEMECHANGED: u32 = 0x031A;
const SPI_SETWORKAREA: u32 = 0x2F;
const SPI_SETWHEELSCROLLLINES: u32 = 0x69;
const SPI_GETFONTSMOOTHING: u32 = 0x4A;
const SPI_GETFONTSMOOTHINGTYPE: u32 = 0x200A;
const SPI_GETFONTSMOOTHINGCONTRAST: u32 = 0x200C;
const SPI_GETFONTSMOOTHINGORIENTATION: u32 = 0x2012;
const SPI_GETCARETTIMEOUT: u32 = 0x2022;
const SPI_SETCARETTIMEOUT: u32 = 0x2023;
const SPI_GETCURSORSIZE: u32 = 0x2028;
const SPI_SETCURSORSIZE: u32 = 0x2029;
/// How long a caret blinks after the last input before it stays on, as
/// Windows Server 2025 and 2022 answer SPI_GETCARETTIMEOUT (and keep as
/// `CaretTimeout` under HKCU\Control Panel\Desktop): 5000 ms.
const CARET_TIMEOUT_MS: u32 = 5000;
/// The pointer's base size as Windows Server 2025 and 2022 answer 0x2028
/// (Firefox's `MOZ_SPI_CURSORSIZE`, kept as `CursorBaseSize` under
/// HKCU\Control Panel\Cursors, #2965): 32.
const CURSOR_SIZE: u32 = 32;

/// SPI_GETCARETTIMEOUT / SPI_SETCARETTIMEOUT (#2027) and 0x2028 / 0x2029
/// (cursor size, #2965), as Windows Server 2025 and 2022 answer them
/// (`scripts/windows-oracle/caret2027.c`, run 51714148003, and
/// `scripts/windows-oracle/spi1969.c` round `2965`, run 53276959460,
/// 64-bit and 32-bit alike): the GET writes the DWORD at pvParam (5000 ms
/// or 32, or what a SET kept) and says TRUE; with a uiParam other than 0
/// it says FALSE with ERROR_INVALID_PARAMETER, without pvParam FALSE with
/// ERROR_NOACCESS, writing nothing. The SET takes the value in pvParam
/// itself (0 included), uiParam 0; another uiParam is
/// ERROR_INVALID_PARAMETER.
fn caret_or_cursor(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> Option<u32> {
    use crate::win32::GuestMemoryAt;
    // (pvParam whole: where the GET writes, #2375; the SET's value.)
    let (action, ui, data) = (args[0], args[1], crate::win32::x64::whole_arg(ctx, args, 2));
    if !matches!(action, SPI_GETCARETTIMEOUT | SPI_SETCARETTIMEOUT | SPI_GETCURSORSIZE | SPI_SETCURSORSIZE) {
        return None;
    }
    let refuse = |error: u32| {
        ctx.shared.borrow_mut().last_error = error;
        Some(0)
    };
    if ui != 0 {
        return refuse(ERROR_INVALID_PARAMETER);
    }
    if action == SPI_SETCARETTIMEOUT {
        keep(ctx, |kept| kept.caret_timeout = Some(data as u32));
        return Some(1);
    }
    if action == SPI_SETCURSORSIZE {
        keep(ctx, |kept| kept.cursor_size = Some(data as u32));
        return Some(1);
    }
    if data == 0 {
        return refuse(ERROR_NOACCESS);
    }
    let value = {
        let shared = ctx.shared.borrow();
        let kept = shared.gui.ext.find::<KeptParameters>();
        if action == SPI_GETCARETTIMEOUT {
            kept.and_then(|k| k.caret_timeout).unwrap_or(CARET_TIMEOUT_MS)
        } else {
            kept.and_then(|k| k.cursor_size).unwrap_or(CURSOR_SIZE)
        }
    };
    if memory.write_u32_at(data, value).is_none() {
        return refuse(ERROR_NOACCESS);
    }
    Some(1)
}

#[cfg(test)]
#[path = "caret_timeout_tests.rs"]
mod caret_timeout_tests;

/// The font smoothing SPI_GETFONTSMOOTHING and its siblings report:
/// on (1), FE_FONTSMOOTHINGCLEARTYPE (2), a contrast of 1200,
/// FE_FONTSMOOTHINGORIENTATIONRGB (1).
fn font_smoothing(action: u32) -> u32 {
    match action {
        SPI_GETFONTSMOOTHINGTYPE => 2,
        SPI_GETFONTSMOOTHINGCONTRAST => 1200,
        _ => 1,
    }
}

#[cfg(test)]
#[path = "smoothing_tests.rs"]
mod smoothing_tests;
#[cfg(test)]
#[path = "spi1969_tests.rs"]
mod spi1969_tests;
#[cfg(test)]
#[path = "spi2965_tests.rs"]
mod spi2965_tests;
/// ERROR_INVALID_PARAMETER, ERROR_NOACCESS, ERROR_INVALID_SPI_VALUE.
const ERROR_INVALID_PARAMETER: u32 = 87;
const ERROR_NOACCESS: u32 = 998;
const ERROR_INVALID_SPI_VALUE: u32 = 1439;

/// What a program set with SPI_SETNONCLIENTMETRICS, SPI_SETWHEELSCROLLLINES
/// and SPI_SETWORKAREA (#1523): the session's (#1583, `sessionparams`),
/// each process's copy in `gui.ext`; None: what OTW has by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeptParameters {
    /// NONCLIENTMETRICSA, 344 bytes (iPaddedBorderWidth last), its cbSize
    /// left as it came.
    pub nonclient: Option<Vec<u8>>,
    pub wheel_lines: Option<u32>,
    /// What SPI_SETCARETTIMEOUT set (#2027).
    pub caret_timeout: Option<u32>,
    /// What 0x2029 set for 0x2028 (#2965).
    pub cursor_size: Option<u32>,
    pub work_area: Option<Rect>,
    /// The frame's sizes `nonclient` says (#1538, `frame_metrics`).
    pub frame: FrameMetrics,
    /// The app bars SHAppBarMessage registered, in their order (#1540,
    /// `appbar`), and how many times they moved or went: another
    /// process's maximised windows are fitted to the work area they left
    /// when it next looks for messages.
    pub app_bars: Vec<AppBar>,
    pub bars_moved: u64,
}

/// The work area: the screen above the taskbar, or what a program set.
pub fn work_area(gui: &GuiState) -> Rect {
    gui.ext.find::<KeptParameters>().and_then(|kept| kept.work_area).unwrap_or_else(|| {
        let (sw, sh) = gui.screen;
        // (A DPI-unaware program's is logical, #1771.)
        Rect::new(0, 0, sw, sh - crate::win32::virtualized::taskbar_height(gui))
    })
}

/// SPI_GETWHEELSCROLLLINES: three a notch, as Windows has them, or what a
/// program set (WHEEL_PAGESCROLL, u32::MAX: a page).
pub fn wheel_scroll_lines(gui: &GuiState) -> u32 {
    gui.ext.find::<KeptParameters>().and_then(|kept| kept.wheel_lines).unwrap_or(3)
}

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
/// SPI_SETNONCLIENTMETRICS, SPI_SETICONMETRICS, the hover ones and
/// SPI_SETWHEELSCROLLLINES. (SPI_SETWORKAREA tells for itself: only a
/// changed work area tells.)
pub fn spi_kept_set(action: u32, data: u32) -> bool {
    match action {
        0x0D | 0x18 => data == 0,
        0x14 | 0x1A | 0x22 | 0x25 | SPI_SETNONCLIENTMETRICS | SPI_SETICONMETRICS | 0x63 | 0x65 | 0x67 | SPI_SETWHEELSCROLLLINES => true,
        _ => false,
    }
}

/// After SystemParametersInfoA (`args`) answered `answer`: tell the
/// windows of a SET it did, if fWinIni asks.
pub(super) fn tell_if_asked(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32], answer: u32) {
    // (pvParam there or not, whole: one above 4 GiB may have a low half of 0.)
    let data = u32::from(crate::win32::x64::whole_arg(ctx, args, 2) != 0);
    if answer != 0 && spi_kept_set(args[0], data) && spi_tells(args[3]) {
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

/// The GET actions of 0x1000 and up that write one DWORD (a BOOL from
/// 0x1000 to 0x1054, a number from 0x2000 to 0x2036), with what Windows
/// writes by default, as measured (scripts/windows-oracle/spi1969.c,
/// #1969, run 51701628455, and round `2965`, #2965, run 53276959460:
/// Server 2025 and 2022, 64-bit and 32-bit, W and A alike; kept as
/// `testdata/spi1969-windows.txt` and `testdata/spi1969-2965-windows.txt`):
/// SPI_GETCARETWIDTH (0x2006) is 1, SPI_GETCARETTIMEOUT (0x2022) 5000,
/// 0x2028 (MOZ_SPI_CURSORSIZE) 32, SPI_GETCLEARTYPE (0x1048) 1, 0x2030
/// and 0x2032 1, SPI_GETFOCUSBORDERWIDTH and HEIGHT 1.
/// SPI_GETFOREGROUNDLOCKTIMEOUT (0x2000) is Server 2025's 0x7FFFFFFF
/// (Server 2022's was 200000). With a nonzero uiParam the call fails with
/// ERROR_INVALID_PARAMETER, and with no pvParam with ERROR_NOACCESS.
/// (Before, an action missing from this table said TRUE and wrote nothing,
/// so Qt 6 read its own uninitialized DWORD for the caret width in #1969
/// and Firefox 161 read its stack for tooltip offset in #2965.) The few
/// answered before this table (font smoothing, the message duration,
/// caret timeout, cursor size) are answered as they were, and the effects
/// a client has on where a Server does not are `CLIENT_EFFECTS`'.
const DWORD_PARAMETERS: [(u32, u32); 71] = [
    (0x1000, 0), (0x1002, 0), (0x1004, 0), (0x1006, 0), (0x1008, 1), (0x100A, 0), (0x100C, 0), (0x100E, 1),
    (0x1010, 0), (0x1012, 1), (0x1014, 0), (0x1016, 0), (0x1018, 1), (0x101A, 0), (0x101C, 0), (0x101E, 0),
    (0x1020, 1), (0x1022, 1), (0x1024, 0), (0x1026, 0), (0x1028, 0), (0x102A, 0), (0x102C, 0), (0x102E, 0),
    (0x1030, 0), (0x1032, 0), (0x1034, 0), (0x1036, 0), (0x1038, 0), (0x103A, 0), (0x103C, 0), (0x103E, 1),
    (0x1040, 0), (0x1042, 0), (0x1044, 0), (0x1046, 0), (0x1048, 1), (0x104A, 0), (0x104C, 0), (0x104E, 0),
    (0x1050, 0), (0x1052, 0), (0x1054, 0),
    (0x2000, 0x7FFF_FFFF), (0x2002, 0), (0x2004, 7), (0x2006, 1), (0x2008, 1200), (0x200A, 2), (0x200C, 1200), (0x200E, 1),
    (0x2010, 1), (0x2012, 1), (0x2014, 0), (0x2016, 5), (0x2018, 1), (0x201A, 31), (0x201C, 2), (0x201E, 35),
    (0x2020, 3), (0x2022, 5000), (0x2024, 0), (0x2026, 0), (0x2028, 32), (0x202A, 0), (0x202C, 0), (0x202E, 0),
    (0x2030, 1), (0x2032, 1), (0x2034, 0), (0x2036, 0),
];

/// What Windows writes by default for a GET action of `DWORD_PARAMETERS`.
fn dword_parameter(action: u32) -> Option<u32> {
    if CLIENT_EFFECTS.contains(&action) {
        return Some(u32::from(crate::win32::access::animation()));
    }
    DWORD_PARAMETERS.iter().find(|&&(a, _)| a == action).map(|&(_, value)| value)
}

/// The effects a Windows Server keeps off (`DWORD_PARAMETERS`' zeros) and
/// a client on (#2961): SPI_GETMENUANIMATION, SPI_GETCOMBOBOXANIMATION,
/// SPI_GETLISTBOXSMOOTHSCROLLING, SPI_GETSELECTIONFADE and
/// SPI_GETTOOLTIPANIMATION. Each is bit (action - 0x1000) / 2 of the
/// user's `UserPreferencesMask` (measured: fx2961.c, run 52654162190), and
/// Microsoft documents that value's bits 1, 2, 3, 10 and 11 as on by
/// default (Windows 2000's registry reference, "UserPreferencesMask",
/// 0x80003E9E). OTW's own choice: they go off with its "Reduce motion"
/// switch, whose words are "No animations"; on Windows
/// SPI_SETCLIENTAREAANIMATION alone changes its own bit only.
const CLIENT_EFFECTS: [u32; 5] = [0x1002, 0x1004, 0x1006, 0x1014, 0x1016];

const SPI_GETANIMATION: u32 = 0x48;
/// ANIMATIONINFO: cbSize and iMinAnimate.
const ANIMATIONINFO_SIZE: u32 = 8;

/// SPI_GETANIMATION: whether windows are animated as they are minimized
/// and restored, in ANIMATIONINFO's iMinAnimate: on, as Microsoft
/// documents `MinAnimate`'s default (a Server says 0), and off with "Reduce
/// motion", as `CLIENT_EFFECTS`. Both uiParam and cbSize must be the
/// structure's size, else FALSE, the last error left alone; with the
/// right cbSize alone iMinAnimate becomes 0 all the same (measured:
/// fx2961.c, Server 2025 and 2022, 64-bit and 32-bit, W and A alike).
fn animation_info(memory: &mut dyn GuestMemory, ui: u32, data: u64) -> u32 {
    use crate::win32::GuestMemoryAt;
    if data == 0 || memory.read_u32_at(data) != Some(ANIMATIONINFO_SIZE) {
        return 0;
    }
    let right = ui == ANIMATIONINFO_SIZE;
    let on = right && crate::win32::access::animation();
    let _ = memory.write_u32_at(data + 4, u32::from(on));
    u32::from(right)
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod effects_tests;

/// SystemParametersInfoA(uiAction, uiParam, pvParam, fWinIni): its answer.
pub(super) fn system_parameters_info_a(ctx: &ApiContext, memory: &mut dyn GuestMemory, args: &[u32]) -> u32 {
    // (Another process's SETs, #1583.)
    use crate::win32::GuestMemoryAt;
    follow_session(ctx);
    // pvParam whole: a 64-bit program's structure or DWORD may be above
    // 4 GiB, where its low half is another address (#2375).
    let data = crate::win32::x64::whole_arg(ctx, args, 2);
    if let Some(answer) = hover_parameter(&mut ctx.shared.borrow_mut().gui, memory, args[0], args[1], data) {
        return answer;
    }
    // High contrast, sticky keys, animations, notices' time (#553).
    if let Some(answer) = crate::win32::access::system_parameter(ctx, memory, args[0], data, args[3], false) {
        return answer;
    }
    // The icon metrics: spacing, title wrap and title font (#1201).
    if let Some(answer) = icon_parameter(&mut ctx.shared.borrow_mut().gui, memory, args[0], args[1], data) {
        return answer;
    }
    // How long a caret blinks (#2027) and the pointer's base size (#2965).
    if let Some(answer) = caret_or_cursor(ctx, memory, args) {
        return answer;
    }
    match args[0] {
        0x30 => {
            let work = work_area(&ctx.shared.borrow().gui);
            let _ = crate::win32::gdi::write_rect_at(memory, data, work);
        }
        // SPI_GETNONCLIENTMETRICS: the frame's sizes as the system
        // metrics say them, with Windows 10's fonts: Segoe UI 9
        // (#883, #896: border 1, scroll 17 x 17, caption buttons
        // 36 x 22, a tool window's 22 x 22, the menu bar's 19 x
        // 19, padded border 4 in Vista's longer structure).
        // (Or what SPI_SETNONCLIENTMETRICS kept, #1523.)
        0x29 => {
            let mut metrics = nonclient_metrics(&ctx.shared.borrow().gui);
            let padded = metrics.split_off(340);
            metrics[..4].copy_from_slice(&340u32.to_le_bytes());
            if data != 0 {
                let size = memory.read_u32_at(data).unwrap_or(340);
                if size >= 344 {
                    metrics[..4].copy_from_slice(&size.to_le_bytes());
                    metrics.extend_from_slice(&padded);
                }
                let _ = memory.write_bytes_at(data, &metrics);
            }
        }
        SPI_GETANIMATION => return animation_info(memory, args[1], data),
        0x05 => {
            if data != 0 {
                let _ = memory.write_u32_at(data, 1);
            }
        }
        // SPI_GETFONTSMOOTHING, SPI_GETFONTSMOOTHINGTYPE,
        // SPI_GETFONTSMOOTHINGCONTRAST and
        // SPI_GETFONTSMOOTHINGORIENTATION: smoothing on, ClearType, a
        // contrast of 1200, RGB, as Windows Server 2025 and 2022 answer
        // (#1756: fontink.c's `smooth1756`, runs 51390973833 and
        // 51391913716), where OTW's text is smoothed too.
        SPI_GETFONTSMOOTHING | SPI_GETFONTSMOOTHINGTYPE | SPI_GETFONTSMOOTHINGCONTRAST | SPI_GETFONTSMOOTHINGORIENTATION => {
            if data != 0 {
                let _ = memory.write_u32_at(data, font_smoothing(args[0]));
            }
        }
        // SPI_GETDRAGFULLWINDOWS: whether the move/size loop
        // moves the window with the pointer (#994);
        // SPI_SETDRAGFULLWINDOWS (uiParam) says.
        0x26 => {
            if data != 0 {
                let full = !ctx.shared.borrow().gui.drag_outline;
                let _ = memory.write_u32_at(data, u32::from(full));
            }
        }
        0x25 => ctx.shared.borrow_mut().gui.drag_outline = args[1] == 0,
        SPI_SETNONCLIENTMETRICS => return set_nonclient_metrics(ctx, memory, data),
        SPI_SETWORKAREA => return set_work_area(ctx, memory, data, args[3]),
        // SPI_GETWHEELSCROLLLINES: three a notch, as Windows has them (0
        // would mean no scrolling), or what was set;
        // SPI_GETWHEELSCROLLCHARS: three.
        SPI_GETWHEELSCROLLLINES | SPI_GETWHEELSCROLLCHARS => {
            if data != 0 {
                let lines = if args[0] == SPI_GETWHEELSCROLLLINES { wheel_scroll_lines(&ctx.shared.borrow().gui) } else { 3 };
                let _ = memory.write_u32_at(data, lines);
            }
        }
        // SPI_SETWHEELSCROLLLINES: uiParam, whatever it is (0, 1000,
        // WHEEL_PAGESCROLL), pvParam not looked at.
        SPI_SETWHEELSCROLLLINES => {
            let lines = args[1];
            keep(ctx, |kept| kept.wheel_lines = Some(lines));
        }
        SPI_SETDESKWALLPAPER => return set_desk_wallpaper(ctx, memory, data, args[3]),
        SPI_GETDESKWALLPAPER => {
            if data == 0 || args[1] == 0 {
                return 0;
            }
            // In the code page for the program (best fits), in
            // UTF-8 for OTW's own call: a W caller's path whole
            // (#782).
            let image = crate::win32::crt::path_out(ctx, memory, desk_wallpaper(ctx).image.as_bytes());
            let copied = image.len().min(args[1] as usize - 1);
            let _ = crate::win32::write_cstr_at(memory, data, &image[..copied]);
            return 1;
        }
        action if dword_parameter(action).is_some() => {
            if args[1] != 0 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return 0;
            }
            if data == 0 || memory.write_u32_at(data, dword_parameter(action).unwrap_or(0)).is_none() {
                ctx.shared.borrow_mut().last_error = ERROR_NOACCESS;
                return 0;
            }
        }
        0x1000..=0x1055 | 0x2000..=0x2037 => {
            if args[1] != 0 {
                ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
                return 0;
            }
        }
        0x01..=0xFD => {
            if data != 0 && args[0] & 0x1 == 0 {
                let _ = memory.write_u32_at(data, 0);
            }
        }
        0 => {
            ctx.shared.borrow_mut().last_error = ERROR_INVALID_SPI_VALUE;
            return 0;
        }
        _ => {
            ctx.shared.borrow_mut().last_error = ERROR_INVALID_PARAMETER;
            return 0;
        }
    }
    1
}

/// NONCLIENTMETRICSA as SPI_GETNONCLIENTMETRICS reports it, 344 bytes
/// (iPaddedBorderWidth last): what SPI_SETNONCLIENTMETRICS kept, else the
/// frame's sizes as the system metrics say them, with Windows 10's fonts:
/// Segoe UI 9 (#883, #896: border 1, scroll 17 x 17, caption buttons 36 x
/// 22, a tool window's 22 x 22, the menu bar's 19 x 19, padded border 4).
pub fn nonclient_metrics(gui: &GuiState) -> Vec<u8> {
    if let Some(kept) = gui.ext.find::<KeptParameters>().and_then(|kept| kept.nonclient.clone()) {
        return kept;
    }
    nonclient_metrics_at(crate::win32::dpi::process(gui).dpi())
}

/// Windows' own NONCLIENTMETRICSA at `dpi` (#23; dpi23.c: every size and
/// font height scaled, the caption's buttons 1.65 times as wide as high:
/// at 144 border 2, scroll 26 x 26, caption 54 x 33, small 33 x 33, menu
/// 29 x 29, padded 6, Segoe UI -18).
pub fn nonclient_metrics_at(dpi: u32) -> Vec<u8> {
    let own = FrameMetrics::at_dpi(dpi);
    let font = scaled_logfont(&system_logfont(), dpi);
    let mut metrics = Vec::with_capacity(344);
    metrics.extend_from_slice(&344u32.to_le_bytes());
    for value in [own.border, own.scroll.0, own.scroll.1, own.caption_button.0, own.caption_button.1] {
        metrics.extend_from_slice(&value.to_le_bytes());
    }
    metrics.extend(font.iter().copied());
    for value in [crate::win32::dpi::scale(SMALL_CAPTION_BUTTON.0, dpi), own.small_height] {
        metrics.extend_from_slice(&value.to_le_bytes());
    }
    metrics.extend(font.iter().copied());
    for value in [own.menu_button.0, own.menu_button.1] {
        metrics.extend_from_slice(&value.to_le_bytes());
    }
    for _ in 0..3 {
        metrics.extend(font.iter().copied());
    }
    metrics.extend_from_slice(&own.padded.to_le_bytes());
    metrics
}

/// SystemParametersInfoForDpi's SPI_GETNONCLIENTMETRICS (0x29),
/// SPI_GETICONMETRICS (0x2D) and SPI_GETICONTITLELOGFONT (0x1F) at a DPI
/// not the process's: Windows' own there (#23, dpi23.c), in the wide
/// structures at `data` (NONCLIENTMETRICSW of 504 or 500 bytes,
/// ICONMETRICSW of 108, as their cbSize says), at its whole address (a
/// 64-bit program's may be above 4 GiB, #2080).
pub fn spi_for_dpi_w(memory: &mut dyn GuestMemory, action: u32, data: u64, dpi: u32) -> u32 {
    use crate::win32::GuestMemoryAt;
    fn wide_logfont(ansi: &[u8]) -> Vec<u8> {
        let mut wide = ansi[..28].to_vec();
        for &b in &ansi[28..60] {
            wide.extend_from_slice(&u16::from(b).to_le_bytes());
        }
        wide
    }
    if data == 0 {
        return 0;
    }
    let size = memory.read_u32_at(data).unwrap_or(0);
    let bytes = match action {
        0x29 => {
            if size != 504 && size != 500 {
                return 0;
            }
            let ansi = nonclient_metrics_at(dpi);
            let mut wide = size.to_le_bytes().to_vec();
            wide.extend_from_slice(&ansi[4..24]);
            wide.extend(wide_logfont(&ansi[24..84]));
            wide.extend_from_slice(&ansi[84..92]);
            wide.extend(wide_logfont(&ansi[92..152]));
            wide.extend_from_slice(&ansi[152..160]);
            for at in [160, 220, 280] {
                wide.extend(wide_logfont(&ansi[at..at + 60]));
            }
            if size == 504 {
                wide.extend_from_slice(&ansi[340..344]);
            }
            wide
        }
        0x2D => {
            if size != 108 {
                return 0;
            }
            let icons = IconMetrics::at_dpi(dpi);
            let mut wide = Vec::with_capacity(108);
            for number in [108, icons.spacing.0, icons.spacing.1, i32::from(icons.wrap)] {
                wide.extend_from_slice(&number.to_le_bytes());
            }
            wide.extend(wide_logfont(&icons.font));
            wide
        }
        _ => wide_logfont(&IconMetrics::at_dpi(dpi).font),
    };
    u32::from(memory.write_bytes_at(data, &bytes).is_some())
}

/// The sizes in a NONCLIENTMETRICSA (`ansi`, 344 bytes) held as Windows
/// holds what SPI_SETNONCLIENTMETRICS is given, as measured with Segoe UI
/// 9 in every font (spi1226.c round r1522, Server 2022 and 2025): the
/// border 1 to 50; the scroll bars, the small caption's and the menu's
/// widths at least 8; the caption 17 to 256 high, its buttons 1.65 times
/// as wide as high, to the nearest, a half down, whatever width was given
/// (22 high: 36; 25: 41; 256: 422; 18: 30; 30: 49, ncm1538.c, #1538);
/// the small caption and the menu at least 17 high; the padded border at
/// least 0. (A negative size is held as 0 is.)
pub fn held_nonclient_sizes(ansi: &mut [u8]) {
    let mut put = |at: usize, held: &dyn Fn(i32) -> i32| {
        let value = i32::from_le_bytes([ansi[at], ansi[at + 1], ansi[at + 2], ansi[at + 3]]);
        ansi[at..at + 4].copy_from_slice(&held(value).to_le_bytes());
    };
    put(4, &|v| v.clamp(1, 50));
    put(8, &|v| v.max(8));
    put(12, &|v| v.max(8));
    put(20, &|v| v.clamp(17, 256));
    put(84, &|v| v.max(8));
    put(88, &|v| v.max(17));
    put(152, &|v| v.max(8));
    put(156, &|v| v.max(17));
    put(340, &|v| v.max(0));
    let height = i32::from_le_bytes([ansi[20], ansi[21], ansi[22], ansi[23]]);
    ansi[16..20].copy_from_slice(&caption_width_of(height).to_le_bytes());
}

/// SPI_SETNONCLIENTMETRICS of the NONCLIENTMETRICSA at `data`: kept for
/// SPI_GETNONCLIENTMETRICS, the caller's structure left as it is. Its
/// cbSize must be 344 or 340 (without iPaddedBorderWidth, which is 0
/// then); uiParam is not looked at. FALSE, the last error left alone, for
/// another size or no structure (Server 2022 and 2025, round r1522).
fn set_nonclient_metrics(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64) -> u32 {
    use crate::win32::GuestMemoryAt;
    let size = if data == 0 { 0 } else { memory.read_u32_at(data).unwrap_or(0) };
    if size != 340 && size != 344 {
        return 0;
    }
    let Some(mut ansi) = memory.read_bytes_at(data, size as usize) else { return 0 };
    ansi.resize(344, 0);
    ansi[..4].copy_from_slice(&344u32.to_le_bytes());
    let asked = i32::from_le_bytes([ansi[16], ansi[17], ansi[18], ansi[19]]);
    held_nonclient_sizes(&mut ansi);
    // (Each height at least its font's, #1580.)
    let fonts = nonclient_fonts(&ctx.shared.borrow(), &ansi);
    raised_by_fonts(&mut ansi, fonts);
    // (At the DPI of the process that set them, #23.)
    let dpi = crate::win32::dpi::process(&ctx.shared.borrow().gui).dpi();
    let frame = FrameMetrics { dpi, ..FrameMetrics::from_nonclient(&ansi, asked, fonts) };
    let old = keep(ctx, |kept| {
        kept.nonclient = Some(ansi);
        kept.frame = frame;
    });
    refit_windows(ctx, memory, Some(&old.frame), &frame);
    1
}

/// The windows after the frame's sizes went from `old` to `new`, as
/// Windows Server 2025 and 2022 had them (ncm1538.c): every window takes
/// the new sizes at once and is placed again inside the call, the
/// top-level windows first, each sent WM_WINDOWPOSCHANGING,
/// WM_GETMINMAXINFO, WM_NCCALCSIZE, WM_WINDOWPOSCHANGED and, when its
/// client area moved or changed, WM_MOVE and WM_SIZE (`refit_delta`: one
/// with a caption or a sizing frame keeps its client area, its window
/// growing or shrinking round it; no smaller than its least size).
/// `old` None: another process's SET reached this one (#1583), and only
/// the windows whose sizes are not `new` are placed again, each from its
/// own.
pub(super) fn refit_windows(ctx: &ApiContext, memory: &mut dyn GuestMemory, old: Option<&FrameMetrics>, new: &FrameMetrics) {
    const SWP_NOZORDER: u32 = 0x4;
    const SWP_NOACTIVATE: u32 = 0x10;
    const SWP_FRAMECHANGED: u32 = 0x20;
    const SWP_NOMOVE: u32 = 0x2;
    const SWP_NOSIZE: u32 = 0x1;
    type Entry = (u32, Option<(i32, i32, i32, i32)>, (i32, i32, i32, i32), (i32, i32));
    let order: Vec<Entry> = {
        let mut shared = ctx.shared.borrow_mut();
        let mut order = Vec::new();
        for child in [false, true] {
            for window in shared.gui.windows.iter().filter(|w| (w.style & WS_CHILD != 0) == child && (old.is_some() || w.metrics != *new)) {
                // (A maximised one keeps its place, its client area
                // smaller or larger: ncm1538.c round r1583.)
                let delta = if window.maximized { None } else { refit_delta(window, old.unwrap_or(&window.metrics), new) };
                order.push((window.hwnd, delta, (window.x, window.y, window.width, window.height), (0, 0)));
            }
        }
        for window in shared.gui.windows.iter_mut() {
            window.metrics = *new;
        }
        for entry in order.iter_mut() {
            if let Some(window) = shared.gui.window(entry.0) {
                entry.3 = least_size_of(window);
            }
        }
        order
    };
    for (hwnd, delta, (x, y, w, h), least) in order {
        if !is_window(ctx, hwnd) {
            continue;
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED;
        let placed = delta.map(|(dx, dy, dw, dh)| (x + dx, y + dy, (w + dw).max(least.0), (h + dh).max(least.1)));
        match placed {
            Some(place) if place != (x, y, w, h) => {
                set_window_pos(ctx, memory, hwnd, 0, place.0, place.1, place.2, place.3, flags);
            }
            _ => {
                set_window_pos(ctx, memory, hwnd, 0, 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE);
            }
        }
    }
}

/// SPI_SETWORKAREA of the RECT at `data`, as measured on Windows Server
/// 2022 (round r1522): a rectangle inside the screen is the work area
/// (SPI_GETWORKAREA, GetMonitorInfo's rcWork, where a window maximised
/// afterwards goes; a window maximised already stays where it is); one
/// that is empty or reaches past the screen, ERROR_INVALID_PARAMETER; one
/// whose edges are the wrong way round but would be inside the screen,
/// FALSE with the last error left alone; none, ERROR_NOACCESS. With
/// SPIF_UPDATEINIFILE | SPIF_SENDCHANGE a changed work area tells the
/// windows (lParam ""), an unchanged one nobody. (Server 2025 sent a
/// second WM_SETTINGCHANGE with lParam NULL after the call, and its shell
/// put its own work area back: not followed.)
fn set_work_area(ctx: &ApiContext, memory: &mut dyn GuestMemory, data: u64, flags: u32) -> u32 {
    let fail = |code: u32| {
        ctx.shared.borrow_mut().last_error = code;
        0
    };
    let Some(rect) = (data != 0).then(|| crate::win32::gdi::read_rect_at(memory, data)).flatten() else { return fail(ERROR_NOACCESS) };
    let (sw, sh) = ctx.shared.borrow().gui.screen;
    let ordered = Rect::new(rect.left.min(rect.right), rect.top.min(rect.bottom), rect.left.max(rect.right), rect.top.max(rect.bottom));
    if ordered.width() <= 0 || ordered.height() <= 0 || ordered.left < 0 || ordered.top < 0 || ordered.right > sw || ordered.bottom > sh {
        return fail(ERROR_INVALID_PARAMETER);
    }
    if ordered != rect {
        return 0;
    }
    let changed = work_area(&ctx.shared.borrow().gui) != rect;
    keep(ctx, |kept| kept.work_area = Some(rect));
    if changed && spi_tells(flags) {
        tell_setting_change(ctx, memory, &[SPI_SETWORKAREA]);
    }
    1
}
